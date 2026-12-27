pub mod calc_tools;
pub mod file_tools;
pub mod fundamental_tools;
pub mod market_tools;
pub mod output_query_tools;
pub mod sandbox_tools;
pub mod todo_tools;
pub mod workspace_tools;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use futures_util::FutureExt;
use rig::message::ToolName;
use rig::tool::{DynamicTool, ToolErrorKind, ToolExecutionError, ToolOutput as RigToolOutput};
use schemars::{JsonSchema, schema_for};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use folio_finance::{DataOriginKind, EvidenceRef, FinancialDataProvider};
use folio_storage::{
    ArtifactKind, ArtifactRecord, EvidenceRefRecord, SessionDao, StoragePool, now_iso8601,
};

use crate::events::{
    AgentEvent, ApprovalDecision, ApprovalRequest, ArtifactSummary, ResearchPlan,
    StatusNoticeEvent, ToolCallEvent, ToolResultEvent,
};
use crate::models::{BudgetPolicy, LlmProviderKind, ToolOutput, WorkspaceCommand};
use crate::output_store::{ToolOutputStore, build_fallback_truncation, build_preview};
use crate::schema_adapter::normalize_tool_schema;

pub const TOOL_NAMES: [&str; 26] = [
    "search_stock",
    "get_company_profile",
    "get_quote",
    "get_historical_prices",
    "get_income_statement",
    "get_balance_sheet",
    "get_cash_flow_statement",
    "get_key_metrics",
    "get_financial_ratios",
    "screen_stocks",
    "get_stock_news",
    "compare_companies",
    "calculate_dcf",
    "calculate_growth_rates",
    "calculate_technical_indicators",
    "create_chart",
    "create_research_report",
    "update_watchlist",
    "get_watchlist",
    "list_artifacts",
    "read_artifact",
    "list_workspace_files",
    "query_workspace_file",
    "output_query",
    "run_python_analysis",
    "update_todo_list",
];

#[async_trait::async_trait]
pub trait ApprovalGate: Send + Sync {
    async fn request_approval(&self, req: ApprovalRequest) -> ApprovalDecision;
}

/// 审批回调默认自动放行（用于非严格审批配置或无头测试）。
pub struct AutoApproveGate;

#[async_trait::async_trait]
impl ApprovalGate for AutoApproveGate {
    async fn request_approval(&self, _req: ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::Approve
    }
}

#[derive(Debug, Default)]
struct ToolCallLoopGuard {
    consecutive_failures: HashMap<String, u32>,
    readonly_counts: HashMap<String, u32>,
    total_consecutive_errors: u32,
}

#[derive(Debug, Default)]
struct SessionRuntimeGuards {
    budget_soft_warned: AtomicBool,
    loop_guard: Mutex<ToolCallLoopGuard>,
}

fn session_guards_registry() -> &'static Mutex<HashMap<String, Arc<SessionRuntimeGuards>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Arc<SessionRuntimeGuards>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn get_or_create_session_guards(session_id: &str) -> Arc<SessionRuntimeGuards> {
    let mut guard = session_guards_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if guard.len() > 256 {
        guard.clear();
    }
    Arc::clone(
        guard
            .entry(session_id.to_string())
            .or_insert_with(|| Arc::new(SessionRuntimeGuards::default())),
    )
}

/// 标记当前会话已触及预算软阈值（85%），后续工具返回值将向模型附带收敛指令。
pub fn mark_budget_soft_warning(session_id: &str) -> bool {
    let guards = get_or_create_session_guards(session_id);
    !guards.budget_soft_warned.swap(true, Ordering::SeqCst)
}

pub fn is_budget_soft_warned(session_id: &str) -> bool {
    get_or_create_session_guards(session_id)
        .budget_soft_warned
        .load(Ordering::SeqCst)
}

/// 清理会话结束后的运行时护栏状态，避免内存长期驻留。
pub fn clear_session_guards(session_id: &str) {
    if let Ok(mut guard) = session_guards_registry().lock() {
        guard.remove(session_id);
    }
}

