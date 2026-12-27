use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use folio_finance::FinancialDataProvider;
use folio_sandbox::PythonSandbox;
use folio_storage::StoragePool;

use crate::backend::{AgentBackend, AgentEventSender};
use crate::events::{AgentEvent, PlanStepStatus, TokenUsage};
use crate::models::{AgentError, AgentOutcome, AgentRequest, WorkspaceCommand};
use crate::output_store::ToolOutputStore;
use crate::tools::todo_tools::build_preset_plan;
use crate::tools::{
    ApprovalGate, AutoApproveGate, ToolRuntimeEnv, calc_tools, file_tools, fundamental_tools,
    market_tools, workspace_tools,
};

/// 用于离线故障注入回归测试的 5 类模拟故障模式（Phase 0/2 门禁）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MockFaultMode {
    None,
    MidRunCancel,
    NetworkDrop,
    InvalidModelJson,
    RateLimited429,
    ContextOrBudgetExceeded,
}

/// 离线演示与全自动回归测试 Agent 后端：
/// 在无真实 LLM API Key 时真实执行工具链（报价、财报、历史 K 线引用、DCF 计算、图表与研报落库），
/// 并产生完全一致的流式事件流与可审计证据链。
pub struct MockAgentBackend {
    pub finance: Arc<dyn FinancialDataProvider>,
    pub storage: StoragePool,
    pub sandbox: Arc<PythonSandbox>,
    pub output_store: Arc<ToolOutputStore>,
    pub workspace_tx: mpsc::UnboundedSender<WorkspaceCommand>,
    pub approval_gate: Arc<dyn ApprovalGate>,
    pub fault_mode: MockFaultMode,
    pub step_delay: Duration,
}

impl MockAgentBackend {
    pub fn new(
        finance: Arc<dyn FinancialDataProvider>,
        storage: StoragePool,
        sandbox: Arc<PythonSandbox>,
        workspace_tx: mpsc::UnboundedSender<WorkspaceCommand>,
    ) -> Self {
        Self {
            finance,
            storage,
            sandbox,
            output_store: Arc::new(ToolOutputStore::default()),
            workspace_tx,
            approval_gate: Arc::new(AutoApproveGate),
            fault_mode: MockFaultMode::None,
            step_delay: Duration::from_millis(12),
        }
    }

    pub fn with_output_store(mut self, output_store: Arc<ToolOutputStore>) -> Self {
        self.output_store = output_store;
        self
    }

    pub fn with_approval_gate(mut self, gate: Arc<dyn ApprovalGate>) -> Self {
        self.approval_gate = gate;
        self
    }

    pub fn with_fault(mut self, fault: MockFaultMode) -> Self {
        self.fault_mode = fault;
        self
    }
}

