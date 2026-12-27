use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use secrecy::SecretString;
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use folio_agent::{
    AgentBackend, AgentError, AgentEvent, AgentOutcome, AgentRuntime, ApprovalDecision,
    ApprovalRequest, BudgetPolicy, ConnectionTestReport, KernelPromptContext, LlmProviderConfig,
    LlmProviderKind, LlmProviderProfile, LlmProviderProfileMeta, MockAgentBackend,
    ModelCapabilityConfig, ModelRole, ModelTaskAssignments, ModelTaskBinding, ModelTaskKind,
    RigBackend, SkillsRegistry, ToolOutputStore, WatchlistScanInputItem, WorkspaceCommand,
    audit_artifact_evidences_batch, audit_evidence_record, explain_evidence_item,
    explain_financial_cell, fetch_remote_models, generate_session_title, scan_watchlist_movers,
    sha256_hex, test_provider_connection, tools::ApprovalGate, try_generate_session_title,
};
use folio_credentials::{CredentialManager, CredentialRef, CredentialStatus};
use folio_finance::{
    AnalystEstimateRow, BalanceSheetRow, Candle, CashFlowRow, CompanyProfile, DataError,
    EarningsTranscript, FinancialDataProvider, FinancialRatiosRow, FinancialStatements,
    FmpProvider, FmpRequestScheduler, HistoricalPriceRequest, IncomeStatementRow, KeyMetricsRow,
    MockFinancialProvider, ProviderCapabilities, Quote, RevenueSegmentItem, ScreenerFilter,
    ScreenerResult, StatementRequest, StockNewsItem, Symbol, SymbolSearchHit,
};
use folio_sandbox::{
    KernelReleaseNotice, KernelReleaseReason, KernelStateSnapshot, PythonSandbox, RuntimeStatus,
    SandboxConfig,
};
use folio_storage::{
    AgentEventRecord, ArtifactDao, ArtifactKind, ArtifactRecord, CacheDao, DEFAULT_WATCHLIST_ID,
    EvidenceExplanationRecord, EvidenceRefRecord, FastInsightDao, FastInsightRecord,
    MarketCacheStats, NewFastInsight, ProviderCategory, ProviderConfigRecord, ProviderDao,
    SessionDao, SessionRecord, StoragePool, WatchlistDao, WatchlistItemRecord, WorkspaceFileDao,
    WorkspaceFileRecord, now_iso8601,
};

use crate::market_cache::MarketDataCache;

/// 动态可切换的数据源网关（全局共享单个 `FmpRequestScheduler` 与二级行情缓存），
/// 实现人机共用底层金融服务，并支持 Mock 演示与真实 BYOK FMP 模式无缝切换。
pub struct DynamicFinanceProvider {
    scheduler: Arc<FmpRequestScheduler>,
    mock: Arc<MockFinancialProvider>,
    active: RwLock<Arc<dyn FinancialDataProvider>>,
    is_mock_mode: RwLock<bool>,
    cache: Arc<MarketDataCache>,
}

impl DynamicFinanceProvider {
    pub fn new_mock(storage: StoragePool) -> Self {
        // 统一由 MarketDataCache 承担 L1/L2 缓存与 singleflight，调度器仅保留并发与限流控制。
        let scheduler = Arc::new(FmpRequestScheduler::new(4, 60, Duration::ZERO));
        let mock = Arc::new(MockFinancialProvider::new());
        let active: Arc<dyn FinancialDataProvider> = mock.clone();
        Self {
            scheduler,
            mock,
            active: RwLock::new(active),
            is_mock_mode: RwLock::new(true),
            cache: Arc::new(MarketDataCache::new(storage)),
        }
    }

    pub fn switch_to_mock(&self) {
        if let Ok(mut w) = self.active.write() {
            *w = self.mock.clone();
        }
        if let Ok(mut flag) = self.is_mock_mode.write() {
            *flag = true;
        }
    }

    pub fn switch_to_fmp_with_caps(
        &self,
        api_key: SecretString,
        saved_caps: Option<ProviderCapabilities>,
    ) -> Result<(), DataError> {
        let mut fmp = FmpProvider::new(api_key, Arc::clone(&self.scheduler))?;
        if let Some(caps) = saved_caps {
            fmp = fmp.with_capabilities(caps);
        }
        let fmp = Arc::new(fmp);
        if let Ok(mut w) = self.active.write() {
            *w = fmp;
        }
        if let Ok(mut flag) = self.is_mock_mode.write() {
            *flag = false;
        }
        Ok(())
    }

    pub fn is_mock_mode(&self) -> bool {
        self.is_mock_mode.read().map(|g| *g).unwrap_or(true)
    }

    pub fn scheduler(&self) -> Arc<FmpRequestScheduler> {
        Arc::clone(&self.scheduler)
    }

    fn current(&self) -> Arc<dyn FinancialDataProvider> {
        self.active
            .read()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|_| self.mock.clone())
    }

    pub async fn force_refresh_quote(
        &self,
        symbol: &Symbol,
        cancel: CancellationToken,
    ) -> Result<Quote, DataError> {
        if self.is_mock_mode() {
            return self.mock.quote(symbol, cancel).await;
        }
        let provider = self.current();
        self.cache
            .quote(provider.as_ref(), symbol, true, cancel)
            .await
    }

    pub async fn sync_candles_incremental(
        &self,
        request: HistoricalPriceRequest,
        force: bool,
        cancel: CancellationToken,
    ) -> Result<Vec<Candle>, DataError> {
        if self.is_mock_mode() {
            return self.mock.historical_prices(request, cancel).await;
        }
        let provider = self.current();
        self.cache
            .historical_prices_incremental(provider.as_ref(), request, force, cancel)
            .await
    }

    pub async fn clear_market_cache(&self) -> Result<u64, String> {
        self.scheduler.clear_cache().await;
        self.cache.clear_all().await
    }

    pub async fn market_cache_stats(&self) -> MarketCacheStats {
        self.cache.stats().await
    }
}