fn canonicalize_json(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let sorted: BTreeMap<String, Value> = map
                .iter()
                .map(|(k, v)| (k.clone(), canonicalize_json(v)))
                .collect();
            Value::Object(sorted.into_iter().collect())
        }
        Value::Array(arr) => Value::Array(arr.iter().map(canonicalize_json).collect()),
        other => other.clone(),
    }
}

fn tool_call_fingerprint(tool_name: &str, args: &Value) -> String {
    let canonical = serde_json::to_string(&canonicalize_json(args)).unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(tool_name.as_bytes());
    hasher.update(b"|");
    hasher.update(canonical.as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("{tool_name}:{}", &digest[..16])
}

fn extract_panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_string()
    }
}

/// 统一的工具执行环境，同时服务于 `RigBackend` 与 `MockAgentBackend`。
#[derive(Clone)]
pub struct ToolRuntimeEnv {
    pub session_id: String,
    pub kernel_session_id: String,
    pub finance: Arc<dyn FinancialDataProvider>,
    pub storage: StoragePool,
    pub sandbox: Arc<folio_sandbox::PythonSandbox>,
    pub output_store: Arc<ToolOutputStore>,
    pub workspace_tx: mpsc::UnboundedSender<WorkspaceCommand>,
    pub event_tx: mpsc::UnboundedSender<AgentEvent>,
    pub cancel: CancellationToken,
    pub budget: BudgetPolicy,
    pub tool_calls_used: Arc<AtomicU32>,
    pub created_artifact_ids: Arc<Mutex<Vec<String>>>,
    pub approval_gate: Arc<dyn ApprovalGate>,
    pub current_plan: Arc<Mutex<ResearchPlan>>,
    pub plan_edited_by_agent: Arc<AtomicBool>,
    pub session_evidences: Arc<Mutex<Vec<EvidenceRef>>>,
}

impl ToolRuntimeEnv {
    pub fn record_artifact(&self, id: String, summary: ArtifactSummary) {
        if let Ok(mut guard) = self.created_artifact_ids.lock() {
            guard.push(id);
        }
        let _ = self.event_tx.send(AgentEvent::ArtifactCreated(summary));
    }

    pub async fn persist_artifact(
        &self,
        symbol: Option<&str>,
        kind: ArtifactKind,
        title: &str,
        content_json: Value,
        markdown_body: Option<String>,
        evidences: &[EvidenceRef],
    ) -> Result<String, String> {
        let artifact_id = format!("art-{}", Uuid::new_v4().simple());
        let now = now_iso8601();
        let record = ArtifactRecord {
            id: artifact_id.clone(),
            session_id: Some(self.session_id.clone()),
            symbol: symbol.map(|s| s.to_uppercase()),
            kind: kind.as_str().to_string(),
            title: title.to_string(),
            content_json: content_json.to_string(),
            markdown_body,
            created_at: now.clone(),
            updated_at: now,
            report_id: None,
            thread_id: Some(self.kernel_session_id.clone()),
        };

        let ev_records: Vec<EvidenceRefRecord> = evidences
            .iter()
            .map(|ev| EvidenceRefRecord {
                id: ev.id.clone(),
                artifact_id: artifact_id.clone(),
                symbol: ev.symbol.clone(),
                metric: ev.metric.clone(),
                value_text: ev.value_text.clone(),
                currency: ev.currency.clone(),
                period: ev.period.clone(),
                fiscal_year: ev.fiscal_year.map(i64::from),
                formula: ev.formula.clone(),
                source: ev.source.clone(),
                endpoint: ev.endpoint.clone(),
                retrieved_at: ev.retrieved_at.to_rfc3339(),
            })
            .collect();

        let dao = folio_storage::ArtifactDao::new(&self.storage);
        dao.save_with_evidence(&record, &ev_records)
            .await
            .map_err(|e| format!("failed to persist artifact: {e}"))?;

        self.record_artifact(
            artifact_id.clone(),
            ArtifactSummary {
                id: artifact_id.clone(),
                symbol: symbol.map(|s| s.to_uppercase()),
                kind: kind.as_str().to_string(),
                title: title.to_string(),
                evidence_count: evidences.len(),
            },
        );

        Ok(artifact_id)
    }