#[async_trait]
impl AgentBackend for MockAgentBackend {
    async fn start(
        &self,
        request: AgentRequest,
        events: AgentEventSender,
        cancel: CancellationToken,
    ) -> Result<AgentOutcome, AgentError> {
        let symbol = detect_target_symbol(&request);
        let tool_calls_used = Arc::new(AtomicU32::new(0));
        let created_artifact_ids = Arc::new(std::sync::Mutex::new(Vec::new()));

        let initial_plan = build_preset_plan(
            request.active_skill.as_deref(),
            &request.prompt,
            Some(&symbol),
        );
        let current_plan = Arc::new(Mutex::new(initial_plan.clone()));
        let plan_edited_by_agent = Arc::new(AtomicBool::new(false));

        let env = Arc::new(ToolRuntimeEnv {
            session_id: request.session_id.clone(),
            kernel_session_id: request.kernel_session_id.clone(),
            finance: Arc::clone(&self.finance),
            storage: self.storage.clone(),
            sandbox: Arc::clone(&self.sandbox),
            output_store: Arc::clone(&self.output_store),
            workspace_tx: self.workspace_tx.clone(),
            event_tx: events.clone(),
            cancel: cancel.clone(),
            budget: request.budget.clone(),
            tool_calls_used: Arc::clone(&tool_calls_used),
            created_artifact_ids: Arc::clone(&created_artifact_ids),
            approval_gate: Arc::clone(&self.approval_gate),
            current_plan: Arc::clone(&current_plan),
            plan_edited_by_agent,
            session_evidences: Arc::new(Mutex::new(Vec::new())),
        });

        let mut steps = initial_plan.steps;
        let task_type = initial_plan.task_type;
        let _ = events.send(AgentEvent::PlanUpdated(crate::events::ResearchPlan {
            goal: request.prompt.clone(),
            task_type: task_type.clone(),
            steps: steps.clone(),
        }));

        // Step 0.5: 若工作区存在用户导入文件且指令涉及本地资料/图谱/文件，先执行只读检视
        let mut imported_file_note: Option<(String, Option<folio_finance::EvidenceRef>)> = None;
        if let Ok(list_out) = env
            .execute_tool_json("list_workspace_files", json!({}), false, {
                let env = Arc::clone(&env);
                move |raw| {
                    Box::pin(async move {
                        let input: file_tools::ListWorkspaceFilesInput =
                            serde_json::from_value(raw).map_err(|e| e.to_string())?;
                        file_tools::run_list_workspace_files(env, input).await
                    })
                }
            })
            .await
            && let Some(files) = list_out
                .structured_data
                .get("files")
                .and_then(|v| v.as_array())
            && !files.is_empty()
        {
            let lower_prompt = request.prompt.to_lowercase();
            let matched_by_name = files.iter().find(|f| {
                f.get("name")
                    .and_then(|n| n.as_str())
                    .is_some_and(|n| lower_prompt.contains(&n.to_lowercase()))
            });
            let wants_file = matched_by_name.is_some()
                || [
                    "文件",
                    "资料",
                    "图谱",
                    "产业链",
                    "导入",
                    "graph",
                    "json",
                    "csv",
                ]
                .iter()
                .any(|kw| lower_prompt.contains(kw));
            if wants_file
                && let Some(target_file) = matched_by_name.or_else(|| files.first())
                && let Some(file_id) = target_file.get("id").and_then(|v| v.as_str())
                && let Ok(info_out) = env
                    .execute_tool_json(
                        "query_workspace_file",
                        json!({ "file_id": file_id, "op": "info" }),
                        false,
                        {
                            let env = Arc::clone(&env);
                            move |raw| {
                                Box::pin(async move {
                                    let input: file_tools::WorkspaceFileQueryInput =
                                        serde_json::from_value(raw).map_err(|e| e.to_string())?;
                                    file_tools::run_query_workspace_file(env, input).await
                                })
                            }
                        },
                    )
                    .await
            {
                let ev = info_out.evidence.first().cloned();
                imported_file_note = Some((info_out.summary, ev));
            }
        }

        // Step 1: 思考 + 阶段提示 + Quote & Historical Dataset Ref
        let _ = events.send(AgentEvent::ReasoningDelta(format!(
            "首先确认 {symbol} 最新盘口报价与历史 K 线区间，确保后续增长与估值模型使用一致的现价基准。"
        )));
        let _ = events.send(AgentEvent::TextDelta(format!(
            "先核对 **{symbol}** 的实时报价与历史走势数据，为后续财务与估值拆解建立基准。"
        )));

        let quote_out = env
            .execute_tool_json("get_quote", json!({ "symbol": &symbol }), false, {
                let env = Arc::clone(&env);
                move |raw| {
                    Box::pin(async move {
                        let input: market_tools::SymbolOnlyInput =
                            serde_json::from_value(raw).map_err(|e| e.to_string())?;
                        market_tools::run_get_quote(env, input).await
                    })
                }
            })
            .await
            .map_err(AgentError::Provider)?;

        if self.fault_mode == MockFaultMode::MidRunCancel {
            cancel.cancel();
        }
        check_cancel_or_delay(&cancel, self.step_delay).await?;

        match self.fault_mode {
            MockFaultMode::NetworkDrop => {
                return Err(AgentError::Provider(
                    "Simulated TCP connection reset while querying model upstream".to_string(),
                ));
            }
            MockFaultMode::InvalidModelJson => {
                return Err(AgentError::InvalidModelPayload(
                    "Model emitted malformed tool arguments: expected JSON object, got `{\"symbol\":`"
                        .to_string(),
                ));
            }
            MockFaultMode::RateLimited429 => {
                return Err(AgentError::RateLimited(
                    "Upstream HTTP 429 Too Many Requests (Retry-After: 5s)".to_string(),
                ));
            }
            MockFaultMode::ContextOrBudgetExceeded => {
                return Err(AgentError::BudgetOrContextExceeded(
                    "Context window exceeded 128,000 tokens".to_string(),
                ));
            }
            _ => {}
        }

        let hist_out = env
            .execute_tool_json(
                "get_historical_prices",
                json!({ "symbol": &symbol, "limit": 90 }),
                false,
                {
                    let env = Arc::clone(&env);
                    move |raw| {
                        Box::pin(async move {
                            let input: market_tools::HistoricalPricesInput =
                                serde_json::from_value(raw).map_err(|e| e.to_string())?;
                            market_tools::run_get_historical_prices(env, input).await
                        })
                    }
                },
            )
            .await
            .map_err(AgentError::Provider)?;

        if let Some(s) = steps.get_mut(0) {
            s.status = PlanStepStatus::Done;
        }
        if let Some(s) = steps.get_mut(1) {
            s.status = PlanStepStatus::InProgress;
        }
        let _ = events.send(AgentEvent::PlanUpdated(crate::events::ResearchPlan {
            goal: request.prompt.clone(),
            task_type: task_type.clone(),
            steps: steps.clone(),
        }));
        check_cancel_or_delay(&cancel, self.step_delay).await?;

        // Step 2: 思考 + 阶段提示 + Income & Cash Flow
        let _ = events.send(AgentEvent::ReasoningDelta(format!(
            "报价与 K 线数据已就绪，接下来抽取 {symbol} 利润表并计算多年度营收/利润增速，验证基本面成长动能。"
        )));
        let _ = events.send(AgentEvent::TextDelta(format!(
            "行情底座已就绪，接下来读取 **{symbol}** 历史利润表并测算多期成长指标。"
        )));
        let inc_out = env
            .execute_tool_json(
                "get_income_statement",
                json!({ "symbol": &symbol, "period": "annual", "limit": 4 }),
                false,
                {
                    let env = Arc::clone(&env);
                    move |raw| {
                        Box::pin(async move {
                            let input: fundamental_tools::StatementInput =
                                serde_json::from_value(raw).map_err(|e| e.to_string())?;
                            fundamental_tools::run_get_income_statement(env, input).await
                        })
                    }
                },
            )
            .await
            .map_err(AgentError::Provider)?;

        let growth_out = env
            .execute_tool_json(
                "calculate_growth_rates",
                json!({ "symbol": &symbol, "limit": 4 }),
                false,
                {
                    let env = Arc::clone(&env);
                    move |raw| {
                        Box::pin(async move {
                            let input: calc_tools::CalculateGrowthInput =
                                serde_json::from_value(raw).map_err(|e| e.to_string())?;
                            calc_tools::run_calculate_growth_rates(env, input).await
                        })
                    }
                },
            )
            .await
            .map_err(AgentError::Provider)?;

        if let Some(s) = steps.get_mut(1) {
            s.status = PlanStepStatus::Done;
        }
        if let Some(s) = steps.get_mut(2) {
            s.status = PlanStepStatus::InProgress;
        }
        let _ = events.send(AgentEvent::PlanUpdated(crate::events::ResearchPlan {
            goal: request.prompt.clone(),
            task_type: task_type.clone(),
            steps: steps.clone(),
        }));
        check_cancel_or_delay(&cancel, self.step_delay).await?;

        // Step 3: 思考 + 阶段提示 + DCF + Peer Comparison
        let _ = events.send(AgentEvent::ReasoningDelta(
            "结合现金流与增速假设运行两阶段 DCF 模型（WACC=9.5%, 永续增长=3.0%），并与同业估值倍数横向对照。".into(),
        ));
        let _ = events.send(AgentEvent::TextDelta(
            "已完成财务与成长指标提取，现在运行确定性 DCF 估值测算与同业估值对标。".into(),
        ));
        let dcf_out = env
            .execute_tool_json(
                "calculate_dcf",
                json!({
                    "symbol": &symbol,
                    "wacc": 0.095,
                    "growth_rate_yr1_to_5": 0.14,
                    "terminal_growth_rate": 0.03
                }),
                false,
                {
                    let env = Arc::clone(&env);
                    move |raw| {
                        Box::pin(async move {
                            let input: calc_tools::CalculateDcfInput =
                                serde_json::from_value(raw).map_err(|e| e.to_string())?;
                            calc_tools::run_calculate_dcf(env, input).await
                        })
                    }
                },
            )
            .await
            .map_err(AgentError::Provider)?;

        let peers: Vec<String> = if symbol == "NVDA" {
            vec!["NVDA".into(), "AMD".into(), "TSM".into()]
        } else {
            vec![symbol.clone(), "MSFT".into(), "AAPL".into()]
        };
        let peer_out = env
            .execute_tool_json("compare_companies", json!({ "symbols": peers }), false, {
                let env = Arc::clone(&env);
                move |raw| {
                    Box::pin(async move {
                        let input: calc_tools::CompareCompaniesInput =
                            serde_json::from_value(raw).map_err(|e| e.to_string())?;
                        calc_tools::run_compare_companies(env, input).await
                    })
                }
            })
            .await
            .map_err(AgentError::Provider)?;

        if let Some(s) = steps.get_mut(2) {
            s.status = PlanStepStatus::Done;
        }
        if let Some(s) = steps.get_mut(3) {
            s.status = PlanStepStatus::InProgress;
        }
        let _ = events.send(AgentEvent::PlanUpdated(crate::events::ResearchPlan {
            goal: request.prompt.clone(),
            task_type: task_type.clone(),
            steps: steps.clone(),
        }));
        check_cancel_or_delay(&cancel, self.step_delay).await?;

        // Step 4: 思考 + 阶段提示 + Chart + Traceable Research Report
        let _ = events.send(AgentEvent::ReasoningDelta(
            "将行情与 DCF 模型产物联动至工作区图表，并将关键指标证据链写入可追溯研究报告。".into(),
        ));
        let _ = events.send(AgentEvent::TextDelta(
            "正在打开技术图表并将本次可追溯分析报告落盘至工作区。".into(),
        ));
        let _ = env
            .execute_tool_json(
                "create_chart",
                json!({ "symbol": &symbol, "indicators": ["SMA20", "SMA50"] }),
                true,
                {
                    let env = Arc::clone(&env);
                    move |raw| {
                        Box::pin(async move {
                            let input: workspace_tools::CreateChartInput =
                                serde_json::from_value(raw).map_err(|e| e.to_string())?;
                            workspace_tools::run_create_chart(env, input).await
                        })
                    }
                },
            )
            .await
            .map_err(AgentError::Provider)?;

        let report_md = format!(
            "# {symbol} 投研深度分析报告（模拟演示闭环）\n\n\
             > 本报告由 Folio Agent Harness 调度强类型金融工具与纯 Rust 确定性计算引擎生成，所有核心数字均绑定可点击溯源证据链。\n\n\
             ## 1. 行情与行情数据集\n\
             - {}\n\
             - {}\n\n\
             ## 2. 财务表现与成长性\n\
             - {}\n\
             - {}\n\n\
             ## 3. 估值模型与同业对比\n\
             - {}\n\
             - {}\n\n\
             ## 4. 研究结论与风险提示\n\
             - 建议在右侧 **Artifacts / Evidence** 面板点击查看每一项指标的原始接口、报告期与 DCF 计算公式。\n\
             - 当前处于 **Mock 模拟数据演示模式**；在 Settings → Market Data 中填入 FMP API Key 与模型 Key 后可无缝切换至实时投研。",
            quote_out.summary,
            hist_out.summary,
            inc_out.summary,
            growth_out.summary,
            dcf_out.summary,
            peer_out.summary,
        );

        let mut evidence_inputs = Vec::new();
        for ev in quote_out
            .evidence
            .iter()
            .chain(inc_out.evidence.iter())
            .chain(dcf_out.evidence.iter())
            .chain(imported_file_note.as_ref().and_then(|(_, ev)| ev.as_ref()))
        {
            evidence_inputs.push(json!({
                "metric": ev.metric,
                "value": ev.value_text,
                "currency": ev.currency,
                "period": ev.period,
                "fiscal_year": ev.fiscal_year,
                "formula": ev.formula,
                "source": ev.source,
                "endpoint": ev.endpoint,
            }));
        }

        let report_title = format!("{symbol} Research Memo");
        let report_out = env
            .execute_tool_json(
                "create_research_report",
                json!({
                    "symbol": &symbol,
                    "title": &report_title,
                    "markdown_body": &report_md,
                    "evidence": evidence_inputs
                }),
                true,
                {
                    let env = Arc::clone(&env);
                    move |raw| {
                        Box::pin(async move {
                            let input: workspace_tools::CreateResearchReportInput =
                                serde_json::from_value(raw).map_err(|e| e.to_string())?;
                            workspace_tools::run_create_research_report(env, input).await
                        })
                    }
                },
            )
            .await
            .map_err(AgentError::Provider)?;

        for step in &mut steps {
            if matches!(
                step.status,
                PlanStepStatus::InProgress | PlanStepStatus::Pending
            ) {
                step.status = PlanStepStatus::Done;
            }
        }
        let _ = events.send(AgentEvent::PlanUpdated(crate::events::ResearchPlan {
            goal: request.prompt.clone(),
            task_type,
            steps,
        }));

        // 流式输出最终总结文本
        let file_line = imported_file_note
            .as_ref()
            .map(|(note, _)| format!("\n- **导入资料检视**：{note}"))
            .unwrap_or_default();
        let summary_text = format!(
            "已完成 **{symbol}** 的端到端研究闭环：\n\n\
             - **实时报价**：{}\n\
             - **成长指标**：{}\n\
             - **DCF 估值**：{}\n\
             - **研究产物**：{}{}\n\n\
             可在主工作区标签页直接查看 K 线图、同业对比表与可溯源研报。",
            quote_out.summary, growth_out.summary, dcf_out.summary, report_out.summary, file_line
        );

        let chars: Vec<char> = summary_text.chars().collect();
        for chunk in chars.chunks(12) {
            if cancel.is_cancelled() {
                return Err(AgentError::Cancelled);
            }
            let part: String = chunk.iter().collect();
            let _ = events.send(AgentEvent::TextDelta(part));
            tokio::time::sleep(Duration::from_millis(6)).await;
        }

        let tokens = 1_850u64;
        let used_calls = tool_calls_used.load(std::sync::atomic::Ordering::SeqCst);
        let _ = events.send(AgentEvent::UsageUpdated(TokenUsage {
            input_tokens: 1_200,
            output_tokens: 650,
            cached_input_tokens: 480,
            cache_creation_input_tokens: 120,
            total_tokens: tokens,
            tool_calls_used: used_calls,
        }));

        let artifact_ids = created_artifact_ids
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        Ok(AgentOutcome {
            session_id: request.session_id,
            final_text: summary_text,
            artifact_ids,
            tokens_used: tokens,
            tool_calls_used: used_calls,
        })
    }
}