#[async_trait]
impl FinancialDataProvider for DynamicFinanceProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        self.current().capabilities()
    }

    async fn search(
        &self,
        query: &str,
        cancel: CancellationToken,
    ) -> Result<Vec<SymbolSearchHit>, DataError> {
        if self.is_mock_mode() {
            return self.mock.search(query, cancel).await;
        }
        let provider = self.current();
        self.cache.search(provider.as_ref(), query, cancel).await
    }

    async fn quote(&self, symbol: &Symbol, cancel: CancellationToken) -> Result<Quote, DataError> {
        if self.is_mock_mode() {
            return self.mock.quote(symbol, cancel).await;
        }
        let provider = self.current();
        self.cache
            .quote(provider.as_ref(), symbol, false, cancel)
            .await
    }

    async fn company_profile(
        &self,
        symbol: &Symbol,
        cancel: CancellationToken,
    ) -> Result<CompanyProfile, DataError> {
        if self.is_mock_mode() {
            return self.mock.company_profile(symbol, cancel).await;
        }
        let provider = self.current();
        self.cache
            .company_profile(provider.as_ref(), symbol, cancel)
            .await
    }

    async fn historical_prices(
        &self,
        request: HistoricalPriceRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<Candle>, DataError> {
        if self.is_mock_mode() {
            return self.mock.historical_prices(request, cancel).await;
        }
        let provider = self.current();
        self.cache
            .historical_prices_incremental(provider.as_ref(), request, false, cancel)
            .await
    }

    async fn income_statements(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<IncomeStatementRow>, DataError> {
        if self.is_mock_mode() {
            return self.mock.income_statements(request, cancel).await;
        }
        let provider = self.current();
        self.cache
            .income_statements(provider.as_ref(), request, cancel)
            .await
    }

    async fn balance_sheets(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<BalanceSheetRow>, DataError> {
        if self.is_mock_mode() {
            return self.mock.balance_sheets(request, cancel).await;
        }
        let provider = self.current();
        self.cache
            .balance_sheets(provider.as_ref(), request, cancel)
            .await
    }

    async fn cash_flows(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<CashFlowRow>, DataError> {
        if self.is_mock_mode() {
            return self.mock.cash_flows(request, cancel).await;
        }
        let provider = self.current();
        self.cache
            .cash_flows(provider.as_ref(), request, cancel)
            .await
    }

    async fn key_metrics(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<KeyMetricsRow>, DataError> {
        if self.is_mock_mode() {
            return self.mock.key_metrics(request, cancel).await;
        }
        let provider = self.current();
        self.cache
            .key_metrics(provider.as_ref(), request, cancel)
            .await
    }

    async fn financial_ratios(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<FinancialRatiosRow>, DataError> {
        if self.is_mock_mode() {
            return self.mock.financial_ratios(request, cancel).await;
        }
        let provider = self.current();
        self.cache
            .financial_ratios(provider.as_ref(), request, cancel)
            .await
    }

    async fn financial_statements(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<FinancialStatements, DataError> {
        if self.is_mock_mode() {
            return self.mock.financial_statements(request, cancel).await;
        }
        let provider = self.current();
        self.cache
            .financial_statements(provider.as_ref(), request, cancel)
            .await
    }

    async fn screen_stocks(
        &self,
        filter: ScreenerFilter,
        cancel: CancellationToken,
    ) -> Result<Vec<ScreenerResult>, DataError> {
        if self.is_mock_mode() {
            return self.mock.screen_stocks(filter, cancel).await;
        }
        let provider = self.current();
        self.cache
            .screen_stocks(provider.as_ref(), filter, cancel)
            .await
    }

    async fn analyst_estimates(
        &self,
        symbol: &Symbol,
        limit: usize,
        cancel: CancellationToken,
    ) -> Result<Vec<AnalystEstimateRow>, DataError> {
        if self.is_mock_mode() {
            return self.mock.analyst_estimates(symbol, limit, cancel).await;
        }
        let provider = self.current();
        self.cache
            .analyst_estimates(provider.as_ref(), symbol, limit, cancel)
            .await
    }

    async fn stock_news(
        &self,
        symbol: &Symbol,
        limit: usize,
        cancel: CancellationToken,
    ) -> Result<Vec<StockNewsItem>, DataError> {
        if self.is_mock_mode() {
            return self.mock.stock_news(symbol, limit, cancel).await;
        }
        let provider = self.current();
        self.cache
            .stock_news(provider.as_ref(), symbol, limit, cancel)
            .await
    }

    async fn revenue_segmentation(
        &self,
        symbol: &Symbol,
        cancel: CancellationToken,
    ) -> Result<Vec<RevenueSegmentItem>, DataError> {
        if self.is_mock_mode() {
            return self.mock.revenue_segmentation(symbol, cancel).await;
        }
        let provider = self.current();
        self.cache
            .revenue_segmentation(provider.as_ref(), symbol, cancel)
            .await
    }

    async fn earning_call_transcript(
        &self,
        symbol: &Symbol,
        year: i32,
        quarter: i32,
        cancel: CancellationToken,
    ) -> Result<Option<EarningsTranscript>, DataError> {
        if self.is_mock_mode() {
            return self
                .mock
                .earning_call_transcript(symbol, year, quarter, cancel)
                .await;
        }
        let provider = self.current();
        self.cache
            .earning_call_transcript(provider.as_ref(), symbol, year, quarter, cancel)
            .await
    }
}

#[derive(Debug, Clone)]
pub struct UpsertLlmProfileInput {
    pub id: Option<String>,
    pub kind: LlmProviderKind,
    pub display_name: String,
    pub base_url: Option<String>,
    pub default_model: String,
    pub models: Vec<String>,
    pub api_key: Option<String>,
    pub set_as_primary: bool,
    pub set_as_fast: bool,
    pub fast_model: Option<String>,
}

#[derive(Debug, Clone)]
pub struct WatchlistFastNote {
    pub symbol: String,
    pub summary_text: String,
    pub sentiment: String,
    pub model_id: String,
    pub created_at: String,
}

/// 进程级唯一后台服务容器：
/// - 独占单个全局 Tokio Runtime（禁止在 GPUI UI 主线程调用 `block_on()`）；
/// - 管理 SQLite、Keyring/Secrecy 凭据、FMP/Mock 金融数据服务与 Agent 运行时。
pub struct AppServices {
    pub runtime: Arc<Runtime>,
    pub storage: StoragePool,
    pub credentials: Arc<CredentialManager>,
    pub finance: Arc<DynamicFinanceProvider>,
    pub sandbox: Arc<PythonSandbox>,
    pub output_store: Arc<ToolOutputStore>,
    pub agent_runtime: Arc<AgentRuntime>,
    pub workspace_tx: mpsc::UnboundedSender<WorkspaceCommand>,
    pub workspace_rx: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<WorkspaceCommand>>>,
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    sandbox_config_path: PathBuf,
    budget_config_path: PathBuf,
    model_tasks_config_path: PathBuf,
    agent_budget: Mutex<BudgetPolicy>,
    model_task_assignments: Mutex<ModelTaskAssignments>,
    pending_approvals: Arc<Mutex<HashMap<String, oneshot::Sender<ApprovalDecision>>>>,
    shutdown_cancel: CancellationToken,
}

impl Drop for AppServices {
    fn drop(&mut self) {
        self.shutdown_cancel.cancel();
    }
}

struct FastRoleRunResult<T> {
    value: T,
    used_cfg: LlmProviderConfig,
    fell_back_from: Option<(String, String)>,
}

fn format_agent_error_zh(err: &AgentError) -> String {
    if matches!(err, AgentError::Cancelled) {
        return "任务已取消".to_string();
    }
    format!(
        "[{}] {}。建议：{}",
        err.error_code(),
        err,
        err.suggested_action_zh()
    )
}

struct ChannelApprovalGate {
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<ApprovalDecision>>>>,
    cancel: CancellationToken,
    timeout: Duration,
}

#[async_trait]
impl ApprovalGate for ChannelApprovalGate {
    async fn request_approval(&self, req: ApprovalRequest) -> ApprovalDecision {
        let (tx, rx) = oneshot::channel();
        if let Ok(mut guard) = self.pending.lock() {
            guard.insert(req.approval_id.clone(), tx);
        }
        tokio::select! {
            res = rx => res.unwrap_or(ApprovalDecision::Deny),
            _ = tokio::time::sleep(self.timeout) => {
                if let Ok(mut guard) = self.pending.lock() {
                    guard.remove(&req.approval_id);
                }
                tracing::warn!(
                    approval_id = %req.approval_id,
                    tool = %req.tool_name,
                    timeout_secs = self.timeout.as_secs(),
                    "Approval request timed out; denying"
                );
                ApprovalDecision::Deny
            }
            _ = self.cancel.cancelled() => {
                if let Ok(mut guard) = self.pending.lock() {
                    guard.remove(&req.approval_id);
                }
                ApprovalDecision::Deny
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ReportBundleSummary {
    pub primary: ArtifactRecord,
    pub supporting: Vec<ArtifactRecord>,
    pub evidence_count: usize,
}

#[derive(Debug, Clone)]
pub struct LoadedArtifactBundle {
    pub artifact: ArtifactRecord,
    pub supporting_artifacts: Vec<ArtifactRecord>,
    pub evidences: Vec<EvidenceRefRecord>,
    pub explanations: HashMap<String, EvidenceExplanationRecord>,
}

fn artifact_bundle_priority(kind: &str) -> u8 {
    match kind {
        "research_report" => 4,
        "quant_analysis" => 3,
        "valuation_model" => 2,
        "comparison_table" => 1,
        _ => 0,
    }
}

fn evidence_merge_dedup_key(ev: &EvidenceRefRecord) -> String {
    format!(
        "{}|{}|{}|{}",
        ev.symbol.trim().to_ascii_uppercase(),
        ev.metric.trim().to_ascii_lowercase(),
        ev.period
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase(),
        ev.value_text.trim().to_ascii_lowercase()
    )
}

/// 将扁平的研究产物列表聚合为「报告包（1 份报告 = 1 条完整证据链）」与「未归档原始过程数据」。
pub fn group_artifacts_into_reports(
    artifacts: Vec<ArtifactRecord>,
    ev_counts: &HashMap<String, usize>,
) -> (Vec<ReportBundleSummary>, Vec<ArtifactRecord>) {
    let mut reports: Vec<ArtifactRecord> = Vec::new();
    let mut others: Vec<ArtifactRecord> = Vec::new();

    for art in artifacts {
        if art.kind == "research_report" {
            reports.push(art);
        } else {
            others.push(art);
        }
    }

    // 保证最新报告排在前面，便于同 session / thread 匹配时优先归入最近报告
    reports.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| b.id.cmp(&a.id)));

    let report_id_to_idx: HashMap<String, usize> = reports
        .iter()
        .enumerate()
        .map(|(idx, r)| (r.id.clone(), idx))
        .collect();
    let mut report_supporting: Vec<Vec<ArtifactRecord>> = vec![Vec::new(); reports.len()];
    let mut leftover: Vec<ArtifactRecord> = Vec::new();

    for item in others {
        let matched_idx = item
            .report_id
            .as_deref()
            .and_then(|rid| report_id_to_idx.get(rid).copied())
            .or_else(|| {
                let sid = item.session_id.as_deref().filter(|s| !s.is_empty())?;
                reports
                    .iter()
                    .position(|r| r.session_id.as_deref() == Some(sid))
            })
            .or_else(|| {
                let tid = item.thread_id.as_deref().filter(|s| !s.is_empty())?;
                let item_sym = item.symbol.as_deref().map(str::to_ascii_uppercase);
                reports.iter().position(|r| {
                    if r.thread_id.as_deref() != Some(tid) {
                        return false;
                    }
                    match (
                        item_sym.as_deref(),
                        r.symbol.as_deref().map(str::to_ascii_uppercase),
                    ) {
                        (None, _) | (_, None) => true,
                        (Some(a), Some(b)) => a == b,
                    }
                })
            });

        if let Some(idx) = matched_idx {
            report_supporting[idx].push(item);
        } else {
            leftover.push(item);
        }
    }

    let mut bundles: Vec<ReportBundleSummary> = reports
        .into_iter()
        .zip(report_supporting)
        .map(|(primary, mut supporting)| {
            supporting.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
            let evidence_count = ev_counts.get(&primary.id).copied().unwrap_or(0)
                + supporting
                    .iter()
                    .map(|s| ev_counts.get(&s.id).copied().unwrap_or(0))
                    .sum::<usize>();
            ReportBundleSummary {
                primary,
                supporting,
                evidence_count,
            }
        })
        .collect();

    // 未归属任何研报的产物按 session_id（无则按自身 id）分组：
    // 含分析级产物（quant_analysis / valuation_model / comparison_table）时提升为独立报告包；
    // 纯底层过程产物（dataset_ref / chart_spec）收纳进 ungrouped。
    let mut group_order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<ArtifactRecord>> = HashMap::new();
    for item in leftover {
        let key = item
            .session_id
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("solo:{}", item.id));
        if !groups.contains_key(&key) {
            group_order.push(key.clone());
        }
        groups.entry(key).or_default().push(item);
    }

    let mut ungrouped: Vec<ArtifactRecord> = Vec::new();
    for key in group_order {
        let Some(mut items) = groups.remove(&key) else {
            continue;
        };
        let best_idx = items
            .iter()
            .enumerate()
            .filter(|(_, a)| artifact_bundle_priority(&a.kind) > 0)
            .max_by(|(_, a), (_, b)| {
                artifact_bundle_priority(&a.kind)
                    .cmp(&artifact_bundle_priority(&b.kind))
                    .then_with(|| a.updated_at.cmp(&b.updated_at))
                    .then_with(|| a.id.cmp(&b.id))
            })
            .map(|(idx, _)| idx);

        if let Some(primary_idx) = best_idx {
            let primary = items.remove(primary_idx);
            items.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
            let evidence_count = ev_counts.get(&primary.id).copied().unwrap_or(0)
                + items
                    .iter()
                    .map(|s| ev_counts.get(&s.id).copied().unwrap_or(0))
                    .sum::<usize>();
            bundles.push(ReportBundleSummary {
                primary,
                supporting: items,
                evidence_count,
            });
        } else {
            ungrouped.extend(items);
        }
    }

    // 顶层报告包按组内最新更新时间倒序排列
    let bundle_latest = |b: &ReportBundleSummary| -> String {
        b.supporting
            .iter()
            .map(|s| s.updated_at.as_str())
            .fold(b.primary.updated_at.as_str(), |acc, cur| {
                if cur > acc { cur } else { acc }
            })
            .to_string()
    };
    bundles.sort_by(|a, b| {
        bundle_latest(b)
            .cmp(&bundle_latest(a))
            .then_with(|| b.primary.id.cmp(&a.primary.id))
    });
    ungrouped.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| b.id.cmp(&a.id)));

    (bundles, ungrouped)
}

impl AppServices {
    /// 进程启动时初始化单 Tokio Runtime、SQLite WAL 数据库、默认自选股及凭据管理器。
    /// 此函数仅在进入 GPUI 事件循环之前调用一次。
    pub fn bootstrap() -> anyhow::Result<Arc<Self>> {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .thread_name("folio-tokio")
                .enable_all()
                .build()?,
        );

        let data_dir = resolve_data_dir();
        let db_path = data_dir.join("folio.db");
        let storage = runtime.block_on(StoragePool::connect(&db_path))?;

        let recovered = runtime
            .block_on(storage.recover_interrupted_sessions())
            .unwrap_or(0);
        if recovered > 0 {
            tracing::warn!(
                recovered,
                "Recovered interrupted agent sessions from prior exit"
            );
        }

        // 清理已过期行情缓存与高速洞察缓存，并确保默认自选股与演示标的存在
        let _ = runtime.block_on(CacheDao::new(&storage).purge_expired());
        let _ = runtime.block_on(FastInsightDao::new(&storage).purge_expired());
        runtime.block_on(seed_default_watchlist(&storage))?;

        let credentials = Arc::new(CredentialManager::initialize());
        let finance = Arc::new(DynamicFinanceProvider::new_mock(storage.clone()));

        // 若系统凭据库已有保存的 FMP Key，则自动切换到真实 FMP Provider 并恢复已知订阅档位
        if let Ok(Some(fmp_secret)) = credentials.get_secret(&CredentialRef::fmp_default()) {
            let saved_caps: Option<ProviderCapabilities> = runtime.block_on(async {
                ProviderDao::new(&storage)
                    .get("fmp-default")
                    .await
                    .ok()
                    .flatten()
                    .and_then(|rec| rec.capabilities_json)
                    .and_then(|raw| serde_json::from_str::<ProviderCapabilities>(&raw).ok())
            });
            if let Some(ref caps) = saved_caps {
                runtime.block_on(
                    finance
                        .scheduler()
                        .set_max_per_minute(caps.tier.max_requests_per_minute()),
                );
            }
            if let Err(err) = finance.switch_to_fmp_with_caps(fmp_secret, saved_caps) {
                tracing::warn!(error = %err, "Failed to initialize saved FMP provider; falling back to Mock mode");
            } else {
                tracing::info!("Loaded saved FMP credential from OS store; live FMP mode active");
            }
        }

        let sandbox_config_path = data_dir.join("sandbox_config.json");
        let sandbox_cfg = std::fs::read_to_string(&sandbox_config_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<SandboxConfig>(&raw).ok())
            .unwrap_or_default();
        let budget_config_path = data_dir.join("agent_budget.json");
        let agent_budget = std::fs::read_to_string(&budget_config_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<BudgetPolicy>(&raw).ok())
            .unwrap_or_default();
        let model_tasks_config_path = data_dir.join("model_task_assignments.json");
        let model_task_assignments = std::fs::read_to_string(&model_tasks_config_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<ModelTaskAssignments>(&raw).ok())
            .unwrap_or_default();
        let sandbox = Arc::new(PythonSandbox::from_data_dir(&data_dir, sandbox_cfg)?);
        let output_store = Arc::new(ToolOutputStore::new(data_dir.join("tool_outputs")));

        let skills = SkillsRegistry::load_default(None);
        let agent_runtime = Arc::new(AgentRuntime::new(storage.clone(), skills));
        let (workspace_tx, workspace_rx) = mpsc::unbounded_channel();

        Ok(Arc::new(Self {
            runtime,
            storage,
            credentials,
            finance,
            sandbox,
            output_store,
            agent_runtime,
            workspace_tx,
            workspace_rx: Arc::new(tokio::sync::Mutex::new(workspace_rx)),
            data_dir,
            db_path,
            sandbox_config_path,
            budget_config_path,
            model_tasks_config_path,
            agent_budget: Mutex::new(agent_budget),
            model_task_assignments: Mutex::new(model_task_assignments),
            pending_approvals: Arc::new(Mutex::new(HashMap::new())),
            shutdown_cancel: CancellationToken::new(),
        }))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn cancel_background_tasks(&self) {
        self.shutdown_cancel.cancel();
    }

    pub fn resolve_approval(&self, approval_id: &str, decision: ApprovalDecision) {
        if let Ok(mut guard) = self.pending_approvals.lock()
            && let Some(tx) = guard.remove(approval_id)
        {
            let _ = tx.send(decision);
        }
    }

    pub fn sandbox_status(&self) -> RuntimeStatus {
        self.sandbox.runtime_status()
    }

    pub fn sandbox_config(&self) -> SandboxConfig {
        self.sandbox.config()
    }

    pub fn update_sandbox_config(&self, cfg: SandboxConfig) -> Result<SandboxConfig, String> {
        let clamped = cfg.clamped();
        self.sandbox.update_config(clamped.clone());
        let json = serde_json::to_string_pretty(&clamped).map_err(|e| e.to_string())?;
        if let Some(parent) = self.sandbox_config_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&self.sandbox_config_path, json).map_err(|e| e.to_string())?;
        Ok(clamped)
    }

    pub async fn install_sandbox_runtime(&self) -> Result<RuntimeStatus, String> {
        self.sandbox
            .install_runtime()
            .await
            .map_err(|e| e.to_string())
    }

    pub fn verify_sandbox_runtime(&self) -> Result<(), String> {
        self.sandbox.verify_runtime().map_err(|e| e.to_string())
    }

    pub fn clear_sandbox_cwasm_cache(&self) -> Result<bool, String> {
        self.sandbox.clear_cwasm_cache().map_err(|e| e.to_string())
    }

    pub fn kernel_snapshot(&self, conversation_id: &str) -> KernelStateSnapshot {
        self.sandbox.kernel_snapshot(conversation_id)
    }

    pub fn release_session_kernel(
        &self,
        conversation_id: &str,
        detail: &str,
    ) -> Option<KernelReleaseNotice> {
        self.sandbox.release_session_kernel(
            conversation_id,
            KernelReleaseReason::ManualUserRelease,
            detail,
        )
    }

    pub fn clear_conversation_outputs(&self, conversation_id: &str) {
        self.output_store.clear_session(conversation_id);
    }

    pub async fn clear_market_cache(&self) -> Result<u64, String> {
        self.finance.clear_market_cache().await
    }

    pub async fn market_cache_stats(&self) -> MarketCacheStats {
        self.finance.market_cache_stats().await
    }

    pub fn credential_status(&self) -> CredentialStatus {
        self.credentials.status()
    }

    pub fn enable_memory_credentials(&self) -> Result<(), String> {
        self.credentials
            .enable_memory_session_mode()
            .map_err(|e| e.to_string())
    }

    pub async fn load_watchlist(&self) -> Vec<WatchlistItemRecord> {
        WatchlistDao::new(&self.storage)
            .list_items(DEFAULT_WATCHLIST_ID)
            .await
            .unwrap_or_default()
    }

    pub async fn add_to_watchlist(&self, symbol: &str) -> Result<(), String> {
        self.add_to_watchlist_with_cancel(symbol, self.shutdown_cancel.child_token())
            .await
    }

    pub async fn add_to_watchlist_with_cancel(
        &self,
        symbol: &str,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        if cancel.is_cancelled() {
            return Err("任务已取消".to_string());
        }
        let sym = Symbol::new(symbol);
        let prof = self.finance.company_profile(&sym, cancel).await.ok();
        let display_name = folio_finance::localized_display_name(sym.as_str())
            .or_else(|| prof.as_ref().map(|p| p.company_name.as_str()));
        WatchlistDao::new(&self.storage)
            .add_symbol(
                DEFAULT_WATCHLIST_ID,
                sym.as_str(),
                display_name,
                prof.as_ref().and_then(|p| p.exchange.as_deref()),
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn remove_from_watchlist(&self, symbol: &str) -> Result<(), String> {
        WatchlistDao::new(&self.storage)
            .remove_symbol(DEFAULT_WATCHLIST_ID, symbol)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub async fn load_report_bundles(
        &self,
    ) -> (
        Vec<ReportBundleSummary>,
        Vec<ArtifactRecord>,
        Vec<ArtifactRecord>,
    ) {
        let dao = ArtifactDao::new(&self.storage);
        let raw = dao.list_recent(120).await.unwrap_or_default();
        let ev_counts = dao.count_evidence_by_artifact().await.unwrap_or_default();
        let (bundles, ungrouped) = group_artifacts_into_reports(raw.clone(), &ev_counts);
        (bundles, ungrouped, raw)
    }

    pub async fn load_artifact_bundle(&self, artifact_id: &str) -> Option<LoadedArtifactBundle> {
        let dao = ArtifactDao::new(&self.storage);
        let art = dao.get(artifact_id).await.ok().flatten()?;
        let supporting_artifacts = dao.list_supporting(&art).await.unwrap_or_default();

        let mut all_ids = Vec::with_capacity(1 + supporting_artifacts.len());
        all_ids.push(art.id.clone());
        for sup in &supporting_artifacts {
            all_ids.push(sup.id.clone());
        }

        let primary_evs = dao.list_evidence(&art.id).await.unwrap_or_default();
        let sup_ids: Vec<String> = supporting_artifacts.iter().map(|s| s.id.clone()).collect();
        let sup_evs = dao
            .list_evidence_for_artifacts(&sup_ids)
            .await
            .unwrap_or_default();

        let mut seen = std::collections::HashSet::new();
        let mut evidences = Vec::with_capacity(primary_evs.len() + sup_evs.len());
        for ev in primary_evs.into_iter().chain(sup_evs) {
            if seen.insert(evidence_merge_dedup_key(&ev)) {
                evidences.push(ev);
            }
        }

        let explanations = dao
            .list_evidence_explanations_for_artifacts(&all_ids)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|e| (e.evidence_id.clone(), e))
            .collect();

        Some(LoadedArtifactBundle {
            artifact: art,
            supporting_artifacts,
            evidences,
            explanations,
        })
    }

    pub async fn load_artifact_detail_with_explanations(
        &self,
        artifact_id: &str,
    ) -> Option<(
        ArtifactRecord,
        Vec<EvidenceRefRecord>,
        HashMap<String, EvidenceExplanationRecord>,
    )> {
        let dao = ArtifactDao::new(&self.storage);
        let art = dao.get(artifact_id).await.ok().flatten()?;
        let evs = dao.list_evidence(artifact_id).await.unwrap_or_default();
        let exps = dao
            .list_evidence_explanations(artifact_id)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|e| (e.evidence_id.clone(), e))
            .collect();
        Some((art, evs, exps))
    }

    fn resolve_secret_for_config(&self, cfg: &LlmProviderConfig) -> Option<SecretString> {
        self.credentials
            .get_secret(&cfg.credential_ref)
            .ok()
            .flatten()
    }

    fn parse_profile_record(&self, rec: ProviderConfigRecord) -> LlmProviderProfile {
        let kind = LlmProviderKind::parse(&rec.provider_kind);
        let meta: LlmProviderProfileMeta = rec
            .capabilities_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<LlmProviderProfileMeta>(raw).ok())
            .unwrap_or_default();
        let default_model = rec
            .default_model
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| kind.default_model().to_string());
        let mut models = meta.models;
        if !models.iter().any(|m| m == &default_model) {
            models.insert(0, default_model.clone());
        }
        if let Some(ref fm) = meta.fast_model
            && !fm.trim().is_empty()
            && !models.iter().any(|m| m == fm)
        {
            models.push(fm.clone());
        }
        let cred_ref = CredentialRef::parse(&rec.credential_ref)
            .unwrap_or_else(|_| CredentialRef::llm_provider("default").unwrap());
        let masked_key_preview = self.credentials.masked_preview(&cred_ref).ok().flatten();

        LlmProviderProfile {
            id: rec.id,
            kind,
            display_name: rec.display_name,
            base_url: rec.base_url,
            default_model,
            models,
            credential_ref: cred_ref,
            masked_key_preview,
            is_primary: rec.is_default != 0,
            is_fast: meta.is_fast_default,
            fast_model: meta.fast_model,
            anthropic_version: meta.anthropic_version,
            model_capabilities: meta.model_capabilities,
        }
    }

    pub async fn list_llm_profiles(&self) -> Vec<LlmProviderProfile> {
        let rows = ProviderDao::new(&self.storage)
            .list_by_category(ProviderCategory::Llm)
            .await
            .unwrap_or_default();
        let mut out: Vec<LlmProviderProfile> = rows
            .into_iter()
            .map(|r| self.parse_profile_record(r))
            .collect();
        if !out.iter().any(|p| p.kind == LlmProviderKind::MockDemo) {
            let has_primary = out.iter().any(|p| p.is_primary);
            let mut mock_caps = std::collections::BTreeMap::new();
            mock_caps.insert(
                "folio-mock-analyst-v1".to_string(),
                ModelCapabilityConfig {
                    text_generation: true,
                    streaming: true,
                    tool_calling: true,
                    fast_tasks: false,
                    note: "离线演示主力".to_string(),
                },
            );
            mock_caps.insert(
                "folio-mock-fast-v1".to_string(),
                ModelCapabilityConfig {
                    text_generation: true,
                    streaming: true,
                    tool_calling: true,
                    fast_tasks: true,
                    note: "离线演示轻量".to_string(),
                },
            );
            out.push(LlmProviderProfile {
                id: "mock-demo".to_string(),
                kind: LlmProviderKind::MockDemo,
                display_name: LlmProviderKind::MockDemo.display_name().to_string(),
                base_url: None,
                default_model: LlmProviderKind::MockDemo.default_model().to_string(),
                models: vec![
                    "folio-mock-analyst-v1".to_string(),
                    "folio-mock-fast-v1".to_string(),
                ],
                credential_ref: CredentialRef::llm_provider("mock-demo").unwrap(),
                masked_key_preview: None,
                is_primary: !has_primary,
                is_fast: !has_primary && !out.iter().any(|p| p.is_fast),
                fast_model: Some("folio-mock-fast-v1".to_string()),
                anthropic_version: None,
                model_capabilities: mock_caps,
            });
        }
        out
    }

    pub fn model_task_assignments(&self) -> ModelTaskAssignments {
        self.model_task_assignments
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    fn persist_model_task_assignments(
        &self,
        assignments: &ModelTaskAssignments,
    ) -> Result<(), String> {
        if let Some(parent) = self.model_tasks_config_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let body = serde_json::to_string_pretty(assignments).map_err(|e| e.to_string())?;
        std::fs::write(&self.model_tasks_config_path, body).map_err(|e| e.to_string())
    }

    pub async fn load_llm_config_for_task(&self, task: ModelTaskKind) -> LlmProviderConfig {
        let binding = self.model_task_assignments().bindings.get(&task).cloned();
        if let Some(binding) = binding {
            let profiles = self.list_llm_profiles().await;
            if let Some(prof) = profiles.iter().find(|p| p.id == binding.profile_id) {
                return prof.to_config(Some(&binding.model));
            }
        }
        self.load_llm_config_for_role(task.default_role()).await
    }

    pub async fn assign_task_model(
        &self,
        task: ModelTaskKind,
        profile_id: &str,
        model: &str,
    ) -> Result<ModelTaskAssignments, String> {
        let model = model.trim();
        if model.is_empty() {
            return Err("模型 ID 不能为空".to_string());
        }
        let profiles = self.list_llm_profiles().await;
        if !profiles.iter().any(|p| p.id == profile_id) {
            return Err(format!("未找到供应方配置 `{profile_id}`"));
        }
        if task == ModelTaskKind::ResearchChat {
            self.set_primary_llm_model(profile_id, model).await?;
        }
        let updated = {
            let mut guard = self
                .model_task_assignments
                .lock()
                .map_err(|_| "model_task_assignments lock poisoned".to_string())?;
            guard.bindings.insert(
                task,
                ModelTaskBinding {
                    profile_id: profile_id.to_string(),
                    model: model.to_string(),
                },
            );
            guard.clone()
        };
        self.persist_model_task_assignments(&updated)?;
        Ok(updated)
    }

    pub async fn clear_task_model(
        &self,
        task: ModelTaskKind,
    ) -> Result<ModelTaskAssignments, String> {
        let updated = {
            let mut guard = self
                .model_task_assignments
                .lock()
                .map_err(|_| "model_task_assignments lock poisoned".to_string())?;
            guard.bindings.remove(&task);
            guard.clone()
        };
        self.persist_model_task_assignments(&updated)?;
        Ok(updated)
    }

    pub async fn apply_model_to_all_lightweight_tasks(
        &self,
        profile_id: &str,
        model: &str,
    ) -> Result<ModelTaskAssignments, String> {
        let model = model.trim();
        if model.is_empty() {
            return Err("模型 ID 不能为空".to_string());
        }
        self.set_fast_llm_model(profile_id, model).await?;
        let updated = {
            let mut guard = self
                .model_task_assignments
                .lock()
                .map_err(|_| "model_task_assignments lock poisoned".to_string())?;
            for task in ModelTaskKind::ALL {
                if task.is_lightweight() {
                    guard.bindings.insert(
                        task,
                        ModelTaskBinding {
                            profile_id: profile_id.to_string(),
                            model: model.to_string(),
                        },
                    );
                }
            }
            guard.clone()
        };
        self.persist_model_task_assignments(&updated)?;
        Ok(updated)
    }

    pub async fn update_model_capabilities(
        &self,
        profile_id: &str,
        model: &str,
        caps: ModelCapabilityConfig,
    ) -> Result<LlmProviderProfile, String> {
        let model = model.trim();
        if model.is_empty() {
            return Err("模型 ID 不能为空".to_string());
        }
        if profile_id == "mock-demo" {
            return Err("内置离线演示模型能力为固定配置".to_string());
        }
        let dao = ProviderDao::new(&self.storage);
        let rec = dao
            .get(profile_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("未找到配置 `{profile_id}`"))?;
        let mut prof = self.parse_profile_record(rec);
        if !prof.models.iter().any(|m| m == model) {
            prof.models.push(model.to_string());
        }
        prof.model_capabilities.insert(model.to_string(), caps);
        let meta = LlmProviderProfileMeta {
            models: prof.models,
            is_fast_default: prof.is_fast,
            fast_model: prof.fast_model,
            anthropic_version: prof.anthropic_version,
            model_capabilities: prof.model_capabilities,
        };
        let json_str = serde_json::to_string(&meta).map_err(|e| e.to_string())?;
        dao.update_capabilities(profile_id, &json_str)
            .await
            .map_err(|e| e.to_string())?;
        let updated_rec = dao
            .get(profile_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("未找到配置 `{profile_id}`"))?;
        Ok(self.parse_profile_record(updated_rec))
    }

    pub async fn load_llm_config_for_role(&self, role: ModelRole) -> LlmProviderConfig {
        let profiles = self.list_llm_profiles().await;
        match role {
            ModelRole::Primary => profiles
                .iter()
                .find(|p| p.is_primary)
                .or_else(|| profiles.first())
                .map(|p| p.to_config(None))
                .unwrap_or_else(mock_demo_llm_config),
            ModelRole::Fast => {
                if let Some(fast_prof) = profiles.iter().find(|p| p.is_fast) {
                    return fast_prof.to_config(fast_prof.fast_model.as_deref());
                }
                profiles
                    .iter()
                    .find(|p| p.is_primary)
                    .or_else(|| profiles.first())
                    .map(|p| p.to_config(None))
                    .unwrap_or_else(mock_demo_llm_config)
            }
        }
    }

    pub async fn load_active_llm_config(&self) -> LlmProviderConfig {
        self.load_llm_config_for_role(ModelRole::Primary).await
    }

    pub async fn load_fast_llm_config(&self) -> LlmProviderConfig {
        self.load_llm_config_for_role(ModelRole::Fast).await
    }

    pub async fn upsert_llm_profile(
        &self,
        input: UpsertLlmProfileInput,
    ) -> Result<LlmProviderProfile, String> {
        let dao = ProviderDao::new(&self.storage);
        let id = input
            .id
            .as_deref()
            .map(sanitize_profile_id)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let suffix = &uuid::Uuid::new_v4().simple().to_string()[..6];
                format!("llm-{}-{suffix}", input.kind.as_str())
            });

        let cred_ref = CredentialRef::llm_provider(&id).map_err(|e| e.to_string())?;
        if let Some(raw_key) = input
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let secret = SecretString::new(raw_key.to_owned().into_boxed_str());
            self.credentials
                .set_secret(&cred_ref, &secret)
                .map_err(|e| e.to_string())?;
        }

        let existing = dao.get(&id).await.ok().flatten();
        let existing_meta: LlmProviderProfileMeta = existing
            .as_ref()
            .and_then(|r| r.capabilities_json.as_deref())
            .and_then(|raw| serde_json::from_str::<LlmProviderProfileMeta>(raw).ok())
            .unwrap_or_default();

        let clean_model = {
            let trimmed = input.default_model.trim();
            if trimmed.is_empty() {
                input.kind.default_model().to_string()
            } else {
                trimmed.to_string()
            }
        };

        let mut models = Vec::new();
        for m in input.models {
            let clean = m.trim().to_string();
            if !clean.is_empty() && !models.contains(&clean) {
                models.push(clean);
            }
        }
        if !models.contains(&clean_model) {
            models.insert(0, clean_model.clone());
        }

        let clean_fast_model = input
            .fast_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or(existing_meta.fast_model);
        if let Some(ref fm) = clean_fast_model
            && !models.contains(fm)
        {
            models.push(fm.clone());
        }

        // 若设为 Fast 默认，先清除其他配置的 is_fast_default 标记
        if input.set_as_fast {
            let all = dao
                .list_by_category(ProviderCategory::Llm)
                .await
                .unwrap_or_default();
            for row in all {
                if row.id != id
                    && let Some(raw) = row.capabilities_json.as_deref()
                    && let Ok(mut meta) = serde_json::from_str::<LlmProviderProfileMeta>(raw)
                    && meta.is_fast_default
                {
                    meta.is_fast_default = false;
                    if let Ok(json_str) = serde_json::to_string(&meta) {
                        let _ = dao.update_capabilities(&row.id, &json_str).await;
                    }
                }
            }
        }

        let meta = LlmProviderProfileMeta {
            models,
            is_fast_default: if input.set_as_fast {
                true
            } else {
                existing_meta.is_fast_default
            },
            fast_model: if input.set_as_fast {
                clean_fast_model.or_else(|| Some(clean_model.clone()))
            } else {
                clean_fast_model
            },
            anthropic_version: existing_meta.anthropic_version,
            model_capabilities: existing_meta.model_capabilities,
        };
        let meta_json = serde_json::to_string(&meta).map_err(|e| e.to_string())?;
        let now = now_iso8601();
        let clean_base = input
            .base_url
            .map(|b| b.trim().to_string())
            .filter(|b| !b.is_empty());
        let display_name = {
            let trimmed = input.display_name.trim();
            if trimmed.is_empty() {
                input.kind.display_name().to_string()
            } else {
                trimmed.to_string()
            }
        };

        let is_primary = if input.set_as_primary {
            1
        } else {
            existing.as_ref().map(|r| r.is_default).unwrap_or(0)
        };

        let record = ProviderConfigRecord {
            id: id.clone(),
            category: ProviderCategory::Llm.as_str().to_string(),
            provider_kind: input.kind.as_str().to_string(),
            display_name,
            base_url: clean_base,
            default_model: Some(clean_model),
            credential_ref: cred_ref.as_str().to_string(),
            capabilities_json: Some(meta_json),
            is_enabled: 1,
            is_default: is_primary,
            created_at: existing
                .map(|r| r.created_at)
                .unwrap_or_else(|| now.clone()),
            updated_at: now,
        };
        dao.upsert(&record).await.map_err(|e| e.to_string())?;
        Ok(self.parse_profile_record(record))
    }

    pub async fn delete_llm_profile(&self, id: &str) -> Result<(), String> {
        if id == "mock-demo" {
            return Err("内置离线演示模式不可删除".to_string());
        }
        let dao = ProviderDao::new(&self.storage);
        if let Some(rec) = dao.get(id).await.map_err(|e| e.to_string())?
            && let Ok(cred) = CredentialRef::parse(&rec.credential_ref)
        {
            let _ = self.credentials.delete_secret(&cred);
        }
        dao.delete(id).await.map_err(|e| e.to_string())
    }

    pub async fn set_primary_llm_model(
        &self,
        profile_id: &str,
        model: &str,
    ) -> Result<LlmProviderConfig, String> {
        let model = model.trim();
        if model.is_empty() {
            return Err("模型 ID 不能为空".to_string());
        }
        if profile_id == "mock-demo" {
            return self
                .save_llm_provider(LlmProviderKind::MockDemo, model.to_string(), None, None)
                .await;
        }
        let dao = ProviderDao::new(&self.storage);
        let rec = dao
            .get(profile_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("未找到配置 `{profile_id}`"))?;
        let mut prof = self.parse_profile_record(rec);
        if !prof.models.iter().any(|m| m == model) {
            prof.models.push(model.to_string());
        }
        let meta = LlmProviderProfileMeta {
            models: prof.models,
            is_fast_default: prof.is_fast,
            fast_model: prof.fast_model,
            anthropic_version: prof.anthropic_version,
            model_capabilities: prof.model_capabilities,
        };
        if let Ok(json_str) = serde_json::to_string(&meta) {
            dao.update_capabilities(profile_id, &json_str)
                .await
                .map_err(|e| e.to_string())?;
        }
        dao.update_default_model(profile_id, model)
            .await
            .map_err(|e| e.to_string())?;
        dao.set_default(ProviderCategory::Llm, profile_id)
            .await
            .map_err(|e| e.to_string())?;
        // 若已为「主力投研对话」单独绑定模型，则同步更新，防止顶部快捷栏切换后被旧绑定覆盖。
        let synced = {
            let mut guard = self.model_task_assignments.lock().ok();
            if let Some(ref mut assignments) = guard
                && assignments
                    .bindings
                    .contains_key(&ModelTaskKind::ResearchChat)
            {
                assignments.bindings.insert(
                    ModelTaskKind::ResearchChat,
                    ModelTaskBinding {
                        profile_id: profile_id.to_string(),
                        model: model.to_string(),
                    },
                );
                Some(assignments.clone())
            } else {
                None
            }
        };
        if let Some(updated) = synced {
            let _ = self.persist_model_task_assignments(&updated);
        }
        Ok(self.load_llm_config_for_role(ModelRole::Primary).await)
    }

    pub async fn set_fast_llm_model(
        &self,
        profile_id: &str,
        model: &str,
    ) -> Result<LlmProviderConfig, String> {
        let model = model.trim();
        if model.is_empty() {
            return Err("Fast 模型 ID 不能为空".to_string());
        }
        let dao = ProviderDao::new(&self.storage);
        let all = dao
            .list_by_category(ProviderCategory::Llm)
            .await
            .map_err(|e| e.to_string())?;

        if profile_id == "mock-demo" {
            for row in all {
                if let Some(raw) = row.capabilities_json.as_deref()
                    && let Ok(mut meta) = serde_json::from_str::<LlmProviderProfileMeta>(raw)
                    && meta.is_fast_default
                {
                    meta.is_fast_default = false;
                    if let Ok(json_str) = serde_json::to_string(&meta) {
                        let _ = dao.update_capabilities(&row.id, &json_str).await;
                    }
                }
            }
            let saved = self
                .upsert_llm_profile(UpsertLlmProfileInput {
                    id: Some("mock-demo".to_string()),
                    kind: LlmProviderKind::MockDemo,
                    display_name: LlmProviderKind::MockDemo.display_name().to_string(),
                    base_url: None,
                    default_model: LlmProviderKind::MockDemo.default_model().to_string(),
                    models: vec![
                        "folio-mock-analyst-v1".to_string(),
                        "folio-mock-fast-v1".to_string(),
                    ],
                    api_key: None,
                    set_as_primary: false,
                    set_as_fast: true,
                    fast_model: Some(model.to_string()),
                })
                .await?;
            return Ok(saved.to_config(Some(model)));
        }

        let rec = dao
            .get(profile_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("未找到配置 `{profile_id}`"))?;
        for row in all {
            if row.id != profile_id
                && let Some(raw) = row.capabilities_json.as_deref()
                && let Ok(mut meta) = serde_json::from_str::<LlmProviderProfileMeta>(raw)
                && meta.is_fast_default
            {
                meta.is_fast_default = false;
                if let Ok(json_str) = serde_json::to_string(&meta) {
                    let _ = dao.update_capabilities(&row.id, &json_str).await;
                }
            }
        }
        let mut prof = self.parse_profile_record(rec);
        if !prof.models.iter().any(|m| m == model) {
            prof.models.push(model.to_string());
        }
        let meta = LlmProviderProfileMeta {
            models: prof.models,
            is_fast_default: true,
            fast_model: Some(model.to_string()),
            anthropic_version: prof.anthropic_version,
            model_capabilities: prof.model_capabilities,
        };
        let json_str = serde_json::to_string(&meta).map_err(|e| e.to_string())?;
        dao.update_capabilities(profile_id, &json_str)
            .await
            .map_err(|e| e.to_string())?;
        Ok(self.load_llm_config_for_role(ModelRole::Fast).await)
    }

    pub async fn fetch_models_for_profile(
        &self,
        kind: LlmProviderKind,
        base_url: Option<String>,
        profile_id_opt: Option<String>,
        transient_key_opt: Option<String>,
    ) -> Result<Vec<String>, String> {
        let id = profile_id_opt
            .as_deref()
            .map(sanitize_profile_id)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("llm-{}", kind.as_str()));
        let cred_ref = CredentialRef::llm_provider(&id).map_err(|e| e.to_string())?;
        let secret = transient_key_opt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| SecretString::new(s.to_owned().into_boxed_str()))
            .or_else(|| self.credentials.get_secret(&cred_ref).ok().flatten());

        let cfg = LlmProviderConfig {
            id,
            kind,
            display_name: kind.display_name().to_string(),
            base_url: base_url.filter(|s| !s.trim().is_empty()),
            model: kind.default_model().to_string(),
            credential_ref: cred_ref,
            anthropic_version: None,
        };
        fetch_remote_models(&cfg, secret.as_ref())
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn save_llm_provider(
        &self,
        kind: LlmProviderKind,
        model: String,
        base_url: Option<String>,
        api_key_opt: Option<String>,
    ) -> Result<LlmProviderConfig, String> {
        let id = format!("llm-{}", kind.as_str());
        let saved = self
            .upsert_llm_profile(UpsertLlmProfileInput {
                id: Some(id),
                kind,
                display_name: kind.display_name().to_string(),
                base_url,
                default_model: model.clone(),
                models: vec![model],
                api_key: api_key_opt,
                set_as_primary: true,
                set_as_fast: false,
                fast_model: None,
            })
            .await?;
        Ok(saved.to_config(None))
    }

    pub async fn test_llm_connection(
        &self,
        kind: LlmProviderKind,
        model: String,
        base_url: Option<String>,
        transient_key: Option<String>,
    ) -> ConnectionTestReport {
        self.test_llm_profile_connection(None, kind, model, base_url, transient_key)
            .await
    }

    pub async fn test_llm_profile_connection(
        &self,
        profile_id_opt: Option<String>,
        kind: LlmProviderKind,
        model: String,
        base_url: Option<String>,
        transient_key: Option<String>,
    ) -> ConnectionTestReport {
        if kind == LlmProviderKind::MockDemo {
            return ConnectionTestReport {
                provider_kind: kind,
                model,
                text_generation_ok: true,
                text_detail: "Offline Mock Research Agent ready".to_string(),
                streaming_ok: true,
                streaming_detail: "Simulated streaming deltas active".to_string(),
                tool_calling_ok: true,
                tool_calling_detail: "All 24 typed tools verified offline".to_string(),
            };
        }

        let id = profile_id_opt
            .as_deref()
            .map(sanitize_profile_id)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("llm-{}", kind.as_str()));
        let cred_ref = CredentialRef::llm_provider(&id).unwrap();
        let secret = transient_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| SecretString::new(s.to_owned().into_boxed_str()))
            .or_else(|| self.credentials.get_secret(&cred_ref).ok().flatten());

        let cfg = LlmProviderConfig {
            id,
            kind,
            display_name: kind.display_name().to_string(),
            base_url: base_url.filter(|s| !s.trim().is_empty()),
            model,
            credential_ref: cred_ref,
            anthropic_version: None,
        };

        test_provider_connection(&cfg, secret.as_ref()).await
    }

    async fn run_task_with_fallback<T, F, Fut>(
        &self,
        task: ModelTaskKind,
        cancel: &CancellationToken,
        mut op: F,
    ) -> Result<FastRoleRunResult<T>, AgentError>
    where
        F: FnMut(LlmProviderConfig, Option<SecretString>, CancellationToken) -> Fut,
        Fut: Future<Output = Result<T, AgentError>>,
    {
        if cancel.is_cancelled() {
            return Err(AgentError::Cancelled);
        }
        let task_cfg = self.load_llm_config_for_task(task).await;
        let task_secret = self.resolve_secret_for_config(&task_cfg);
        match op(task_cfg.clone(), task_secret, cancel.clone()).await {
            Ok(value) => Ok(FastRoleRunResult {
                value,
                used_cfg: task_cfg,
                fell_back_from: None,
            }),
            Err(err) => {
                if !err.should_fallback_from_fast() || cancel.is_cancelled() {
                    return Err(err);
                }
                let primary_cfg = self
                    .load_llm_config_for_task(ModelTaskKind::ResearchChat)
                    .await;
                let same_target = primary_cfg.id == task_cfg.id
                    && primary_cfg.model == task_cfg.model
                    && primary_cfg.kind == task_cfg.kind;
                if same_target {
                    return Err(err);
                }
                tracing::warn!(
                    task = ?task,
                    task_model = %task_cfg.model,
                    primary_model = %primary_cfg.model,
                    error_code = err.error_code(),
                    error = %err,
                    "Assigned task model failed; falling back to Primary research model"
                );
                let primary_secret = self.resolve_secret_for_config(&primary_cfg);
                let value = op(primary_cfg.clone(), primary_secret, cancel.clone()).await?;
                Ok(FastRoleRunResult {
                    value,
                    used_cfg: primary_cfg,
                    fell_back_from: Some((task_cfg.model, err.error_code().to_string())),
                })
            }
        }
    }

    pub async fn explain_artifact_evidence(
        &self,
        artifact_id: &str,
        evidence_id: &str,
        force_refresh: bool,
    ) -> Result<EvidenceExplanationRecord, String> {
        self.explain_artifact_evidence_with_cancel(
            artifact_id,
            evidence_id,
            force_refresh,
            self.shutdown_cancel.child_token(),
        )
        .await
    }

    pub async fn explain_artifact_evidence_with_cancel(
        &self,
        artifact_id: &str,
        evidence_id: &str,
        force_refresh: bool,
        cancel: CancellationToken,
    ) -> Result<EvidenceExplanationRecord, String> {
        if cancel.is_cancelled() {
            return Err("任务已取消".to_string());
        }
        let dao = ArtifactDao::new(&self.storage);
        if !force_refresh
            && let Ok(Some(existing)) = dao.get_evidence_explanation(evidence_id).await
        {
            return Ok(existing);
        }
        let art = dao
            .get(artifact_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("未找到研究产物 `{artifact_id}`"))?;
        let evs = dao
            .list_evidence(artifact_id)
            .await
            .map_err(|e| e.to_string())?;
        let ev = evs
            .into_iter()
            .find(|e| e.id == evidence_id)
            .ok_or_else(|| format!("未找到证据记录 `{evidence_id}`"))?;

        let art_title = art.title.clone();
        let res = self
            .run_task_with_fallback(ModelTaskKind::EvidenceExplain, &cancel, |cfg, secret, c| {
                let ev_cloned = ev.clone();
                let title_cloned = art_title.clone();
                async move {
                    explain_evidence_item(&cfg, secret.as_ref(), &ev_cloned, &title_cloned, c).await
                }
            })
            .await
            .map_err(|e| format_agent_error_zh(&e))?;

        let mut explanation_markdown = res.value.explanation_markdown;
        if let Some((fast_m, err_code)) = res.fell_back_from {
            explanation_markdown = format!(
                "> 注: 轻量模型 `{fast_m}` 异常 ({err_code})，已自动降级至主力模型 `{}` 生成。\n\n{}",
                res.used_cfg.model, explanation_markdown
            );
        }

        let record = EvidenceExplanationRecord {
            evidence_id: res.value.evidence_id,
            artifact_id: artifact_id.to_string(),
            verification_status: res.value.verification_status.as_str().to_string(),
            verification_note: Some(res.value.verification_note),
            explanation_markdown,
            model_id: res.value.model_id,
            generated_at: now_iso8601(),
        };
        dao.upsert_evidence_explanation(&record)
            .await
            .map_err(|e| e.to_string())?;
        Ok(record)
    }

    pub async fn batch_explain_artifact_evidences(
        &self,
        artifact_id: &str,
    ) -> Result<Vec<EvidenceExplanationRecord>, String> {
        self.batch_explain_artifact_evidences_with_cancel(
            artifact_id,
            self.shutdown_cancel.child_token(),
        )
        .await
    }

    pub async fn batch_explain_artifact_evidences_with_cancel(
        &self,
        artifact_id: &str,
        cancel: CancellationToken,
    ) -> Result<Vec<EvidenceExplanationRecord>, String> {
        let (saved, failures) = self
            .batch_explain_artifact_evidences_report(artifact_id, cancel.clone())
            .await?;
        if failures.is_empty() {
            return Ok(saved);
        }
        if cancel.is_cancelled() {
            return Err(format!("批量解读已取消（已容错保存 {} 条）", saved.len()));
        }
        if saved.is_empty() {
            return Err(failures[0].clone());
        }
        Err(format!(
            "已容错保存 {} 条证据解读，另有 {} 条失败（首项: {}）",
            saved.len(),
            failures.len(),
            failures[0]
        ))
    }

    pub async fn batch_explain_artifact_evidences_report(
        &self,
        artifact_id: &str,
        cancel: CancellationToken,
    ) -> Result<(Vec<EvidenceExplanationRecord>, Vec<String>), String> {
        if cancel.is_cancelled() {
            return Err("任务已取消".to_string());
        }
        let dao = ArtifactDao::new(&self.storage);
        let art = dao
            .get(artifact_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("未找到研究产物 `{artifact_id}`"))?;
        let evs = dao
            .list_evidence(artifact_id)
            .await
            .map_err(|e| e.to_string())?;
        if evs.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }

        let fast_cfg = self
            .load_llm_config_for_task(ModelTaskKind::EvidenceAudit)
            .await;
        let fast_secret = self.resolve_secret_for_config(&fast_cfg);
        let drafts = audit_artifact_evidences_batch(
            &fast_cfg,
            fast_secret.as_ref(),
            &evs,
            &art.title,
            cancel.clone(),
        )
        .await;

        let mut saved = Vec::new();
        let mut failed_items: Vec<(EvidenceRefRecord, AgentError)> = Vec::new();
        for (ev, res) in evs.iter().zip(drafts) {
            match res {
                Ok(draft) => {
                    let rec = EvidenceExplanationRecord {
                        evidence_id: draft.evidence_id,
                        artifact_id: artifact_id.to_string(),
                        verification_status: draft.verification_status.as_str().to_string(),
                        verification_note: Some(draft.verification_note),
                        explanation_markdown: draft.explanation_markdown,
                        model_id: draft.model_id,
                        generated_at: now_iso8601(),
                    };
                    if let Err(err) = dao.upsert_evidence_explanation(&rec).await {
                        failed_items.push((ev.clone(), AgentError::Storage(err.to_string())));
                    } else {
                        saved.push(rec);
                    }
                }
                Err(err) => failed_items.push((ev.clone(), err)),
            }
        }

        let mut failure_msgs = Vec::new();
        if !failed_items.is_empty() {
            let primary_cfg = self
                .load_llm_config_for_task(ModelTaskKind::ResearchChat)
                .await;
            let can_fallback = !cancel.is_cancelled()
                && (primary_cfg.id != fast_cfg.id
                    || primary_cfg.model != fast_cfg.model
                    || primary_cfg.kind != fast_cfg.kind)
                && failed_items
                    .iter()
                    .any(|(_, err)| err.should_fallback_from_fast());

            if can_fallback {
                tracing::warn!(
                    fast_model = %fast_cfg.model,
                    primary_model = %primary_cfg.model,
                    failed_count = failed_items.len(),
                    "Batch evidence explanation had failures on Fast model; retrying failed items on Primary"
                );
                let retry_evs: Vec<EvidenceRefRecord> =
                    failed_items.iter().map(|(ev, _)| ev.clone()).collect();
                let primary_secret = self.resolve_secret_for_config(&primary_cfg);
                let retry_drafts = audit_artifact_evidences_batch(
                    &primary_cfg,
                    primary_secret.as_ref(),
                    &retry_evs,
                    &art.title,
                    cancel.clone(),
                )
                .await;

                for ((ev, orig_err), res) in failed_items.into_iter().zip(retry_drafts) {
                    match res {
                        Ok(draft) => {
                            let md = format!(
                                "> 注: 轻量模型 `{}` 异常 ({})，已自动降级至主力模型 `{}` 生成。\n\n{}",
                                fast_cfg.model,
                                orig_err.error_code(),
                                primary_cfg.model,
                                draft.explanation_markdown
                            );
                            let rec = EvidenceExplanationRecord {
                                evidence_id: draft.evidence_id,
                                artifact_id: artifact_id.to_string(),
                                verification_status: draft.verification_status.as_str().to_string(),
                                verification_note: Some(draft.verification_note),
                                explanation_markdown: md,
                                model_id: draft.model_id,
                                generated_at: now_iso8601(),
                            };
                            if let Err(err) = dao.upsert_evidence_explanation(&rec).await {
                                failure_msgs.push(format!("{}: 存储失败 ({err})", ev.metric));
                            } else {
                                saved.push(rec);
                            }
                        }
                        Err(err) => {
                            failure_msgs.push(format!(
                                "{}: {}",
                                ev.metric,
                                format_agent_error_zh(&err)
                            ));
                        }
                    }
                }
            } else {
                for (ev, err) in failed_items {
                    failure_msgs.push(format!("{}: {}", ev.metric, format_agent_error_zh(&err)));
                }
            }
        }

        Ok((saved, failure_msgs))
    }

    pub async fn quick_explain_financial_cell(
        &self,
        symbol: &str,
        metric: &str,
        period: &str,
        value: &str,
        history_summary: &str,
    ) -> Result<FastInsightRecord, String> {
        self.quick_explain_financial_cell_with_cancel(
            symbol,
            metric,
            period,
            value,
            history_summary,
            self.shutdown_cancel.child_token(),
        )
        .await
    }

    pub async fn quick_explain_financial_cell_with_cancel(
        &self,
        symbol: &str,
        metric: &str,
        period: &str,
        value: &str,
        history_summary: &str,
        cancel: CancellationToken,
    ) -> Result<FastInsightRecord, String> {
        if cancel.is_cancelled() {
            return Err("任务已取消".to_string());
        }
        let cache_key = format!(
            "cell:{}:{}:{}",
            symbol.trim().to_uppercase(),
            metric.trim().to_ascii_lowercase(),
            period.trim()
        );
        let insight_dao = FastInsightDao::new(&self.storage);
        if let Ok(Some(cached)) = insight_dao.get_fresh(&cache_key).await {
            return Ok(cached);
        }

        let sym_s = symbol.to_string();
        let metric_s = metric.to_string();
        let period_s = period.to_string();
        let value_s = value.to_string();
        let hist_s = history_summary.to_string();

        let res = self
            .run_task_with_fallback(
                ModelTaskKind::FinancialCellExplain,
                &cancel,
                |cfg, secret, c| {
                    let sym_c = sym_s.clone();
                    let metric_c = metric_s.clone();
                    let period_c = period_s.clone();
                    let value_c = value_s.clone();
                    let hist_c = hist_s.clone();
                    async move {
                        explain_financial_cell(
                            &cfg,
                            secret.as_ref(),
                            &sym_c,
                            &metric_c,
                            &period_c,
                            &value_c,
                            &hist_c,
                            c,
                        )
                        .await
                    }
                },
            )
            .await
            .map_err(|e| format_agent_error_zh(&e))?;

        let (mut summary, sentiment) = res.value;
        if let Some((fast_m, code)) = res.fell_back_from {
            summary = format!("[已由 {fast_m} ({code}) 降级至主力模型] {summary}");
        }

        insight_dao
            .upsert(NewFastInsight {
                cache_key: &cache_key,
                task_kind: "financial_cell",
                symbol: Some(symbol),
                summary_text: &summary,
                sentiment: sentiment.as_deref(),
                model_id: &res.used_cfg.model,
                ttl: chrono::Duration::hours(12),
            })
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn load_cached_watchlist_notes(&self) -> HashMap<String, WatchlistFastNote> {
        let rows = FastInsightDao::new(&self.storage)
            .list_fresh_by_kind("watchlist_scan")
            .await
            .unwrap_or_default();
        let mut out = HashMap::new();
        for rec in rows {
            if let Some(sym) = rec.symbol {
                out.entry(sym.clone()).or_insert(WatchlistFastNote {
                    symbol: sym,
                    summary_text: rec.summary_text,
                    sentiment: rec.sentiment.unwrap_or_else(|| "neutral".to_string()),
                    model_id: rec.model_id,
                    created_at: rec.created_at,
                });
            }
        }
        out
    }

    pub async fn run_watchlist_fast_scan(
        &self,
    ) -> Result<(Vec<WatchlistFastNote>, String), String> {
        self.run_watchlist_fast_scan_with_cancel(self.shutdown_cancel.child_token())
            .await
    }

    pub async fn run_watchlist_fast_scan_with_cancel(
        &self,
        cancel: CancellationToken,
    ) -> Result<(Vec<WatchlistFastNote>, String), String> {
        if cancel.is_cancelled() {
            return Err("任务已取消".to_string());
        }
        let items = self.load_watchlist().await;
        if items.is_empty() {
            return Err("自选股列表为空，请先添加标的".to_string());
        }

        let sem = Arc::new(tokio::sync::Semaphore::new(6));
        let mut join_set = tokio::task::JoinSet::new();
        for (idx, item) in items.into_iter().take(20).enumerate() {
            let finance = Arc::clone(&self.finance);
            let permit_sem = Arc::clone(&sem);
            let item_cancel = cancel.clone();
            join_set.spawn(async move {
                let _permit = permit_sem.acquire_owned().await.ok();
                if item_cancel.is_cancelled() {
                    return (
                        idx,
                        item.clone(),
                        Symbol::new(&item.symbol),
                        None,
                        Vec::new(),
                    );
                }
                let sym = Symbol::new(&item.symbol);
                let (quote_res, news_res) = tokio::join!(
                    finance.quote(&sym, item_cancel.clone()),
                    finance.stock_news(&sym, 3, item_cancel)
                );
                (idx, item, sym, quote_res.ok(), news_res.unwrap_or_default())
            });
        }

        let mut fetched = Vec::new();
        while let Some(res) = join_set.join_next().await {
            if cancel.is_cancelled() {
                join_set.abort_all();
                return Err("任务已取消".to_string());
            }
            if let Ok(row) = res {
                fetched.push(row);
            }
        }
        if cancel.is_cancelled() {
            return Err("任务已取消".to_string());
        }
        fetched.sort_by_key(|(idx, _, _, _, _)| *idx);

        let mut scan_inputs = Vec::new();
        let mut change_pct_map: HashMap<String, Option<f64>> = HashMap::new();
        let mut evidences = Vec::new();
        for (_idx, item, sym, quote, news) in fetched {
            let cur = quote
                .as_ref()
                .map(|q| folio_finance::currency_symbol(&q.currency))
                .unwrap_or("$");
            let price_text = quote
                .as_ref()
                .map(|q| format!("{cur}{:.2}", q.price))
                .unwrap_or_else(|| "-".to_string());
            let change_pct = quote.as_ref().and_then(|q| q.change_percent);
            let change_pct_text = change_pct
                .map(|p| format!("{p:+.2}%"))
                .unwrap_or_else(|| "-".to_string());
            change_pct_map.insert(item.symbol.clone(), change_pct);

            if let Some(ref q) = quote {
                evidences.push(EvidenceRefRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    artifact_id: String::new(),
                    symbol: sym.as_str().to_string(),
                    metric: format!("{} 现价与涨跌", item.symbol),
                    value_text: format!("{price_text} ({change_pct_text})"),
                    currency: Some(q.currency.clone()),
                    period: Some("Realtime".to_string()),
                    fiscal_year: None,
                    formula: None,
                    source: q.source.clone(),
                    endpoint: q.endpoint.clone(),
                    retrieved_at: q.retrieved_at.to_rfc3339(),
                });
            }

            scan_inputs.push(WatchlistScanInputItem {
                symbol: item.symbol.clone(),
                display_name: item
                    .display_name
                    .clone()
                    .unwrap_or_else(|| item.symbol.clone()),
                price_text,
                change_pct_text,
                news_headlines: news.into_iter().map(|n| n.title).collect(),
            });
        }

        let input_by_symbol: HashMap<String, WatchlistScanInputItem> = scan_inputs
            .iter()
            .cloned()
            .map(|item| (item.symbol.clone(), item))
            .collect();
        let scan_res = self
            .run_task_with_fallback(ModelTaskKind::WatchlistScan, &cancel, |cfg, secret, c| {
                let inputs = scan_inputs.clone();
                async move { scan_watchlist_movers(&cfg, secret.as_ref(), inputs, c).await }
            })
            .await
            .map_err(|e| format_agent_error_zh(&e))?;
        let notes = scan_res.value;
        let used_model = scan_res.used_cfg.model;
        let fallback_note = scan_res
            .fell_back_from
            .as_ref()
            .map(|(fast_m, code)| format!("（由 `{fast_m}` 异常 {code} 自动降级）"))
            .unwrap_or_default();

        let insight_dao = FastInsightDao::new(&self.storage);
        let now = now_iso8601();
        let mut out_notes = Vec::new();
        let mut structured_items = Vec::new();
        let mut md = format!(
            "# 自选股快速巡检简报\n\n> 生成模型: `{}`{fallback_note} · 扫描标的: {} 只 · 时间: {}\n\n| 标的 | 最新价 | 涨跌幅 | 信号 | 一句话驱动归因 |\n|---|---:|---:|---|---|\n",
            used_model,
            notes.len(),
            now.chars().take(19).collect::<String>()
        );

        for note in notes {
            let Some(inp) = input_by_symbol.get(&note.symbol) else {
                continue;
            };
            let cache_key = format!("wl_scan:{}", note.symbol);
            let _ = insight_dao
                .upsert(NewFastInsight {
                    cache_key: &cache_key,
                    task_kind: "watchlist_scan",
                    symbol: Some(&note.symbol),
                    summary_text: &note.summary_text,
                    sentiment: Some(&note.sentiment),
                    model_id: &note.model_id,
                    ttl: chrono::Duration::hours(6),
                })
                .await;

            let badge = match note.sentiment.as_str() {
                "positive" => "偏多",
                "caution" => "留意",
                _ => "中性",
            };
            let clean_summary = note.summary_text.replace('|', "/");
            md.push_str(&format!(
                "| {} ({}) | {} | {} | {} | {} |\n",
                note.symbol,
                inp.display_name,
                inp.price_text,
                inp.change_pct_text,
                badge,
                clean_summary
            ));

            structured_items.push(serde_json::json!({
                "symbol": note.symbol,
                "display_name": inp.display_name,
                "price_text": inp.price_text,
                "change_pct_text": inp.change_pct_text,
                "change_pct": change_pct_map.get(&note.symbol).copied().flatten(),
                "sentiment": note.sentiment,
                "summary_text": note.summary_text,
                "model_id": note.model_id,
            }));

            out_notes.push(WatchlistFastNote {
                symbol: note.symbol,
                summary_text: note.summary_text,
                sentiment: note.sentiment,
                model_id: note.model_id,
                created_at: now.clone(),
            });
        }

        let artifact_id = format!("art-{}", uuid::Uuid::new_v4().simple());
        for ev in &mut evidences {
            ev.artifact_id = artifact_id.clone();
        }
        let art = ArtifactRecord {
            id: artifact_id.clone(),
            session_id: None,
            symbol: out_notes.first().map(|n| n.symbol.clone()),
            kind: ArtifactKind::ResearchReport.as_str().to_string(),
            title: format!(
                "自选股快速巡检简报 ({})",
                now.chars().take(10).collect::<String>()
            ),
            content_json: serde_json::json!({
                "kind": "watchlist_fast_scan",
                "model": used_model,
                "count": out_notes.len(),
                "generated_at": now.chars().take(19).collect::<String>(),
                "items": structured_items,
            })
            .to_string(),
            markdown_body: Some(md),
            created_at: now.clone(),
            updated_at: now,
            report_id: None,
            thread_id: None,
        };
        ArtifactDao::new(&self.storage)
            .save_with_evidence(&art, &evidences)
            .await
            .map_err(|e| e.to_string())?;

        Ok((out_notes, artifact_id))
    }

    pub async fn export_artifact_markdown(&self, artifact_id: &str) -> Result<PathBuf, String> {
        let (art, evs, exps) = self
            .load_artifact_detail_with_explanations(artifact_id)
            .await
            .ok_or_else(|| format!("未找到研究产物 `{artifact_id}`"))?;
        let export_dir = self.data_dir.join("exports");
        std::fs::create_dir_all(&export_dir).map_err(|e| e.to_string())?;

        let sym_prefix = art
            .symbol
            .as_deref()
            .unwrap_or("FOLIO")
            .replace(['/', '\\', ' '], "_");
        let short_id: String = art.id.chars().take(16).collect();
        let out_path = export_dir.join(format!("{sym_prefix}-{short_id}.md"));

        let mut content = format!(
            "# {}\n\n- 标的: {}\n- 类型: {}\n- 导出时间: {}\n\n---\n\n{}\n",
            art.title,
            art.symbol.as_deref().unwrap_or("-"),
            art.kind,
            now_iso8601(),
            art.markdown_body
                .unwrap_or_else(|| format!("```json\n{}\n```", art.content_json))
        );

        if !evs.is_empty() {
            content.push_str("\n---\n\n## 可验证证据链与审计说明\n\n");
            for (idx, ev) in evs.iter().enumerate() {
                let (status, note) = audit_evidence_record(ev);
                content.push_str(&format!(
                    "### [E{}] {} · {} ({})\n- 数值: `{}`\n- 来源: `{}` · 接口: `{}`\n- 核验状态: **{}** ({})\n",
                    idx + 1,
                    ev.symbol,
                    ev.metric,
                    ev.period.as_deref().unwrap_or("-"),
                    ev.value_text,
                    ev.source,
                    ev.endpoint,
                    status.label_zh(),
                    note
                ));
                if let Some(ref formula) = ev.formula {
                    content.push_str(&format!("- 计算公式: `{formula}`\n"));
                }
                if let Some(exp) = exps.get(&ev.id) {
                    content.push_str(&format!(
                        "\n> 模型辅助解读 ({}):\n\n{}\n",
                        exp.model_id, exp.explanation_markdown
                    ));
                }
                content.push('\n');
            }
        }

        std::fs::write(&out_path, content).map_err(|e| e.to_string())?;
        Ok(out_path)
    }

    pub async fn load_recent_sessions(&self, limit: i64) -> Vec<SessionRecord> {
        SessionDao::new(&self.storage)
            .list_recent(limit)
            .await
            .unwrap_or_default()
    }

    pub async fn load_session_events(&self, session_id: &str) -> Vec<AgentEventRecord> {
        SessionDao::new(&self.storage)
            .list_events(session_id)
            .await
            .unwrap_or_default()
    }

    pub async fn auto_title_session(
        &self,
        session_id: &str,
        first_prompt: &str,
        symbol: Option<&str>,
    ) -> Option<String> {
        self.auto_title_session_with_cancel(
            session_id,
            first_prompt,
            symbol,
            self.shutdown_cancel.child_token(),
        )
        .await
    }

    pub async fn auto_title_session_with_cancel(
        &self,
        session_id: &str,
        first_prompt: &str,
        symbol: Option<&str>,
        cancel: CancellationToken,
    ) -> Option<String> {
        if cancel.is_cancelled() {
            return None;
        }
        let prompt_owned = first_prompt.to_string();
        let symbol_owned = symbol.map(ToString::to_string);
        let title = match self
            .run_task_with_fallback(ModelTaskKind::SessionTitle, &cancel, |cfg, secret, c| {
                let p = prompt_owned.clone();
                let s = symbol_owned.clone();
                async move {
                    try_generate_session_title(&cfg, secret.as_ref(), &p, s.as_deref(), c).await
                }
            })
            .await
        {
            Ok(res) => res.value,
            Err(AgentError::Cancelled) => return None,
            Err(_) => {
                generate_session_title(&mock_demo_llm_config(), None, first_prompt, symbol, cancel)
                    .await
            }
        };
        if SessionDao::new(&self.storage)
            .update_title(session_id, &title)
            .await
            .is_ok()
        {
            Some(title)
        } else {
            None
        }
    }

    pub fn budget_policy(&self) -> BudgetPolicy {
        self.agent_budget
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn update_budget_policy(&self, policy: BudgetPolicy) -> Result<BudgetPolicy, String> {
        let clamped = BudgetPolicy {
            max_turns: policy.max_turns.clamp(4, 48),
            max_tool_calls: policy.max_tool_calls.clamp(8, 96),
            max_total_tokens: policy.max_total_tokens.clamp(50_000, 2_000_000),
            step_timeout_secs: policy.step_timeout_secs.clamp(15, 180),
            total_timeout_secs: policy.total_timeout_secs.clamp(60, 900),
            require_approval_for_writes: policy.require_approval_for_writes,
        };
        if let Ok(mut guard) = self.agent_budget.lock() {
            *guard = clamped.clone();
        }
        let json = serde_json::to_string_pretty(&clamped).map_err(|e| e.to_string())?;
        if let Some(parent) = self.budget_config_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&self.budget_config_path, json).map_err(|e| e.to_string())?;
        Ok(clamped)
    }

    pub async fn validate_and_save_fmp_key(
        &self,
        raw_key: &str,
    ) -> Result<ProviderCapabilities, String> {
        self.validate_and_save_fmp_key_with_cancel(raw_key, self.shutdown_cancel.child_token())
            .await
    }

    pub async fn validate_and_save_fmp_key_with_cancel(
        &self,
        raw_key: &str,
        cancel: CancellationToken,
    ) -> Result<ProviderCapabilities, String> {
        if cancel.is_cancelled() {
            return Err("任务已取消".to_string());
        }
        let trimmed = raw_key.trim();
        if trimmed.is_empty() {
            return Err("FMP API Key cannot be empty".to_string());
        }
        let secret = SecretString::new(trimmed.to_owned().into_boxed_str());
        let probe_client = FmpProvider::new(
            SecretString::new(trimmed.to_owned().into_boxed_str()),
            self.finance.scheduler(),
        )
        .map_err(|e| e.to_string())?;

        let caps = probe_client
            .validate_key_and_probe(cancel)
            .await
            .map_err(|e| e.to_string())?;

        let cred_ref = CredentialRef::fmp_default();
        self.credentials
            .set_secret(&cred_ref, &secret)
            .map_err(|e| e.to_string())?;

        self.finance
            .switch_to_fmp_with_caps(secret, Some(caps.clone()))
            .map_err(|e| e.to_string())?;

        let now = now_iso8601();
        let caps_json = serde_json::to_string(&caps).ok();
        let _ = ProviderDao::new(&self.storage)
            .upsert(&ProviderConfigRecord {
                id: "fmp-default".to_string(),
                category: ProviderCategory::MarketData.as_str().to_string(),
                provider_kind: "fmp".to_string(),
                display_name: "Financial Modeling Prep".to_string(),
                base_url: Some(folio_finance::fmp::endpoints::FMP_STABLE_BASE_URL.to_string()),
                default_model: None,
                credential_ref: cred_ref.as_str().to_string(),
                capabilities_json: caps_json,
                is_enabled: 1,
                is_default: 1,
                created_at: now.clone(),
                updated_at: now,
            })
            .await;

        Ok(caps)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn run_agent_task(
        &self,
        conversation_id: String,
        prompt: String,
        history_messages: Vec<(String, String)>,
        active_symbol: Option<String>,
        active_skill: Option<String>,
        budget: BudgetPolicy,
        event_tx: mpsc::UnboundedSender<AgentEvent>,
        cancel: CancellationToken,
    ) -> Result<AgentOutcome, String> {
        let provider = self
            .load_llm_config_for_task(ModelTaskKind::ResearchChat)
            .await;
        let watchlist = self
            .load_watchlist()
            .await
            .into_iter()
            .map(|w| w.symbol)
            .collect();

        let pending_release = self.sandbox.peek_pending_release_notice(&conversation_id);
        let kernel_ctx = KernelPromptContext {
            state: self.sandbox.kernel_snapshot(&conversation_id),
            pending_release: pending_release.clone(),
        };

        let clamped_budget = BudgetPolicy {
            max_turns: budget.max_turns.clamp(4, 48),
            max_tool_calls: budget.max_tool_calls.clamp(8, 96),
            max_total_tokens: budget.max_total_tokens.clamp(50_000, 2_000_000),
            step_timeout_secs: budget.step_timeout_secs.clamp(15, 180),
            total_timeout_secs: budget.total_timeout_secs.clamp(60, 900),
            require_approval_for_writes: budget.require_approval_for_writes,
        };

        let gate: Arc<dyn ApprovalGate> = Arc::new(ChannelApprovalGate {
            pending: Arc::clone(&self.pending_approvals),
            cancel: cancel.clone(),
            timeout: Duration::from_secs(clamped_budget.step_timeout_secs.max(30)),
        });

        let backend: Arc<dyn AgentBackend> = if provider.kind == LlmProviderKind::MockDemo {
            Arc::new(
                MockAgentBackend::new(
                    Arc::clone(&self.finance) as Arc<dyn FinancialDataProvider>,
                    self.storage.clone(),
                    Arc::clone(&self.sandbox),
                    self.workspace_tx.clone(),
                )
                .with_output_store(Arc::clone(&self.output_store))
                .with_approval_gate(gate),
            )
        } else {
            Arc::new(
                RigBackend::new(
                    Arc::clone(&self.credentials),
                    Arc::clone(&self.finance) as Arc<dyn FinancialDataProvider>,
                    self.storage.clone(),
                    Arc::clone(&self.sandbox),
                    self.workspace_tx.clone(),
                )
                .with_output_store(Arc::clone(&self.output_store))
                .with_approval_gate(gate),
            )
        };

        let out = self
            .agent_runtime
            .run_conversation_turn(
                backend,
                conversation_id.clone(),
                prompt,
                history_messages,
                Some(kernel_ctx),
                active_symbol,
                watchlist,
                active_skill,
                provider,
                clamped_budget,
                event_tx,
                cancel,
            )
            .await
            .map_err(|e| format_agent_error_zh(&e));

        // 若旧释放提示已在本次对话发送给 Agent，且期间未触发新的内核释放事件，则清除旧挂起标志
        if let Some(consumed) = pending_release
            && let Some(latest) = self.sandbox.peek_pending_release_notice(&conversation_id)
            && latest == consumed
        {
            self.sandbox.clear_pending_release_notice(&conversation_id);
        }

        out
    }

    pub async fn list_workspace_files(&self) -> Vec<WorkspaceFileRecord> {
        WorkspaceFileDao::new(&self.storage)
            .list(50)
            .await
            .unwrap_or_default()
    }

    /// 校验并导入本地研究资料文件（复制托管副本到 `<data_dir>/workspace_files` 并注册到 SQLite），
    /// 供 Agent 工具与 Python 沙箱安全按需读取。
    pub async fn import_workspace_files(&self, paths: Vec<PathBuf>) -> WorkspaceFileImportResult {
        let mut result = WorkspaceFileImportResult::default();
        if paths.is_empty() {
            return result;
        }

        let files_dir = self.data_dir.join("workspace_files");
        if let Err(err) = std::fs::create_dir_all(&files_dir) {
            result.skipped.push((
                "workspace_files".to_string(),
                format!("创建工作区文件托管目录失败: {err}"),
            ));
            return result;
        }

        let dao = WorkspaceFileDao::new(&self.storage);
        for path in paths {
            let display_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| path.display().to_string());

            let meta = match tokio::fs::metadata(&path).await {
                Ok(m) => m,
                Err(err) => {
                    result
                        .skipped
                        .push((display_name, format!("无法读取文件信息: {err}")));
                    continue;
                }
            };
            if !meta.is_file() {
                result
                    .skipped
                    .push((display_name, "仅支持导入普通文件，不支持目录".to_string()));
                continue;
            }
            if meta.len() > MAX_IMPORT_FILE_BYTES {
                result.skipped.push((
                    display_name,
                    format!(
                        "文件大小 {:.1} MB 超过 32 MB 导入上限",
                        meta.len() as f64 / (1024.0 * 1024.0)
                    ),
                ));
                continue;
            }

            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default();

            let bytes = match tokio::fs::read(&path).await {
                Ok(b) => b,
                Err(err) => {
                    result
                        .skipped
                        .push((display_name, format!("读取文件内容失败: {err}")));
                    continue;
                }
            };
            if !is_allowed_text_extension(&ext) {
                if bytes.contains(&0) {
                    result.skipped.push((
                        display_name,
                        "不支持二进制文件（仅支持 JSON/Markdown/CSV/TXT 等文本研究资料）"
                            .to_string(),
                    ));
                    continue;
                }
                if std::str::from_utf8(&bytes).is_err() {
                    result.skipped.push((
                        display_name,
                        format!("不支持的扩展名 `.{ext}` 或非 UTF-8 编码文件"),
                    ));
                    continue;
                }
            } else if bytes.contains(&0) {
                result.skipped.push((
                    display_name,
                    "文件内容包含二进制 NUL 字节，已跳过导入".to_string(),
                ));
                continue;
            }

            let text = match String::from_utf8(bytes) {
                Ok(t) => t,
                Err(_) => {
                    result.skipped.push((
                        display_name,
                        "仅支持 UTF-8 编码的文本/JSON/CSV 文件".to_string(),
                    ));
                    continue;
                }
            };

            let digest = sha256_hex(text.as_bytes());
            let safe_name = sanitize_import_filename(&display_name);
            let stored_file_name = format!("{}_{}", &digest[..16], safe_name);
            let stored_path = files_dir.join(stored_file_name);

            if let Err(err) = tokio::fs::write(&stored_path, text.as_bytes()).await {
                result
                    .skipped
                    .push((display_name, format!("写入工作区托管副本失败: {err}")));
                continue;
            }

            let line_count = if text.is_empty() {
                0
            } else {
                text.lines().count() as i64
            };
            let (mime_type, schema_hint, summary) =
                inspect_imported_text_file(&display_name, &ext, &text);

            let rec = WorkspaceFileRecord {
                id: format!("file-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]),
                name: display_name.clone(),
                stored_path: stored_path.display().to_string(),
                source_path: Some(path.display().to_string()),
                mime_type,
                extension: ext,
                size_bytes: text.len() as i64,
                line_count,
                sha256: digest,
                schema_hint,
                summary,
                created_at: String::new(),
                updated_at: String::new(),
            };

            match dao.upsert_by_sha256(&rec).await {
                Ok(saved) => result.imported.push(saved),
                Err(err) => result
                    .skipped
                    .push((display_name, format!("保存文件注册表失败: {err}"))),
            }
        }

        result
    }

    /// 移除指定已导入研究文件（当磁盘托管副本不再被任何记录引用时一并清理）。
    pub async fn remove_workspace_file(&self, file_id: &str) -> Result<bool, String> {
        let dao = WorkspaceFileDao::new(&self.storage);
        let removed = dao
            .delete(file_id)
            .await
            .map_err(|e| format!("移除导入文件失败: {e}"))?;
        let Some(rec) = removed else {
            return Ok(false);
        };
        let remaining = dao
            .count_by_stored_path(&rec.stored_path)
            .await
            .unwrap_or(1);
        if remaining == 0 {
            let _ = tokio::fs::remove_file(&rec.stored_path).await;
        }
        Ok(true)
    }
}