    /// 统一工具执行包装：取消/循环护栏检查 → 写操作审批门禁（带超时）→ 预算扣减 → 单步超时与 Panic 隔离执行 → 审计入库。
    pub async fn execute_tool_json(
        &self,
        tool_name: &str,
        args: Value,
        is_write_op: bool,
        runner: impl FnOnce(Value) -> Pin<Box<dyn Future<Output = Result<ToolOutput, String>> + Send>>,
    ) -> Result<ToolOutput, String> {
        if self.cancel.is_cancelled() {
            return Err("run cancelled".to_string());
        }

        let guards = get_or_create_session_guards(&self.session_id);
        let fingerprint = tool_call_fingerprint(tool_name, &args);

        // 1. 死循环 / 重复无效工具调用护栏（不消耗工具预算）
        if let Ok(lg) = guards.loop_guard.lock() {
            if lg.total_consecutive_errors >= 6 {
                let msg = format!(
                    "Loop guard halted `{tool_name}` after {} consecutive tool failures. Stop calling tools and synthesize final conclusions from available evidence.",
                    lg.total_consecutive_errors
                );
                let _ = self
                    .event_tx
                    .send(AgentEvent::StatusNotice(StatusNoticeEvent {
                        stage: "loop_guard".to_string(),
                        message: "检测到连续多次工具失败，已触发防死循环护栏并要求模型收敛结论"
                            .to_string(),
                        retry_attempt: None,
                        retry_max_attempts: None,
                    }));
                return Err(msg);
            }
            if lg
                .consecutive_failures
                .get(&fingerprint)
                .copied()
                .unwrap_or(0)
                >= 2
            {
                let msg = format!(
                    "Loop guard blocked repeated failing call `{tool_name}` with identical arguments (failed >= 2 times). Change arguments, try another tool, or synthesize your answer."
                );
                let _ = self
                    .event_tx
                    .send(AgentEvent::StatusNotice(StatusNoticeEvent {
                        stage: "loop_guard".to_string(),
                        message: format!(
                            "已拦截重复失败的工具调用 `{tool_name}`，引导模型调整策略"
                        ),
                        retry_attempt: None,
                        retry_max_attempts: None,
                    }));
                return Err(msg);
            }
            if !is_write_op && lg.readonly_counts.get(&fingerprint).copied().unwrap_or(0) >= 3 {
                let msg = format!(
                    "Loop guard blocked duplicate read-only call `{tool_name}` with identical arguments (>= 3 times). Reuse earlier results already in context instead of re-fetching."
                );
                let _ = self
                    .event_tx
                    .send(AgentEvent::StatusNotice(StatusNoticeEvent {
                        stage: "loop_guard".to_string(),
                        message: format!("已拦截重复只读调用 `{tool_name}`，避免无效上下文膨胀"),
                        retry_attempt: None,
                        retry_max_attempts: None,
                    }));
                return Err(msg);
            }
        }

        let step_timeout = Duration::from_secs(self.budget.step_timeout_secs.max(1));
        let redacted_args = redact_sensitive_json(&args);

        // 2. 写操作审批门禁：先审批后扣减预算，确保被拒绝的调用不消耗配额
        if is_write_op && self.budget.require_approval_for_writes {
            let approval_req = ApprovalRequest {
                approval_id: Uuid::new_v4().to_string(),
                tool_name: tool_name.to_string(),
                reason: format!("Confirm workspace/watchlist write via `{tool_name}`"),
                preview_args: redacted_args.clone(),
            };
            let _ = self
                .event_tx
                .send(AgentEvent::ApprovalRequested(approval_req.clone()));
            let decision = match tokio::time::timeout(
                step_timeout,
                self.approval_gate.request_approval(approval_req),
            )
            .await
            {
                Ok(d) => d,
                Err(_) => {
                    let _ = SessionDao::new(&self.storage)
                        .record_tool_audit(
                            &self.session_id,
                            tool_name,
                            &redacted_args.to_string(),
                            "denied",
                            Some(step_timeout.as_millis() as i64),
                            Some("approval request timed out"),
                        )
                        .await;
                    return Err(format!(
                        "tool `{tool_name}` approval timed out after {}s",
                        step_timeout.as_secs()
                    ));
                }
            };
            if decision == ApprovalDecision::Deny {
                let _ = SessionDao::new(&self.storage)
                    .record_tool_audit(
                        &self.session_id,
                        tool_name,
                        &redacted_args.to_string(),
                        "denied",
                        Some(0),
                        Some("denied by approval policy"),
                    )
                    .await;
                return Err(format!("tool `{tool_name}` denied by user"));
            }
        }

        // 3. 原子扣减工具调用配额（不透支）
        let used = match self.tool_calls_used.try_update(
            Ordering::SeqCst,
            Ordering::SeqCst,
            |cur| {
                if cur < self.budget.max_tool_calls {
                    Some(cur + 1)
                } else {
                    None
                }
            },
        ) {
            Ok(prev) => prev + 1,
            Err(cur) => {
                return Err(format!(
                    "tool call budget exceeded ({cur} >= {}). Stop calling tools and synthesize final conclusions immediately.",
                    self.budget.max_tool_calls
                ));
            }
        };

        if self.budget.max_tool_calls > 0
            && (used * 100) >= (self.budget.max_tool_calls * 85)
            && mark_budget_soft_warning(&self.session_id)
        {
            let _ = self
                .event_tx
                .send(AgentEvent::StatusNotice(StatusNoticeEvent {
                    stage: "budget_warning".to_string(),
                    message: format!(
                        "工具调用已达 {used}/{} 次（>=85%），已提示模型停止新增取数并准备收敛结论",
                        self.budget.max_tool_calls
                    ),
                    retry_attempt: None,
                    retry_max_attempts: None,
                }));
        }

        let call_id = Uuid::new_v4().to_string();
        let _ = self
            .event_tx
            .send(AgentEvent::ToolCallStarted(ToolCallEvent {
                call_id: call_id.clone(),
                tool_name: tool_name.to_string(),
                redacted_args: redacted_args.clone(),
                started_at: Utc::now(),
            }));

        // 4. 单步超时 + 取消感知 + Panic 隔离执行
        let started = Instant::now();
        let exec_fut = AssertUnwindSafe(runner(args)).catch_unwind();
        let mut res: Result<ToolOutput, String> = tokio::select! {
            _ = self.cancel.cancelled() => Err("run cancelled".to_string()),
            timed = tokio::time::timeout(step_timeout, exec_fut) => {
                match timed {
                    Ok(Ok(inner_res)) => inner_res,
                    Ok(Err(panic_payload)) => {
                        let panic_msg = extract_panic_message(panic_payload);
                        tracing::error!(tool = tool_name, panic = %panic_msg, "tool execution panicked");
                        Err(format!("tool `{tool_name}` panicked internally: {panic_msg}"))
                    }
                    Err(_) => Err(format!(
                        "tool `{tool_name}` timed out after {}s (step_timeout_secs)",
                        step_timeout.as_secs()
                    )),
                }
            }
        };
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let session_dao = SessionDao::new(&self.storage);

        // 先保留给 UI 的简洁摘要，再按需对返回模型的输出做落盘或注入软预算提示
        let ui_summary_opt = res.as_ref().ok().map(|out| out.summary.clone());

        if let Ok(ref mut out) = res
            && tool_name != "output_query"
        {
            let redacted_data = redact_sensitive_json(&out.structured_data);
            if let Ok(pretty) = serde_json::to_string_pretty(&redacted_data)
                && pretty.len() > self.output_store.threshold_bytes()
            {
                if let Some(receipt) =
                    self.output_store
                        .store(&self.kernel_session_id, tool_name, &pretty)
                {
                    let preview = build_preview(&receipt, &pretty);
                    out.summary.push_str(&format!(
                        " [Full output ({} bytes, {} lines) stored as ref=\"{}\"; use `output_query` to inspect]",
                        receipt.orig_bytes, receipt.line_count, receipt.ref_id
                    ));
                    out.structured_data = serde_json::json!({
                        "stored_output": true,
                        "ref": receipt.ref_id,
                        "tool": tool_name,
                        "orig_bytes": receipt.orig_bytes,
                        "line_count": receipt.line_count,
                        "preview": preview,
                    });
                } else {
                    out.structured_data = serde_json::json!({
                        "truncated": true,
                        "orig_bytes": pretty.len(),
                        "preview": build_fallback_truncation(&pretty),
                    });
                }
            }
        }

        if let Ok(ref mut out) = res
            && guards.budget_soft_warned.load(Ordering::SeqCst)
            && tool_name != "create_research_report"
            && tool_name != "update_todo_list"
        {
            out.summary.push_str(
                " [BUDGET NOTICE: Approaching session budget limit (>=85%). Stop fetching new data and immediately synthesize your findings via `create_research_report` or final answer.]",
            );
        }

        // 更新死循环护栏计数器
        if let Ok(mut lg) = guards.loop_guard.lock() {
            match &res {
                Ok(_) => {
                    lg.total_consecutive_errors = 0;
                    lg.consecutive_failures.remove(&fingerprint);
                    if !is_write_op {
                        *lg.readonly_counts.entry(fingerprint).or_insert(0) += 1;
                    }
                }
                Err(err_msg) => {
                    if !err_msg.contains("cancelled") {
                        lg.total_consecutive_errors = lg.total_consecutive_errors.saturating_add(1);
                        *lg.consecutive_failures.entry(fingerprint).or_insert(0) += 1;
                    }
                }
            }
        }

        match &res {
            Ok(out) => {
                if !out.evidence.is_empty()
                    && let Ok(mut guard) = self.session_evidences.lock()
                {
                    guard.extend(out.evidence.iter().cloned());
                }
                let _ = session_dao
                    .record_tool_audit(
                        &self.session_id,
                        tool_name,
                        &redacted_args.to_string(),
                        "succeeded",
                        Some(elapsed_ms as i64),
                        None,
                    )
                    .await;
                let _ = self
                    .event_tx
                    .send(AgentEvent::ToolCallCompleted(ToolResultEvent {
                        call_id,
                        tool_name: tool_name.to_string(),
                        succeeded: true,
                        summary: ui_summary_opt.unwrap_or_else(|| out.summary.clone()),
                        artifact_ids: out.artifact_ids.clone(),
                        evidence: out.evidence.clone(),
                        duration_ms: elapsed_ms,
                        structured_data: Some(redact_sensitive_json(&out.structured_data)),
                    }));
            }
            Err(err) => {
                let audit_status = if err == "run cancelled" {
                    "cancelled"
                } else {
                    "failed"
                };
                let _ = session_dao
                    .record_tool_audit(
                        &self.session_id,
                        tool_name,
                        &redacted_args.to_string(),
                        audit_status,
                        Some(elapsed_ms as i64),
                        Some(err),
                    )
                    .await;
                let _ = self
                    .event_tx
                    .send(AgentEvent::ToolCallCompleted(ToolResultEvent {
                        call_id,
                        tool_name: tool_name.to_string(),
                        succeeded: false,
                        summary: err.clone(),
                        artifact_ids: Vec::new(),
                        evidence: Vec::new(),
                        duration_ms: elapsed_ms,
                        structured_data: None,
                    }));
            }
        }

        res
    }
}

