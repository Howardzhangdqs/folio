pub mod calc_tools;
pub mod fundamental_tools;
pub mod market_tools;
pub mod output_query_tools;
pub mod sandbox_tools;
pub mod todo_tools;
pub mod workspace_tools;

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use chrono::Utc;
use rig::message::ToolName;
use rig::tool::{DynamicTool, ToolErrorKind, ToolExecutionError, ToolOutput as RigToolOutput};
use schemars::{JsonSchema, schema_for};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use folio_finance::{DataOriginKind, EvidenceRef, FinancialDataProvider};
use folio_storage::{
    ArtifactKind, ArtifactRecord, EvidenceRefRecord, SessionDao, StoragePool, now_iso8601,
};

use crate::events::{
    AgentEvent, ApprovalDecision, ApprovalRequest, ArtifactSummary, ResearchPlan, ToolCallEvent,
    ToolResultEvent,
};
use crate::models::{BudgetPolicy, LlmProviderKind, ToolOutput, WorkspaceCommand};
use crate::output_store::{ToolOutputStore, build_fallback_truncation, build_preview};
use crate::schema_adapter::normalize_tool_schema;

pub const TOOL_NAMES: [&str; 24] = [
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

    /// 统一工具执行包装：预算门禁 → 写操作审批门禁 → 发射事件 → 执行 → 审计入库。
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

        let used = self.tool_calls_used.fetch_add(1, Ordering::SeqCst) + 1;
        if used > self.budget.max_tool_calls {
            return Err(format!(
                "tool call budget exceeded ({used} > {})",
                self.budget.max_tool_calls
            ));
        }

        let redacted_args = redact_sensitive_json(&args);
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
            if self.approval_gate.request_approval(approval_req).await == ApprovalDecision::Deny {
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

        let call_id = Uuid::new_v4().to_string();
        let _ = self
            .event_tx
            .send(AgentEvent::ToolCallStarted(ToolCallEvent {
                call_id: call_id.clone(),
                tool_name: tool_name.to_string(),
                redacted_args: redacted_args.clone(),
                started_at: Utc::now(),
            }));

        let started = Instant::now();
        let mut res = runner(args).await;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let session_dao = SessionDao::new(&self.storage);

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
                        summary: out.summary.clone(),
                        artifact_ids: out.artifact_ids.clone(),
                        evidence: out.evidence.clone(),
                        duration_ms: elapsed_ms,
                    }));
            }
            Err(err) => {
                let _ = session_dao
                    .record_tool_audit(
                        &self.session_id,
                        tool_name,
                        &redacted_args.to_string(),
                        "failed",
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
                    }));
            }
        }

        res
    }
}

/// 生成供 `RigBackend` 使用的 18 个 `DynamicTool`（经过多厂商 Schema 裁剪适配）。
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
            "Execute Python quantitative analysis code inside the conversation's persistent Wasm sandbox kernel (variables persist across calls until explicitly released via `folio.release(...)`, `folio.clear()`, `folio.close()`, or `reset_kernel=true`). Pre-installed numpy/scipy/pandas/statsmodels/sklearn. Core `folio` SDK: `folio.get_watchlist()`, `folio.get_quote(symbol)`, `folio.get_candles(symbol, range='1Y', days=None, limit=None)`, `folio.get_candles_batch(symbols, range='1Y', days=None, limit=None)`, `folio.get_financials(symbol, period='annual', limit=5)`, `folio.read_artifact(id)`, `folio.load_artifact_tables(id)`, `folio.load_artifact_series(id)`, `folio.emit_metrics(title, dict)`, `folio.emit_table(title, df)`, `folio.emit_series(title, x, dict)`, `folio.vars()`, `folio.release(...)`.",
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

/// 校验工具名称列表，确保包含全部 22 个强类型工具且不含通用 `call_fmp_api`。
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