pub const MAX_IMPORT_FILE_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub struct WorkspaceFileImportResult {
    pub imported: Vec<WorkspaceFileRecord>,
    pub skipped: Vec<(String, String)>,
}

fn is_allowed_text_extension(ext: &str) -> bool {
    matches!(
        ext,
        "json"
            | "jsonl"
            | "md"
            | "markdown"
            | "txt"
            | "csv"
            | "tsv"
            | "yaml"
            | "yml"
            | "toml"
            | "xml"
            | "html"
            | "htm"
            | "log"
            | "py"
            | "sql"
    )
}

fn sanitize_import_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "imported_file.txt".to_string()
    } else {
        trimmed.chars().take(80).collect()
    }
}

/// 自动识别导入研究资料的文件类型、结构提示与精炼中文摘要（纯函数，无副作用）。
pub fn inspect_imported_text_file(
    _name: &str,
    ext: &str,
    content: &str,
) -> (String, Option<String>, String) {
    let mime = match ext {
        "json" | "jsonl" => "application/json",
        "md" | "markdown" => "text/markdown",
        "csv" => "text/csv",
        "tsv" => "text/tab-separated-values",
        "yaml" | "yml" => "application/yaml",
        _ => "text/plain",
    }
    .to_string();

    if matches!(ext, "json" | "")
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(content)
    {
        if let Some(obj) = val.as_object() {
            let schema_ver = obj
                .get("schema_version")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            if schema_ver
                .as_deref()
                .is_some_and(|s| s.contains("industry_chain.graph"))
                || (obj.get("nodes").is_some_and(|v| v.is_array())
                    && obj.get("edges").is_some_and(|v| v.is_array()))
            {
                let title = obj
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("产业链图谱");
                let nodes_len = obj
                    .get("nodes")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0);
                let edges_len = obj
                    .get("edges")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0);
                let hint = schema_ver.or_else(|| Some("industry_chain_graph".to_string()));
                let summary = format!("{title}: {nodes_len} 节点 / {edges_len} 边");
                return ("application/json".to_string(), hint, summary);
            }
            let sample_keys: Vec<&str> = obj.keys().take(4).map(String::as_str).collect();
            let summary = format!(
                "JSON 对象 ({} 个顶层字段: {})",
                obj.len(),
                sample_keys.join(", ")
            );
            return ("application/json".to_string(), schema_ver, summary);
        }
        if let Some(arr) = val.as_array() {
            let summary = format!("JSON 数组 ({} 条记录)", arr.len());
            return ("application/json".to_string(), None, summary);
        }
    }

    if matches!(ext, "csv" | "tsv") {
        let sep = if ext == "tsv" { '\t' } else { ',' };
        let mut lines = content.lines().filter(|l| !l.trim().is_empty());
        if let Some(header) = lines.next() {
            let cols: Vec<&str> = header.split(sep).map(str::trim).collect();
            let rows_count = lines.count();
            let head_cols: Vec<&str> = cols.iter().take(4).copied().collect();
            let summary = format!(
                "{} 表格 ({} 列 [{}], {} 行数据)",
                ext.to_ascii_uppercase(),
                cols.len(),
                head_cols.join(", "),
                rows_count
            );
            return (mime, Some("tabular".to_string()), summary);
        }
    }

    let line_count = content.lines().count();
    if matches!(ext, "md" | "markdown") {
        if let Some(heading) = content
            .lines()
            .map(str::trim)
            .find(|l| l.starts_with('#'))
            .map(|l| l.trim_start_matches('#').trim())
            .filter(|s| !s.is_empty())
        {
            return (
                mime,
                Some("markdown".to_string()),
                format!("{heading} ({line_count} 行)"),
            );
        }
        return (
            mime,
            Some("markdown".to_string()),
            format!("Markdown 文档 ({line_count} 行)"),
        );
    }

    let summary = format!(
        "文本文档 ({line_count} 行, {} 字符)",
        content.chars().count()
    );
    (mime, None, summary)
}