/// 生成供 `RigBackend` 使用的 26 个 `DynamicTool`（经过多厂商 Schema 裁剪适配与 `$ref` 展开）。
pub fn build_rig_tools(
    env: Arc<ToolRuntimeEnv>,
    provider_kind: LlmProviderKind,
) -> Vec<DynamicTool> {
    vec![
        make_tool::<market_tools::SearchStockInput, _, _>(
            "search_stock",
            "Search stocks by ticker symbol or company name using FMP Stable API.",
            false,
            provider_kind,
            Arc::clone(&env),
            market_tools::run_search_stock,
        ),
        make_tool::<market_tools::SymbolOnlyInput, _, _>(
            "get_company_profile",
            "Fetch detailed company profile, sector, industry, CEO, market cap, and description.",
            false,
            provider_kind,
            Arc::clone(&env),
            market_tools::run_get_company_profile,
        ),
        make_tool::<market_tools::SymbolOnlyInput, _, _>(
            "get_quote",
            "Fetch latest stock quote (price, change, day range, 52-week range, market cap, volume).",
            false,
            provider_kind,
            Arc::clone(&env),
            market_tools::run_get_quote,
        ),
        make_tool::<market_tools::HistoricalPricesInput, _, _>(
            "get_historical_prices",
            "Fetch historical OHLCV candles, store the dataset as a local artifact reference (dataset_id), and return statistical summary.",
            false,
            provider_kind,
            Arc::clone(&env),
            market_tools::run_get_historical_prices,
        ),
        make_tool::<fundamental_tools::StatementInput, _, _>(
            "get_income_statement",
            "Fetch income statements (revenue, gross profit, operating income, net income, EPS).",
            false,
            provider_kind,
            Arc::clone(&env),
            fundamental_tools::run_get_income_statement,
        ),
        make_tool::<fundamental_tools::StatementInput, _, _>(
            "get_balance_sheet",
            "Fetch balance sheet statements (cash, investments, assets, debt, equity).",
            false,
            provider_kind,
            Arc::clone(&env),
            fundamental_tools::run_get_balance_sheet,
        ),
        make_tool::<fundamental_tools::StatementInput, _, _>(
            "get_cash_flow_statement",
            "Fetch cash flow statements (operating cash flow, capex, free cash flow, buybacks).",
            false,
            provider_kind,
            Arc::clone(&env),
            fundamental_tools::run_get_cash_flow_statement,
        ),
        make_tool::<fundamental_tools::StatementInput, _, _>(
            "get_key_metrics",
            "Fetch key valuation and efficiency metrics (P/E, EV/EBITDA, P/S, P/B, ROE, ROIC).",
            false,
            provider_kind,
            Arc::clone(&env),
            fundamental_tools::run_get_key_metrics,
        ),
        make_tool::<fundamental_tools::StatementInput, _, _>(
            "get_financial_ratios",
            "Fetch profitability, liquidity, and leverage ratios (margins, current ratio, D/E).",
            false,
            provider_kind,
            Arc::clone(&env),
            fundamental_tools::run_get_financial_ratios,
        ),
        make_tool::<market_tools::ScreenStocksInput, _, _>(
            "screen_stocks",
            "Screen stocks by sector, exchange, market capitalization range, and beta.",
            false,
            provider_kind,
            Arc::clone(&env),
            market_tools::run_screen_stocks,
        ),
        make_tool::<market_tools::StockNewsInput, _, _>(
            "get_stock_news",
            "Fetch recent stock news articles and headlines for a ticker symbol.",
            false,
            provider_kind,
            Arc::clone(&env),
            market_tools::run_get_stock_news,
        ),
        make_tool::<calc_tools::CompareCompaniesInput, _, _>(
            "compare_companies",
            "Compare multiple peer companies across price, market cap, revenue growth, margins, FCF, P/E, EV/EBITDA, and ROE, saving a comparison table artifact.",
            false,
            provider_kind,
            Arc::clone(&env),
            calc_tools::run_compare_companies,
        ),
        make_tool::<calc_tools::CalculateDcfInput, _, _>(
            "calculate_dcf",
            "Run deterministic two-stage DCF valuation with WACC/terminal-growth sensitivity matrix and save valuation artifact with formula evidence.",
            false,
            provider_kind,
            Arc::clone(&env),
            calc_tools::run_calculate_dcf,
        ),
        make_tool::<calc_tools::CalculateGrowthInput, _, _>(
            "calculate_growth_rates",
            "Deterministically compute YoY growth and multi-year CAGR for revenue, operating income, net income, and FCF.",
            false,
            provider_kind,
            Arc::clone(&env),
            calc_tools::run_calculate_growth_rates,
        ),
        make_tool::<calc_tools::CalculateIndicatorsInput, _, _>(
            "calculate_technical_indicators",
            "Compute SMA(5/20/50), EMA(12/26), RSI(14), MACD(12,26,9), and Bollinger Bands(20,2) from historical candles.",
            false,
            provider_kind,
            Arc::clone(&env),
            calc_tools::run_calculate_technical_indicators,
        ),
        make_tool::<workspace_tools::CreateChartInput, _, _>(
            "create_chart",
            "Open or update the native GPUI candlestick chart pane for a symbol with optional indicator overlays.",
            true,
            provider_kind,
            Arc::clone(&env),
            workspace_tools::run_create_chart,
        ),
        make_tool::<workspace_tools::CreateResearchReportInput, _, _>(
            "create_research_report",
            "Persist a structured Markdown research report artifact linked to verifiable EvidenceRefs and open it in the workspace.",
            true,
            provider_kind,
            Arc::clone(&env),
            workspace_tools::run_create_research_report,
        ),
        make_tool::<workspace_tools::UpdateWatchlistInput, _, _>(
            "update_watchlist",
            "Add or remove a stock ticker in the local SQLite watchlist and refresh the sidebar.",
            true,
            provider_kind,
            Arc::clone(&env),
            workspace_tools::run_update_watchlist,
        ),
        make_tool::<workspace_tools::GetWatchlistInput, _, _>(
            "get_watchlist",
            "Read all stock symbols and metadata currently saved in the user's watchlist.",
            false,
            provider_kind,
            Arc::clone(&env),
            workspace_tools::run_get_watchlist,
        ),
        make_tool::<workspace_tools::ListArtifactsInput, _, _>(
            "list_artifacts",
            "List saved research reports, DCF models, charts, and quantitative analysis artifacts in the workspace.",
            false,
            provider_kind,
            Arc::clone(&env),
            workspace_tools::run_list_artifacts,
        ),
        make_tool::<workspace_tools::ReadArtifactInput, _, _>(
            "read_artifact",
            "Read the structured JSON content and Markdown body of an existing workspace artifact by ID. Large payloads are automatically offloaded to disk with a `[STORED OUTPUT ref=\"out-N\"]` preview inspectable via `output_query`.",
            false,
            provider_kind,
            Arc::clone(&env),
            workspace_tools::run_read_artifact,
        ),
        make_tool::<file_tools::ListWorkspaceFilesInput, _, _>(
            "list_workspace_files",
            "List user-imported local research files (JSON graphs, CSVs, Markdown notes, reports) currently attached to the workspace.",
            false,
            provider_kind,
            Arc::clone(&env),
            file_tools::run_list_workspace_files,
        ),
        make_tool::<file_tools::WorkspaceFileQueryInput, _, _>(
            "query_workspace_file",
            "Safely inspect or search a user-imported workspace file by `file_id` or exact `name` (capped at 12 KiB). Supports `info`, `head`, `tail`, `lines`, `grep`, `json_path`, and `json_search` (for large graphs like industry-chain JSONs).",
            false,
            provider_kind,
            Arc::clone(&env),
            file_tools::run_query_workspace_file,
        ),
        make_tool::<output_query_tools::OutputQueryInput, _, _>(
            "output_query",
            "Query a stored large tool output referenced by `[STORED OUTPUT ref=\"out-N\" ...]` in this conversation. Supports `head`, `tail`, `lines` (1-based inclusive), `grep` (regex), `wc`, and `json_path` (dot-path inspection).",
            false,
            provider_kind,
            Arc::clone(&env),
            output_query_tools::run_output_query,
        ),
        make_tool::<sandbox_tools::RunPythonAnalysisInput, _, _>(
            "run_python_analysis",
            "Execute Python quantitative analysis in the conversation's persistent Wasm sandbox (numpy/scipy/pandas/statsmodels/sklearn + `folio` SDK). Kernel variables persist across calls until `folio.release`/`clear`/`close` or `reset_kernel=true`.",
            false,
            provider_kind,
            Arc::clone(&env),
            sandbox_tools::run_python_analysis,
        ),
        make_tool::<todo_tools::UpdateTodoListInput, _, _>(
            "update_todo_list",
            "Update, add, reorder, or mark done/skipped steps in the workspace's preset research todo list (`status`: `pending`, `in_progress`, `done`, `skipped`, `failed`). Always pass the full ordered `steps` array so the user sees accurate live progress.",
            false,
            provider_kind,
            env,
            todo_tools::run_update_todo_list,
        ),
    ]
}