fn detect_target_symbol(request: &AgentRequest) -> String {
    let upper = request.prompt.to_uppercase();
    for sym in ["NVDA", "AAPL", "MSFT", "AMD", "TSM"] {
        if upper.contains(sym) {
            return sym.to_string();
        }
    }
    request
        .active_symbol
        .clone()
        .unwrap_or_else(|| "NVDA".to_string())
}

async fn check_cancel_or_delay(
    cancel: &CancellationToken,
    delay: Duration,
) -> Result<(), AgentError> {
    tokio::select! {
        _ = cancel.cancelled() => Err(AgentError::Cancelled),
        _ = tokio::time::sleep(delay) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{BudgetPolicy, LlmProviderConfig, LlmProviderKind};
    use folio_credentials::CredentialRef;
    use folio_finance::MockFinancialProvider;
    use folio_sandbox::SandboxConfig;

    #[tokio::test]
    async fn mock_stream_never_splits_multibyte_utf8() {
        let tmp =
            std::env::temp_dir().join(format!("folio-mock-utf8-{}", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::create_dir_all(&tmp);
        let storage = StoragePool::connect_in_memory().await.unwrap();
        let finance: Arc<dyn FinancialDataProvider> = Arc::new(MockFinancialProvider::default());
        let sandbox =
            Arc::new(PythonSandbox::from_data_dir(&tmp, SandboxConfig::default()).unwrap());
        let (ws_tx, _ws_rx) = mpsc::unbounded_channel();

        let backend = Arc::new(
            MockAgentBackend::new(finance, storage.clone(), sandbox, ws_tx)
                .with_output_store(Arc::new(ToolOutputStore::new(tmp.join("outputs")))),
        );
        let runtime = crate::AgentRuntime::new(storage, crate::SkillsRegistry::load_default(None));

        let (tx, mut rx) = mpsc::unbounded_channel();
        let provider = LlmProviderConfig {
            id: "mock-demo".into(),
            kind: LlmProviderKind::MockDemo,
            display_name: "Mock Demo".into(),
            base_url: None,
            model: "folio-mock-analyst-v1".into(),
            credential_ref: CredentialRef::llm_provider("mock-demo").unwrap(),
            anthropic_version: None,
        };

        let handle = tokio::spawn(async move {
            runtime
                .run_session(
                    backend,
                    "请为 NVDA 撰写一份结构化投资备忘录".into(),
                    Some("NVDA".into()),
                    vec!["NVDA".into()],
                    Some("investment-memo".into()),
                    provider,
                    BudgetPolicy::default(),
                    tx,
                    CancellationToken::new(),
                )
                .await
        });

        let mut streamed = String::new();
        while let Some(ev) = rx.recv().await {
            if let AgentEvent::TextDelta(delta) = ev {
                assert!(
                    !delta.contains('\u{fffd}'),
                    "delta contained U+FFFD replacement char: {delta:?}"
                );
                streamed.push_str(&delta);
            }
        }
        let outcome = handle.await.unwrap().unwrap();
        assert!(!outcome.final_text.contains('\u{fffd}'));
        assert!(streamed.ends_with(&outcome.final_text));
        assert!(streamed.contains("已完成 **NVDA** 的端到端研究闭环"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