async fn seed_default_watchlist(storage: &StoragePool) -> anyhow::Result<()> {
    let dao = WatchlistDao::new(storage);
    dao.ensure_default_watchlist().await?;
    let existing = dao.list_items(DEFAULT_WATCHLIST_ID).await?;
    if existing.is_empty() {
        for (sym, name, ex) in [
            ("NVDA", "NVIDIA Corporation", "NASDAQ"),
            ("AAPL", "Apple Inc.", "NASDAQ"),
            ("MSFT", "Microsoft Corporation", "NASDAQ"),
            ("0700.HK", "腾讯控股", "HKSE"),
            ("9988.HK", "阿里巴巴-W", "HKSE"),
            ("3690.HK", "美团-W", "HKSE"),
            ("1810.HK", "小米集团-W", "HKSE"),
            ("600519.SS", "贵州茅台", "SSE"),
            ("601318.SS", "中国平安", "SSE"),
            ("600036.SS", "招商银行", "SSE"),
            ("601398.SS", "工商银行", "SSE"),
            ("300750.SZ", "宁德时代", "SZSE"),
        ] {
            dao.add_symbol(DEFAULT_WATCHLIST_ID, sym, Some(name), Some(ex))
                .await?;
        }
    }
    Ok(())
}

fn resolve_data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return PathBuf::from(xdg).join("folio");
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("folio");
    }
    PathBuf::from(".folio-data")
}

