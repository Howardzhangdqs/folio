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
    MockAgentBackend, RigBackend, SkillsRegistry, ToolOutputStore, WorkspaceCommand,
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
    ArtifactDao, ArtifactRecord, CacheDao, DEFAULT_WATCHLIST_ID, EvidenceRefRecord,
    MarketCacheStats, ProviderCategory, ProviderConfigRecord, ProviderDao, StoragePool,
    WatchlistDao, WatchlistItemRecord, now_iso8601,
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
    pub db_path: PathBuf,
    sandbox_config_path: PathBuf,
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

        // 清理已过期行情缓存并确保默认自选股与演示标的存在
        let _ = runtime.block_on(CacheDao::new(&storage).purge_expired());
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
            db_path,
            sandbox_config_path,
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

    pub async fn load_artifact_detail(
        &self,
        artifact_id: &str,
    ) -> Option<(ArtifactRecord, Vec<EvidenceRefRecord>)> {
        let dao = ArtifactDao::new(&self.storage);
        let art = dao.get(artifact_id).await.ok().flatten()?;
        let evs = dao.list_evidence(artifact_id).await.unwrap_or_default();
        Some((art, evs))
    }

    pub async fn load_active_llm_config(&self) -> LlmProviderConfig {
        let dao = ProviderDao::new(&self.storage);
        if let Ok(Some(rec)) = dao.get_default(ProviderCategory::Llm).await {
            return LlmProviderConfig {
                id: rec.id,
                kind: LlmProviderKind::parse(&rec.provider_kind),
                display_name: rec.display_name,
                base_url: rec.base_url,
                model: rec.default_model.unwrap_or_else(|| "gpt-4.1".to_string()),
                credential_ref: CredentialRef::parse(&rec.credential_ref)
                    .unwrap_or_else(|_| CredentialRef::llm_provider("default").unwrap()),
                anthropic_version: None,
            };
        }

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

    pub async fn save_llm_provider(
        &self,
        kind: LlmProviderKind,
        model: String,
        base_url: Option<String>,
        api_key_opt: Option<String>,
    ) -> Result<LlmProviderConfig, String> {
        let id = format!("llm-{}", kind.as_str());
        let cred_ref = CredentialRef::llm_provider(&id).map_err(|e| e.to_string())?;
        if let Some(raw_key) = api_key_opt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let secret = SecretString::new(raw_key.to_owned().into_boxed_str());
            self.credentials
                .set_secret(&cred_ref, &secret)
                .map_err(|e| e.to_string())?;
        }

        let now = now_iso8601();
        let clean_base = base_url
            .map(|b| b.trim().to_string())
            .filter(|b| !b.is_empty());

        let record = ProviderConfigRecord {
            id: id.clone(),
            category: ProviderCategory::Llm.as_str().to_string(),
            provider_kind: kind.as_str().to_string(),
            display_name: kind.display_name().to_string(),
            base_url: clean_base.clone(),
            default_model: Some(model.trim().to_string()),
            credential_ref: cred_ref.as_str().to_string(),
            capabilities_json: None,
            is_enabled: 1,
            is_default: 1,
            created_at: now.clone(),
            updated_at: now,
        };
        ProviderDao::new(&self.storage)
            .upsert(&record)
            .await
            .map_err(|e| e.to_string())?;

        Ok(LlmProviderConfig {
            id,
            kind,
            display_name: kind.display_name().to_string(),
            base_url: clean_base,
            model: model.trim().to_string(),
            credential_ref: cred_ref,
            anthropic_version: None,
        })
    }

    pub async fn test_llm_connection(
        &self,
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
                tool_calling_detail: "All 23 typed tools verified offline".to_string(),
            };
        }

        let id = format!("llm-{}", kind.as_str());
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