/// 校验工具名称列表，确保包含全部 26 个强类型工具且不含通用 `call_fmp_api`。
pub fn validate_tool_registry(tools: &[DynamicTool]) -> Result<HashSet<String>, String> {
    let names: HashSet<String> = tools
        .iter()
        .map(|t| t.name().as_str().to_string())
        .collect();
    if names.contains("call_fmp_api") {
        return Err("forbidden generic tool `call_fmp_api` found".to_string());
    }
    for required in TOOL_NAMES {
        if !names.contains(required) {
            return Err(format!("missing required tool `{required}`"));
        }
    }
    Ok(names)
}

fn make_tool<I, F, Fut>(
    name: &'static str,
    description: &'static str,
    is_write_op: bool,
    provider_kind: LlmProviderKind,
    env: Arc<ToolRuntimeEnv>,
    handler: F,
) -> DynamicTool
where
    I: JsonSchema + DeserializeOwned + Send + Sync + 'static,
    F: Fn(Arc<ToolRuntimeEnv>, I) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<ToolOutput, String>> + Send + 'static,
{
    let raw_schema = schema_for!(I).to_value();
    let schema = normalize_tool_schema(raw_schema, provider_kind);
    let handler = Arc::new(handler);
    let tool_name = ToolName::new(name).expect("valid static tool name");

    DynamicTool::new(tool_name, description, schema, move |args| {
        let env = Arc::clone(&env);
        let handler = Arc::clone(&handler);
        Box::pin(async move {
            let env_for_runner = Arc::clone(&env);
            let output = env
                .execute_tool_json(name, args, is_write_op, move |raw_args| {
                    Box::pin(async move {
                        let typed: I = serde_json::from_value(raw_args)
                            .map_err(|e| format!("invalid arguments for `{name}`: {e}"))?;
                        handler(env_for_runner, typed).await
                    })
                })
                .await
                .map_err(|msg| ToolExecutionError::new(ToolErrorKind::Other, msg))?;

            let mut model_output = output;
            if model_output.evidence.len() > 16 {
                model_output.evidence.truncate(10);
            }
            Ok(RigToolOutput::json(
                serde_json::to_value(&model_output).unwrap_or(Value::Null),
            ))
        })
    })
}

#[allow(clippy::too_many_arguments)]
pub fn make_evidence(
    symbol: &str,
    metric: &str,
    value_text: impl Into<String>,
    currency: Option<String>,
    period: Option<String>,
    fiscal_year: Option<i32>,
    formula: Option<String>,
    source: &str,
    endpoint: &str,
    origin_kind: DataOriginKind,
) -> EvidenceRef {
    EvidenceRef {
        id: Uuid::new_v4().to_string(),
        symbol: symbol.to_uppercase(),
        metric: metric.to_string(),
        value_text: value_text.into(),
        currency,
        period,
        fiscal_year,
        formula,
        source: source.to_string(),
        endpoint: endpoint.to_string(),
        origin_kind,
        retrieved_at: Utc::now(),
    }
}

pub fn to_json_val<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn redact_sensitive_json(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                let lower = k.to_lowercase();
                if lower.contains("key")
                    || lower.contains("secret")
                    || lower.contains("token")
                    || lower.contains("password")
                {
                    out.insert(k.clone(), Value::String("[REDACTED]".to_string()));
                } else {
                    out.insert(k.clone(), redact_sensitive_json(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(redact_sensitive_json).collect()),
        other => other.clone(),
    }
}