fn mock_demo_llm_config() -> LlmProviderConfig {
    LlmProviderConfig {
        id: "mock-demo".to_string(),
        kind: LlmProviderKind::MockDemo,
        display_name: "Mock Research Demo (No Key)".to_string(),
        base_url: None,
        model: LlmProviderKind::MockDemo.default_model().to_string(),
        credential_ref: CredentialRef::llm_provider("mock-demo").unwrap(),
        anthropic_version: None,
    }
}

fn sanitize_profile_id(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(40)
        .collect()
}

#[cfg(test)]
impl AppServices {
    pub(crate) fn for_test(temp_dir: PathBuf) -> anyhow::Result<Arc<Self>> {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("folio-test-tokio")
                .enable_all()
                .build()?,
        );
        std::fs::create_dir_all(&temp_dir)?;
        let db_path = temp_dir.join("test.db");
        let storage = runtime.block_on(StoragePool::connect_in_memory())?;
        runtime.block_on(seed_default_watchlist(&storage))?;

        let credentials = Arc::new(CredentialManager::memory_only());
        let finance = Arc::new(DynamicFinanceProvider::new_mock(storage.clone()));
        let sandbox = Arc::new(PythonSandbox::from_data_dir(
            &temp_dir,
            SandboxConfig::default(),
        )?);
        let output_store = Arc::new(ToolOutputStore::new(temp_dir.join("tool_outputs")));
        let skills = SkillsRegistry::load_default(None);
        let agent_runtime = Arc::new(AgentRuntime::new(storage.clone(), skills));
        let (workspace_tx, workspace_rx) = mpsc::unbounded_channel();

