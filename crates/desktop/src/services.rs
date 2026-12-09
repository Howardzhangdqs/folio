use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use secrecy::SecretString;
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use folio_agent::{
    AgentBackend, AgentEvent, AgentOutcome, AgentRuntime, ApprovalDecision, ApprovalRequest,
    BudgetPolicy, ConnectionTestReport, KernelPromptContext, LlmProviderConfig, LlmProviderKind,
    LlmProviderProfile, LlmProviderProfileMeta, MockAgentBackend, ModelRole, RigBackend,
    SkillsRegistry, ToolOutputStore, WatchlistScanInputItem, WorkspaceCommand,
    audit_artifact_evidences_batch, audit_evidence_record, explain_evidence_item,
    explain_financial_cell, fetch_remote_models, generate_session_title, scan_watchlist_movers,
    test_provider_connection, tools::ApprovalGate,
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
    SessionDao, SessionRecord, StoragePool, WatchlistDao, WatchlistItemRecord, now_iso8601,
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
    agent_budget: Mutex<BudgetPolicy>,
    pending_approvals: Arc<Mutex<HashMap<String, oneshot::Sender<ApprovalDecision>>>>,
}

struct ChannelApprovalGate {
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<ApprovalDecision>>>>,
    cancel: CancellationToken,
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
            _ = self.cancel.cancelled() => {
                if let Ok(mut guard) = self.pending.lock() {
                    guard.remove(&req.approval_id);
                }
                ApprovalDecision::Deny
            }
        }
    }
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
            agent_budget: Mutex::new(agent_budget),
            pending_approvals: Arc::new(Mutex::new(HashMap::new())),
        }))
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
        let sym = Symbol::new(symbol);
        let prof = self
            .finance
            .company_profile(&sym, CancellationToken::new())
            .await
            .ok();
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

    pub async fn load_recent_artifacts(&self) -> Vec<ArtifactRecord> {
        ArtifactDao::new(&self.storage)
            .list_recent(40)
            .await
            .unwrap_or_default()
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
            });
        }
        out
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

    pub async fn explain_artifact_evidence(
        &self,
        artifact_id: &str,
        evidence_id: &str,
        force_refresh: bool,
    ) -> Result<EvidenceExplanationRecord, String> {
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

        let cfg = self.load_fast_llm_config().await;
        let secret = self.resolve_secret_for_config(&cfg);
        let draft = explain_evidence_item(&cfg, secret.as_ref(), &ev, &art.title)
            .await
            .map_err(|e| e.to_string())?;

        let record = EvidenceExplanationRecord {
            evidence_id: draft.evidence_id,
            artifact_id: artifact_id.to_string(),
            verification_status: draft.verification_status.as_str().to_string(),
            verification_note: Some(draft.verification_note),
            explanation_markdown: draft.explanation_markdown,
            model_id: draft.model_id,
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
            return Ok(Vec::new());
        }

        let cfg = self.load_fast_llm_config().await;
        let secret = self.resolve_secret_for_config(&cfg);
        let drafts = audit_artifact_evidences_batch(&cfg, secret.as_ref(), &evs, &art.title).await;

        let mut saved = Vec::new();
        for res in drafts {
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
                    dao.upsert_evidence_explanation(&rec)
                        .await
                        .map_err(|e| e.to_string())?;
                    saved.push(rec);
                }
                Err(err) => return Err(err.to_string()),
            }
        }
        Ok(saved)
    }

    pub async fn quick_explain_financial_cell(
        &self,
        symbol: &str,
        metric: &str,
        period: &str,
        value: &str,
        history_summary: &str,
    ) -> Result<FastInsightRecord, String> {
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

        let cfg = self.load_fast_llm_config().await;
        let secret = self.resolve_secret_for_config(&cfg);
        let (summary, sentiment) = explain_financial_cell(
            &cfg,
            secret.as_ref(),
            symbol,
            metric,
            period,
            value,
            history_summary,
        )
        .await
        .map_err(|e| e.to_string())?;

        insight_dao
            .upsert(NewFastInsight {
                cache_key: &cache_key,
                task_kind: "financial_cell",
                symbol: Some(symbol),
                summary_text: &summary,
                sentiment: sentiment.as_deref(),
                model_id: &cfg.model,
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
        let items = self.load_watchlist().await;
        if items.is_empty() {
            return Err("自选股列表为空，请先添加标的".to_string());
        }

        let sem = Arc::new(tokio::sync::Semaphore::new(6));
        let mut join_set = tokio::task::JoinSet::new();
        for (idx, item) in items.into_iter().take(20).enumerate() {
            let finance = Arc::clone(&self.finance);
            let permit_sem = Arc::clone(&sem);
            join_set.spawn(async move {
                let _permit = permit_sem.acquire_owned().await.ok();
                let sym = Symbol::new(&item.symbol);
                let (quote_res, news_res) = tokio::join!(
                    finance.quote(&sym, CancellationToken::new()),
                    finance.stock_news(&sym, 3, CancellationToken::new())
                );
                (idx, item, sym, quote_res.ok(), news_res.unwrap_or_default())
            });
        }

        let mut fetched = Vec::new();
        while let Some(res) = join_set.join_next().await {
            if let Ok(row) = res {
                fetched.push(row);
            }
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
        let cfg = self.load_fast_llm_config().await;
        let secret = self.resolve_secret_for_config(&cfg);
        let notes = scan_watchlist_movers(&cfg, secret.as_ref(), scan_inputs).await;

        let insight_dao = FastInsightDao::new(&self.storage);
        let now = now_iso8601();
        let mut out_notes = Vec::new();
        let mut structured_items = Vec::new();
        let mut md = format!(
            "# 自选股快速巡检简报\n\n> 生成模型: `{}` · 扫描标的: {} 只 · 时间: {}\n\n| 标的 | 最新价 | 涨跌幅 | 信号 | 一句话驱动归因 |\n|---|---:|---:|---|---|\n",
            cfg.model,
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
                "model": cfg.model,
                "count": out_notes.len(),
                "generated_at": now.chars().take(19).collect::<String>(),
                "items": structured_items,
            })
            .to_string(),
            markdown_body: Some(md),
            created_at: now.clone(),
            updated_at: now,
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
        let cfg = self.load_fast_llm_config().await;
        let secret = self.resolve_secret_for_config(&cfg);
        let title = generate_session_title(&cfg, secret.as_ref(), first_prompt, symbol).await;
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
            .validate_key_and_probe(CancellationToken::new())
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
        let provider = self.load_active_llm_config().await;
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

        let gate: Arc<dyn ApprovalGate> = Arc::new(ChannelApprovalGate {
            pending: Arc::clone(&self.pending_approvals),
            cancel: cancel.clone(),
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
                budget,
                event_tx,
                cancel,
            )
            .await
            .map_err(|e| e.to_string());

        // 若旧释放提示已在本次对话发送给 Agent，且期间未触发新的内核释放事件，则清除旧挂起标志
        if let Some(consumed) = pending_release
            && let Some(latest) = self.sandbox.peek_pending_release_notice(&conversation_id)
            && latest == consumed
        {
            self.sandbox.clear_pending_release_notice(&conversation_id);
        }

        out
    }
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
            data_dir: temp_dir,
            db_path,
            agent_budget: Mutex::new(BudgetPolicy::default()),
            pending_approvals: Arc::new(Mutex::new(HashMap::new())),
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
}