        Ok(Arc::new(Self {
            runtime,
            storage,
            credentials,
            finance,
            sandbox,
            output_store,
            agent_runtime,
            workspace_tx,
            workspace_rx: Arc::new(tokio::sync::Mutex::new(workspace_rx)),
            sandbox_config_path: temp_dir.join("sandbox_config.json"),
            budget_config_path: temp_dir.join("agent_budget.json"),
            model_tasks_config_path: temp_dir.join("model_task_assignments.json"),
            data_dir: temp_dir,
            db_path,
            agent_budget: Mutex::new(BudgetPolicy::default()),
            model_task_assignments: Mutex::new(ModelTaskAssignments::default()),
            pending_approvals: Arc::new(Mutex::new(HashMap::new())),
            shutdown_cancel: CancellationToken::new(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_temp_dir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "folio-svc-test-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let _ = std::fs::create_dir_all(&p);
        p
    }

    #[test]
    fn llm_profile_crud_dual_role_routing_and_zero_plaintext_in_sqlite() {
        let tmp = test_temp_dir("llm-crud");
        let svc = AppServices::for_test(tmp.clone()).unwrap();
        let rt = Arc::clone(&svc.runtime);

        rt.block_on(async {
            // 1. 未配置外部 Key 时，Primary 和 Fast 默认回退到 Mock Demo
            assert_eq!(
                svc.load_active_llm_config().await.kind,
                LlmProviderKind::MockDemo
            );
            assert_eq!(
                svc.load_fast_llm_config().await.kind,
                LlmProviderKind::MockDemo
            );

            // 2. 创建一个同时挂载 deepseek-chat + qwen2.5-72b-instruct 的供应方，并设为 Primary
            let prof = svc
                .upsert_llm_profile(UpsertLlmProfileInput {
                    id: Some("deepseek-gw".to_string()),
                    kind: LlmProviderKind::DeepSeek,
                    display_name: "DeepSeek Gateway".to_string(),
                    base_url: Some("https://api.deepseek.com/v1".to_string()),
                    default_model: "deepseek-chat".to_string(),
                    models: vec![
                        "deepseek-chat".to_string(),
                        "qwen2.5-72b-instruct".to_string(),
                    ],
                    api_key: Some("sk-secret-test-9999".to_string()),
                    set_as_primary: true,
                    set_as_fast: false,
                    fast_model: None,
                })
                .await
                .unwrap();

            assert_eq!(prof.id, "deepseek-gw");
            assert!(prof.is_primary);
            assert!(!prof.is_fast);
            assert_eq!(prof.models.len(), 2);

            // Fast 未显式指定时回退到 Primary
            let fast_fallback = svc.load_fast_llm_config().await;
            assert_eq!(fast_fallback.id, "deepseek-gw");
            assert_eq!(fast_fallback.model, "deepseek-chat");

            // 3. 将同一个 API 下的 qwen2.5-72b-instruct 指定为 Fast 角色
            let fast_cfg = svc
                .set_fast_llm_model("deepseek-gw", "qwen2.5-72b-instruct")
                .await
                .unwrap();
            assert_eq!(fast_cfg.model, "qwen2.5-72b-instruct");
            assert_eq!(svc.load_active_llm_config().await.model, "deepseek-chat");
            assert_eq!(
                svc.load_fast_llm_config().await.model,
                "qwen2.5-72b-instruct"
            );

            // 4. 验证 SQLite 中不存明文 API Key
            let raw_rec = ProviderDao::new(&svc.storage)
                .get("deepseek-gw")
                .await
                .unwrap()
                .unwrap();
            let serialized = format!("{raw_rec:?}");
            assert!(!serialized.contains("sk-secret-test-9999"));

            // 5. 删除自定义配置后平滑回退 Mock Demo
            svc.delete_llm_profile("deepseek-gw").await.unwrap();
            let list = svc.list_llm_profiles().await;
            assert!(list.iter().any(|p| p.id == "mock-demo"));
            assert!(!list.iter().any(|p| p.id == "deepseek-gw"));
            assert_eq!(
                svc.load_active_llm_config().await.kind,
                LlmProviderKind::MockDemo
            );
        });

        drop(rt);
        drop(svc);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn evidence_explanation_cell_explain_watchlist_scan_and_markdown_export() {
        let tmp = test_temp_dir("e2e-fast-tasks");
        let svc = AppServices::for_test(tmp.clone()).unwrap();
        let rt = Arc::clone(&svc.runtime);

        rt.block_on(async {
            // 1. 自选股并发快扫 + 生成带结构化 items 与分标的 metric 的产物
            let (notes, art_id) = svc.run_watchlist_fast_scan().await.unwrap();
            assert!(!notes.is_empty());

            let cached_notes = svc.load_cached_watchlist_notes().await;
            assert!(cached_notes.contains_key("NVDA"));

            let (art, evs, _exps) = svc
                .load_artifact_detail_with_explanations(&art_id)
                .await
                .unwrap();
            assert!(!evs.is_empty());
            assert!(evs.iter().any(|e| e.metric.contains("NVDA 现价与涨跌")));
            let content_v: serde_json::Value = serde_json::from_str(&art.content_json).unwrap();
            assert_eq!(content_v["kind"], "watchlist_fast_scan");
            assert!(
                content_v["items"]
                    .as_array()
                    .is_some_and(|arr| !arr.is_empty())
            );

            // 2. 单条证据解释缓存命中 & 强制刷新
            let first_ev_id = evs[0].id.clone();
            let exp1 = svc
                .explain_artifact_evidence(&art_id, &first_ev_id, false)
                .await
                .unwrap();
            let exp_cached = svc
                .explain_artifact_evidence(&art_id, &first_ev_id, false)
                .await
                .unwrap();
            assert_eq!(exp1.generated_at, exp_cached.generated_at);

            // 3. 批量证据解释
            let batch_exps = svc.batch_explain_artifact_evidences(&art_id).await.unwrap();
            assert_eq!(batch_exps.len(), evs.len());

            // 4. 导出 Markdown（包含正文、证据表与 AI 解释）
            let export_path = svc.export_artifact_markdown(&art_id).await.unwrap();
            let exported = std::fs::read_to_string(&export_path).unwrap();
            assert!(exported.contains(&art.title));
            assert!(exported.contains(&evs[0].metric));
            assert!(exported.contains("## 可验证证据链与审计说明"));
            assert!(exported.contains("> 模型辅助解读 ("));

            // 5. 财报单元格快解与缓存命中
            let cell1 = svc
                .quick_explain_financial_cell(
                    "NVDA",
                    "营业收入",
                    "FY2025",
                    "$130.5B",
                    "FY2024=$60.9B",
                )
                .await
                .unwrap();
            let cell2 = svc
                .quick_explain_financial_cell(
                    "NVDA",
                    "营业收入",
                    "FY2025",
                    "$130.5B",
                    "FY2024=$60.9B",
                )
                .await
                .unwrap();
            assert_eq!(cell1.created_at, cell2.created_at);
            assert!(!cell1.summary_text.is_empty());
        });

        drop(rt);
        drop(svc);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn budget_policy_update_clamps_and_persists() {
        let tmp = test_temp_dir("budget-policy");
        let svc = AppServices::for_test(tmp.clone()).unwrap();

        let updated = svc
            .update_budget_policy(BudgetPolicy {
                max_turns: 999,
                max_tool_calls: 2,
                max_total_tokens: 5_000_000,
                step_timeout_secs: 5,
                total_timeout_secs: 1200,
                require_approval_for_writes: false,
            })
            .unwrap();

        assert_eq!(updated.max_turns, 48);
        assert_eq!(updated.max_tool_calls, 8);
        assert_eq!(updated.max_total_tokens, 2_000_000);
        assert_eq!(updated.step_timeout_secs, 15);
        assert_eq!(updated.total_timeout_secs, 900);
        assert!(!updated.require_approval_for_writes);
        assert_eq!(svc.budget_policy().max_turns, 48);

        let disk_raw = std::fs::read_to_string(tmp.join("agent_budget.json")).unwrap();
        let persisted: BudgetPolicy = serde_json::from_str(&disk_raw).unwrap();
        assert_eq!(persisted.max_turns, 48);
        assert!(!persisted.require_approval_for_writes);

        drop(svc);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn fast_model_failure_falls_back_to_primary_and_propagates_cancel() {
        let tmp = test_temp_dir("fast-fallback-cancel");
        let svc = AppServices::for_test(tmp.clone()).unwrap();
        let rt = Arc::clone(&svc.runtime);

        rt.block_on(async {
            // 配置无密钥的 CustomOpenAi 作为 Fast 模型（会返回 MissingCredential），Primary 保持 MockDemo
            svc.upsert_llm_profile(UpsertLlmProfileInput {
                id: Some("broken-fast".to_string()),
                kind: LlmProviderKind::CustomOpenAi,
                display_name: "Broken Fast Gateway".to_string(),
                base_url: Some("http://127.0.0.1:9/v1".to_string()),
                default_model: "qwen-broken-fast".to_string(),
                models: vec!["qwen-broken-fast".to_string()],
                api_key: None,
                set_as_primary: false,
                set_as_fast: true,
                fast_model: Some("qwen-broken-fast".to_string()),
            })
            .await
            .unwrap();

            assert_eq!(svc.load_fast_llm_config().await.model, "qwen-broken-fast");
            assert_eq!(
                svc.load_active_llm_config().await.kind,
                LlmProviderKind::MockDemo
            );

            // 1. 预取消令牌应立即阻断而不触发降级回退
            let cancelled = CancellationToken::new();
            cancelled.cancel();
            let scan_cancel_err = svc
                .run_watchlist_fast_scan_with_cancel(cancelled.clone())
                .await
                .unwrap_err();
            assert!(scan_cancel_err.contains("取消"));
            assert!(
                svc.quick_explain_financial_cell_with_cancel(
                    "NVDA",
                    "毛利率",
                    "FY2025",
                    "75.0%",
                    "FY2024=72.7%",
                    cancelled.clone(),
                )
                .await
                .unwrap_err()
                .contains("取消")
            );
            assert!(
                svc.auto_title_session_with_cancel(
                    "s-cancel",
                    "分析 NVDA",
                    Some("NVDA"),
                    cancelled
                )
                .await
                .is_none()
            );

            // 2. 自选股快扫从失效 Fast 自动降级到 Primary (MockDemo)
            let (notes, art_id) = svc
                .run_watchlist_fast_scan_with_cancel(CancellationToken::new())
                .await
                .unwrap();
            assert!(!notes.is_empty());
            let (art, evs, _) = svc
                .load_artifact_detail_with_explanations(&art_id)
                .await
                .unwrap();
            assert!(
                art.markdown_body
                    .as_deref()
                    .unwrap_or_default()
                    .contains("自动降级")
            );

            // 3. 单条与批量证据解读自动降级到 Primary
            let single = svc
                .explain_artifact_evidence_with_cancel(
                    &art_id,
                    &evs[0].id,
                    true,
                    CancellationToken::new(),
                )
                .await
                .unwrap();
            assert!(single.explanation_markdown.contains("已自动降级至主力模型"));
            assert_eq!(single.model_id, "folio-mock-analyst-v1");

            let (batch_saved, batch_failures) = svc
                .batch_explain_artifact_evidences_report(&art_id, CancellationToken::new())
                .await
                .unwrap();
            assert!(batch_failures.is_empty());
            assert_eq!(batch_saved.len(), evs.len());

            // 4. 财报单元格快解自动降级到 Primary
            let cell = svc
                .quick_explain_financial_cell_with_cancel(
                    "NVDA",
                    "毛利率",
                    "FY2025",
                    "75.0%",
                    "FY2024=72.7%",
                    CancellationToken::new(),
                )
                .await
                .unwrap();
            assert!(cell.summary_text.contains("降级至主力模型"));
            assert_eq!(cell.model_id, "folio-mock-analyst-v1");

            // 5. 自动会话命名从失效 Fast 自动降级到 Primary
            let sid = "sess-auto-title-fallback";
            SessionDao::new(&svc.storage)
                .create(&SessionRecord {
                    id: sid.to_string(),
                    workspace_id: None,
                    title: "临时标题".to_string(),
                    symbol: Some("NVDA".to_string()),
                    skill_name: None,
                    provider_id: Some("mock-demo".to_string()),
                    status: "completed".to_string(),
                    token_budget: 400_000,
                    tool_call_budget: 32,
                    tokens_used: 0,
                    tool_calls_used: 0,
                    error_message: None,
                    created_at: now_iso8601(),
                    updated_at: now_iso8601(),
                })
                .await
                .unwrap();
            let title = svc
                .auto_title_session_with_cancel(
                    sid,
                    "请对比 NVDA 与 AMD 估值",
                    Some("NVDA"),
                    CancellationToken::new(),
                )
                .await
                .unwrap();
            assert!(!title.trim().is_empty());

            // 4. cancel_background_tasks 应立即取消派生子令牌
            let child = svc.shutdown_cancel.child_token();
            assert!(!child.is_cancelled());
            svc.cancel_background_tasks();
            assert!(child.is_cancelled());
        });

        drop(rt);
        drop(svc);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn batch_explain_persists_partial_successes_and_summarizes_failures() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let tmp = test_temp_dir("batch-partial");
        let svc = AppServices::for_test(tmp.clone()).unwrap();
        let rt = Arc::clone(&svc.runtime);

        rt.block_on(async {
            // 启动本地轻量 HTTP Mock 服务：第 1 次请求返回 200 OK，其余请求返回 400 Bad Request
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let hit_count = Arc::new(AtomicUsize::new(0));
            let hit_clone = Arc::clone(&hit_count);

            let server_task = tokio::spawn(async move {
                loop {
                    let Ok((mut socket, _)) = listener.accept().await else {
                        break;
                    };
                    let idx = hit_clone.fetch_add(1, Ordering::SeqCst);
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let _ = socket.read(&mut buf).await;
                        let (status, body) = if idx == 0 {
                            (
                                "200 OK",
                                serde_json::json!({
                                    "id": "chatcmpl-1",
                                    "object": "chat.completion",
                                    "created": 1700000000,
                                    "model": "test-model",
                                    "choices": [{
                                        "index": 0,
                                        "message": {
                                            "role": "assistant",
                                            "content": "这是有效的单条证据解读。"
                                        },
                                        "finish_reason": "stop"
                                    }],
                                    "usage": {
                                        "prompt_tokens": 10,
                                        "completion_tokens": 8,
                                        "total_tokens": 18
                                    }
                                })
                                .to_string(),
                            )
                        } else {
                            (
                                "400 Bad Request",
                                serde_json::json!({
                                    "error": {
                                        "message": "bad request for second evidence",
                                        "type": "invalid_request_error"
                                    }
                                })
                                .to_string(),
                            )
                        };
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                    });
                }
            });

            // 将本地服务同时设为 Primary 与 Fast，验证部分失败不丢弃已成功结果
            svc.upsert_llm_profile(UpsertLlmProfileInput {
                id: Some("local-partial".to_string()),
                kind: LlmProviderKind::CustomOpenAi,
                display_name: "Local Partial Mock".to_string(),
                base_url: Some(format!("http://{addr}/v1")),
                default_model: "test-model".to_string(),
                models: vec!["test-model".to_string()],
                api_key: Some("sk-local-test".to_string()),
                set_as_primary: true,
                set_as_fast: true,
                fast_model: Some("test-model".to_string()),
            })
            .await
            .unwrap();

            let art_id = "art-partial-1";
            let now = now_iso8601();
            let art = ArtifactRecord {
                id: art_id.to_string(),
                session_id: None,
                symbol: Some("NVDA".to_string()),
                kind: ArtifactKind::ResearchReport.as_str().to_string(),
                title: "Partial Batch Test".to_string(),
                content_json: "{}".to_string(),
                markdown_body: Some("# Test".to_string()),
                created_at: now.clone(),
                updated_at: now.clone(),
                report_id: None,
                thread_id: None,
            };
            let evs = vec![
                EvidenceRefRecord {
                    id: "ev-p-1".to_string(),
                    artifact_id: art_id.to_string(),
                    symbol: "NVDA".to_string(),
                    metric: "营业收入".to_string(),
                    value_text: "$130.5B".to_string(),
                    currency: Some("USD".to_string()),
                    period: Some("FY2025".to_string()),
                    fiscal_year: Some(2025),
                    formula: None,
                    source: "FMP".to_string(),
                    endpoint: "income-statement".to_string(),
                    retrieved_at: now.clone(),
                },
                EvidenceRefRecord {
                    id: "ev-p-2".to_string(),
                    artifact_id: art_id.to_string(),
                    symbol: "NVDA".to_string(),
                    metric: "净利润".to_string(),
                    value_text: "$72.9B".to_string(),
                    currency: Some("USD".to_string()),
                    period: Some("FY2025".to_string()),
                    fiscal_year: Some(2025),
                    formula: None,
                    source: "FMP".to_string(),
                    endpoint: "income-statement".to_string(),
                    retrieved_at: now,
                },
            ];
            ArtifactDao::new(&svc.storage)
                .save_with_evidence(&art, &evs)
                .await
                .unwrap();

            let (saved, failures) = svc
                .batch_explain_artifact_evidences_report(art_id, CancellationToken::new())
                .await
                .unwrap();
            assert_eq!(saved.len(), 1);
            assert_eq!(failures.len(), 1);

            // 验证已成功的那条已落盘，不会因另一条失败而被回滚丢弃
            let persisted = ArtifactDao::new(&svc.storage)
                .list_evidence_explanations(art_id)
                .await
                .unwrap();
            assert_eq!(persisted.len(), 1);
            assert_eq!(persisted[0].explanation_markdown, "这是有效的单条证据解读。");

            server_task.abort();
        });

        drop(rt);
        drop(svc);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn approval_gate_denies_on_timeout_and_cancel_and_cleans_pending() {
        let tmp = test_temp_dir("approval-gate");
        let svc = AppServices::for_test(tmp.clone()).unwrap();
        let rt = Arc::clone(&svc.runtime);

        rt.block_on(async {
            // 1. 超时自动拒绝并清理 pending
            let gate_timeout = ChannelApprovalGate {
                pending: Arc::clone(&svc.pending_approvals),
                cancel: CancellationToken::new(),
                timeout: Duration::from_millis(30),
            };
            let decision = gate_timeout
                .request_approval(ApprovalRequest {
                    approval_id: "ap-timeout".to_string(),
                    tool_name: "run_python_analysis".to_string(),
                    reason: "test timeout".to_string(),
                    preview_args: serde_json::json!({}),
                })
                .await;
            assert_eq!(decision, ApprovalDecision::Deny);
            assert!(svc.pending_approvals.lock().unwrap().is_empty());

            // 2. 取消自动拒绝并清理 pending
            let cancel = CancellationToken::new();
            let gate_cancel = ChannelApprovalGate {
                pending: Arc::clone(&svc.pending_approvals),
                cancel: cancel.clone(),
                timeout: Duration::from_secs(30),
            };
            let cancel_trigger = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                cancel.cancel();
            });
            let decision = gate_cancel
                .request_approval(ApprovalRequest {
                    approval_id: "ap-cancel".to_string(),
                    tool_name: "update_watchlist".to_string(),
                    reason: "test cancel".to_string(),
                    preview_args: serde_json::json!({}),
                })
                .await;
            let _ = cancel_trigger.await;
            assert_eq!(decision, ApprovalDecision::Deny);
            assert!(svc.pending_approvals.lock().unwrap().is_empty());

            // 3. 显式批准正常放行
            let gate_ok = ChannelApprovalGate {
                pending: Arc::clone(&svc.pending_approvals),
                cancel: CancellationToken::new(),
                timeout: Duration::from_secs(5),
            };
            let svc_clone = Arc::clone(&svc);
            let resolver = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                svc_clone.resolve_approval("ap-ok", ApprovalDecision::Approve);
            });
            let decision = gate_ok
                .request_approval(ApprovalRequest {
                    approval_id: "ap-ok".to_string(),
                    tool_name: "run_python_analysis".to_string(),
                    reason: "test approve".to_string(),
                    preview_args: serde_json::json!({}),
                })
                .await;
            let _ = resolver.await;
            assert_eq!(decision, ApprovalDecision::Approve);
            assert!(svc.pending_approvals.lock().unwrap().is_empty());
        });

        drop(rt);
        drop(svc);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn import_workspace_files_detects_graph_dedups_and_rejects_binary() {
        let tmp = test_temp_dir("import-files");
        let svc = AppServices::for_test(tmp.clone()).unwrap();
        let rt = Arc::clone(&svc.runtime);

        let src_dir = tmp.join("src_inputs");
        std::fs::create_dir_all(&src_dir).unwrap();

        let graph_file = src_dir.join("graph.json");
        std::fs::write(
            &graph_file,
            r#"{"schema_version":"nb_alpha.industry_chain.graph.v2","title":"AIDC 产业链研究","nodes":[{"node_id":"n1"}],"edges":[{"edge_id":"e1"}]}"#,
        )
        .unwrap();

        let bin_file = src_dir.join("binary.dat");
        std::fs::write(&bin_file, [0u8, 159, 146, 150, 0]).unwrap();

        rt.block_on(async {
            let res1 = svc
                .import_workspace_files(vec![graph_file.clone(), bin_file.clone(), src_dir.clone()])
                .await;
            assert_eq!(res1.imported.len(), 1);
            assert_eq!(res1.skipped.len(), 2);
            assert_eq!(
                res1.imported[0].schema_hint.as_deref(),
                Some("nb_alpha.industry_chain.graph.v2")
            );
            assert!(res1.imported[0].summary.contains("1 节点 / 1 边"));

            let stored_copy = PathBuf::from(&res1.imported[0].stored_path);
            assert!(stored_copy.exists());

            // 相同内容重复导入自动去重并保留原 ID
            let res2 = svc.import_workspace_files(vec![graph_file.clone()]).await;
            assert_eq!(res2.imported.len(), 1);
            assert_eq!(res2.imported[0].id, res1.imported[0].id);
            assert_eq!(svc.list_workspace_files().await.len(), 1);

            // 删除记录同时清理磁盘副本
            assert!(
                svc.remove_workspace_file(&res1.imported[0].id)
                    .await
                    .unwrap()
            );
            assert!(!stored_copy.exists());
            assert!(svc.list_workspace_files().await.is_empty());
        });

        drop(rt);
        drop(svc);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn model_task_assignments_and_capabilities_persist_and_route_accurately() {
        let tmp = test_temp_dir("task-routing");
        let svc = AppServices::for_test(tmp.clone()).unwrap();
        let rt = Arc::clone(&svc.runtime);

        rt.block_on(async {
            svc.upsert_llm_profile(UpsertLlmProfileInput {
                id: Some("gw".to_string()),
                kind: LlmProviderKind::CustomOpenAi,
                display_name: "Test GW".to_string(),
                base_url: Some("https://example.com/v1".to_string()),
                default_model: "deepseek-flash".to_string(),
                models: vec!["deepseek-flash".to_string(), "qwen4".to_string()],
                api_key: Some("sk-test-routing-0000".to_string()),
                set_as_primary: true,
                set_as_fast: false,
                fast_model: None,
            })
            .await
            .unwrap();

            // 1. 更新单模型能力标签并确认写入 SQLite 后可回读
            let caps = ModelCapabilityConfig {
                text_generation: true,
                streaming: true,
                tool_calling: false,
                fast_tasks: true,
                note: "高速轻量".to_string(),
            };
            let updated_prof = svc
                .update_model_capabilities("gw", "qwen4", caps.clone())
                .await
                .unwrap();
            assert_eq!(updated_prof.model_capabilities.get("qwen4"), Some(&caps));

            // 2. 分别给主力对话与标题生成指定不同模型，验证路由独立生效
            svc.assign_task_model(ModelTaskKind::ResearchChat, "gw", "deepseek-flash")
                .await
                .unwrap();
            svc.assign_task_model(ModelTaskKind::SessionTitle, "gw", "qwen4")
                .await
                .unwrap();
            assert_eq!(
                svc.load_llm_config_for_task(ModelTaskKind::ResearchChat)
                    .await
                    .model,
                "deepseek-flash"
            );
            assert_eq!(
                svc.load_llm_config_for_task(ModelTaskKind::SessionTitle)
                    .await
                    .model,
                "qwen4"
            );

            // 3. 确认持久化 JSON 文件存在且可反序列化
            let saved_raw = std::fs::read_to_string(&svc.model_tasks_config_path).unwrap();
            let parsed: ModelTaskAssignments = serde_json::from_str(&saved_raw).unwrap();
            assert_eq!(
                parsed
                    .bindings
                    .get(&ModelTaskKind::SessionTitle)
                    .map(|b| b.model.as_str()),
                Some("qwen4")
            );

            // 4. 清除单任务绑定后回退到默认角色
            svc.clear_task_model(ModelTaskKind::SessionTitle)
                .await
                .unwrap();
            assert_eq!(
                svc.load_llm_config_for_task(ModelTaskKind::SessionTitle)
                    .await
                    .model,
                "deepseek-flash"
            );

            // 5. 一键应用到全部 5 个轻量分工
            let all_light = svc
                .apply_model_to_all_lightweight_tasks("gw", "qwen4")
                .await
                .unwrap();
            for task in ModelTaskKind::ALL {
                if task.is_lightweight() {
                    assert_eq!(
                        all_light.bindings.get(&task).map(|b| b.model.as_str()),
                        Some("qwen4")
                    );
                    assert_eq!(svc.load_llm_config_for_task(task).await.model, "qwen4");
                }
            }

            // 6. set_primary_llm_model 应同步更新已存在的 ResearchChat 绑定
            svc.set_primary_llm_model("gw", "qwen4").await.unwrap();
            assert_eq!(
                svc.load_llm_config_for_task(ModelTaskKind::ResearchChat)
                    .await
                    .model,
                "qwen4"
            );

            // 7. 重新保存 profile 时不得冲掉已有 model_capabilities
            let after_save = svc
                .upsert_llm_profile(UpsertLlmProfileInput {
                    id: Some("gw".to_string()),
                    kind: LlmProviderKind::CustomOpenAi,
                    display_name: "Test GW Updated".to_string(),
                    base_url: Some("https://example.com/v1".to_string()),
                    default_model: "deepseek-flash".to_string(),
                    models: vec!["deepseek-flash".to_string(), "qwen4".to_string()],
                    api_key: None,
                    set_as_primary: true,
                    set_as_fast: true,
                    fast_model: Some("qwen4".to_string()),
                })
                .await
                .unwrap();
            assert_eq!(after_save.model_capabilities.get("qwen4"), Some(&caps));
        });

        drop(rt);
        drop(svc);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn groups_artifacts_into_report_bundles_and_ungrouped_raw_items() {
        let mk = |id: &str,
                  kind: &str,
                  sym: Option<&str>,
                  sess: Option<&str>,
                  thread: Option<&str>,
                  report_id: Option<&str>,
                  ts: &str| ArtifactRecord {
            id: id.to_string(),
            session_id: sess.map(ToString::to_string),
            symbol: sym.map(ToString::to_string),
            kind: kind.to_string(),
            title: id.to_string(),
            content_json: "{}".to_string(),
            markdown_body: None,
            created_at: ts.to_string(),
            updated_at: ts.to_string(),
            report_id: report_id.map(ToString::to_string),
            thread_id: thread.map(ToString::to_string),
        };

        let items = vec![
            // 显式 report_id 绑定 + 跨轮 thread_id 绑定
            mk("rep-1", "research_report", Some("600036.SS"), Some("s2"), Some("t1"), None, "2026-12-26T10:05:00Z"),
            mk("ds-explicit", "dataset_ref", Some("600036.SS"), Some("s0"), None, Some("rep-1"), "2026-12-26T10:00:00Z"),
            mk("dcf-thread", "valuation_model", Some("600036.SS"), Some("s1"), Some("t1"), None, "2026-12-26T10:02:00Z"),
            // 历史老数据：同 session_id 自动归属
            mk("rep-old", "research_report", Some("AAPL"), Some("s-old"), None, None, "2026-12-25T10:05:00Z"),
            mk("ds-old", "dataset_ref", Some("AAPL"), Some("s-old"), None, None, "2026-12-25T10:01:00Z"),
            // 无 research_report 但有 quant_analysis 的会话组：提升为独立报告包
            mk("q-1", "quant_analysis", Some("NVDA"), Some("s-q"), None, None, "2026-12-24T10:05:00Z"),
            mk("ds-q", "dataset_ref", Some("NVDA"), Some("s-q"), None, None, "2026-12-24T10:01:00Z"),
            // 纯零散过程数据：进入 ungrouped
            mk("ds-raw", "dataset_ref", Some("MSFT"), Some("s-raw"), None, None, "2026-12-23T10:00:00Z"),
            mk("chart-raw", "chart_spec", Some("MSFT"), Some("s-raw"), None, None, "2026-12-23T10:01:00Z"),
        ];

        let mut counts = HashMap::new();
        counts.insert("rep-1".to_string(), 3);
        counts.insert("ds-explicit".to_string(), 1);
        counts.insert("dcf-thread".to_string(), 2);
        counts.insert("q-1".to_string(), 4);
        counts.insert("ds-q".to_string(), 1);

        let (bundles, ungrouped) = group_artifacts_into_reports(items, &counts);
        assert_eq!(bundles.len(), 3);
        assert_eq!(bundles[0].primary.id, "rep-1");
        assert_eq!(bundles[0].supporting.len(), 2);
        assert_eq!(bundles[0].supporting[0].id, "ds-explicit");
        assert_eq!(bundles[0].supporting[1].id, "dcf-thread");
        assert_eq!(bundles[0].evidence_count, 6);

        assert_eq!(bundles[1].primary.id, "rep-old");
        assert_eq!(bundles[1].supporting.len(), 1);
        assert_eq!(bundles[1].supporting[0].id, "ds-old");

        assert_eq!(bundles[2].primary.id, "q-1");
        assert_eq!(bundles[2].supporting.len(), 1);
        assert_eq!(bundles[2].supporting[0].id, "ds-q");
        assert_eq!(bundles[2].evidence_count, 5);

        assert_eq!(ungrouped.len(), 2);
        assert_eq!(ungrouped[0].id, "chart-raw");
        assert_eq!(ungrouped[1].id, "ds-raw");
    }
}
