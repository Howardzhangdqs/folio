use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use chrono::{Datelike, Duration as ChronoDuration, NaiveDate, Timelike, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex as AsyncMutex, Notify};
use tokio_util::sync::CancellationToken;

use folio_finance::{
    AnalystEstimateRow, BalanceSheetRow, Candle, CandleInterval, CashFlowRow, CompanyProfile,
    DataError, EarningsTranscript, FinancialDataProvider, FinancialRatiosRow, FinancialStatements,
    HistoricalPriceRequest, IncomeStatementRow, KeyMetricsRow, Quote, RevenueSegmentItem,
    ScreenerFilter, ScreenerResult, StatementRequest, StockNewsItem, Symbol, SymbolSearchHit,
};
use folio_storage::{CacheDao, MarketCacheStats, StoragePool, parse_iso8601};

/// 实时报价缓存时长：60 秒。
pub const TTL_QUOTE_SECS: i64 = 60;
/// 公司档案缓存时长：7 天。
pub const TTL_PROFILE_SECS: i64 = 7 * 24 * 3600;
/// 财报与基本面指标缓存时长：24 小时。
pub const TTL_STATEMENTS_SECS: i64 = 24 * 3600;
/// 标的搜索缓存时长：6 小时。
pub const TTL_SEARCH_SECS: i64 = 6 * 3600;
/// 选股器筛选结果缓存时长：30 分钟。
pub const TTL_SCREENER_SECS: i64 = 30 * 60;
/// 分析师一致性预期缓存时长：12 小时。
pub const TTL_ANALYST_ESTIMATES_SECS: i64 = 12 * 3600;
/// 个股新闻缓存时长：15 分钟。
pub const TTL_STOCK_NEWS_SECS: i64 = 15 * 60;
/// 营收分部拆解缓存时长：7 天。
pub const TTL_REVENUE_SEG_SECS: i64 = 7 * 24 * 3600;
/// 业绩会纪要缓存时长：30 天。
pub const TTL_TRANSCRIPT_SECS: i64 = 30 * 24 * 3600;

/// 静态历史区间（指定了 `to`）缓存时长：24 小时。
pub const TTL_HISTORICAL_RANGE_SECS: i64 = 24 * 3600;
/// 日线 K 线底座持久化时长：30 天（配合增量拉取仅更新末尾）。
pub const TTL_CANDLES_DAILY_PERSIST_SECS: i64 = 30 * 24 * 3600;
/// 5 分钟 K 线底座持久化时长：7 天。
pub const TTL_CANDLES_5MIN_PERSIST_SECS: i64 = 7 * 24 * 3600;

/// 非强制同步时，日线增量拉取最短防抖间隔（秒）。
pub const DEBOUNCE_CANDLES_DAILY_SECS: i64 = 15;
/// 非强制同步时，5 分钟线增量拉取最短防抖间隔（秒）。
pub const DEBOUNCE_CANDLES_5MIN_SECS: i64 = 30;

/// 本地底座最多保留的日线 / 5 分钟线柱数。
const MAX_CACHED_DAILY_BARS: usize = 1500;
const MAX_CACHED_5MIN_BARS: usize = 1000;
const MAX_L1_ENTRIES: usize = 512;

#[derive(Debug, Clone)]
struct L1Entry {
    payload_json: String,
    expires_at: Instant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedCandleSeries {
    candles: Vec<Candle>,
    synced_at: String,
    covered_from: Option<String>,
}

/// 同步安全的 singleflight 占位符，确保任务退出（成功/失败/取消/panic）时必然唤醒等待者。
struct InflightGuard {
    key: String,
    notify: Arc<Notify>,
    map: Arc<StdMutex<HashMap<String, Arc<Notify>>>>,
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.map.lock()
            && let Some(cur) = guard.get(&self.key)
            && Arc::ptr_eq(cur, &self.notify)
        {
            guard.remove(&self.key);
        }
        self.notify.notify_waiters();
    }
}

/// 金融行情与基本面数据的 L1 内存 + L2 SQLite 二级缓存与 K 线增量更新协调器。
pub struct MarketDataCache {
    storage: StoragePool,
    l1: AsyncMutex<HashMap<String, L1Entry>>,
    inflight: Arc<StdMutex<HashMap<String, Arc<Notify>>>>,
}

impl MarketDataCache {
    pub fn new(storage: StoragePool) -> Self {
        Self {
            storage,
            l1: AsyncMutex::new(HashMap::new()),
            inflight: Arc::new(StdMutex::new(HashMap::new())),
        }
    }

    pub async fn clear_all(&self) -> Result<u64, String> {
        {
            let mut l1 = self.l1.lock().await;
            l1.clear();
        }
        CacheDao::new(&self.storage)
            .clear_all()
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn stats(&self) -> MarketCacheStats {
        CacheDao::new(&self.storage)
            .stats()
            .await
            .unwrap_or_default()
    }

    async fn read_l1<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let mut l1 = self.l1.lock().await;
        if let Some(entry) = l1.get(key) {
            if entry.expires_at > Instant::now()
                && let Ok(val) = serde_json::from_str::<T>(&entry.payload_json)
            {
                return Some(val);
            }
            l1.remove(key);
        }
        None
    }

    async fn write_l1(&self, key: &str, payload_json: String, ttl_secs: i64) {
        if ttl_secs <= 0 {
            return;
        }
        let mut l1 = self.l1.lock().await;
        let now = Instant::now();
        if l1.len() >= MAX_L1_ENTRIES {
            l1.retain(|_, entry| entry.expires_at > now);
            if l1.len() >= MAX_L1_ENTRIES {
                l1.clear();
            }
        }
        l1.insert(
            key.to_string(),
            L1Entry {
                payload_json,
                expires_at: now + Duration::from_secs(ttl_secs as u64),
            },
        );
    }

    async fn read_l1_or_l2<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        if let Some(val) = self.read_l1::<T>(key).await {
            return Some(val);
        }
        let rec = CacheDao::new(&self.storage)
            .get_fresh(key)
            .await
            .ok()
            .flatten()?;
        let val = serde_json::from_str::<T>(&rec.payload_json).ok()?;
        if let Some(exp) = parse_iso8601(&rec.expires_at) {
            let rem_secs = (exp - Utc::now()).num_seconds();
            if rem_secs > 0 {
                self.write_l1(key, rec.payload_json, rem_secs).await;
            }
        }
        Some(val)
    }

    async fn write_l1_and_l2<T: Serialize>(
        &self,
        key: &str,
        endpoint: &str,
        symbol: Option<&str>,
        value: &T,
        ttl_secs: i64,
    ) {
        if ttl_secs <= 0 {
            return;
        }
        let Ok(json) = serde_json::to_string(value) else {
            return;
        };
        self.write_l1(key, json.clone(), ttl_secs).await;
        let _ = CacheDao::new(&self.storage)
            .put(
                key,
                endpoint,
                symbol,
                &json,
                ChronoDuration::seconds(ttl_secs),
            )
            .await;
    }

    /// 尝试抢占 singleflight leader 权；若已有并发请求且无需强制跳过，则等待通知后再重试。
    fn try_acquire_inflight(&self, key: &str) -> Result<InflightGuard, Arc<Notify>> {
        let mut map = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = map.get(key) {
            return Err(Arc::clone(existing));
        }
        let notify = Arc::new(Notify::new());
        map.insert(key.to_string(), Arc::clone(&notify));
        Ok(InflightGuard {
            key: key.to_string(),
            notify,
            map: Arc::clone(&self.inflight),
        })
    }

    async fn wait_inflight(
        notify: Arc<Notify>,
        cancel: &CancellationToken,
    ) -> Result<(), DataError> {
        tokio::select! {
            _ = cancel.cancelled() => Err(DataError::Cancelled),
            _ = notify.notified() => Ok(()),
        }
    }

    /// 通用二级缓存 + singleflight 读取器。
    #[allow(clippy::too_many_arguments)]
    pub async fn get_or_fetch<T, F, Fut>(
        &self,
        cache_key: &str,
        endpoint: &str,
        symbol: Option<&str>,
        ttl_secs: i64,
        force_refresh: bool,
        cancel: &CancellationToken,
        mut fetcher: F,
    ) -> Result<T, DataError>
    where
        T: Serialize + DeserializeOwned + Send + Sync,
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, DataError>>,
    {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }

        if !force_refresh && let Some(cached) = self.read_l1_or_l2::<T>(cache_key).await {
            return Ok(cached);
        }

        let _guard = if force_refresh {
            // 强制刷新时尝试注册 leader（若当前没有其它请求），避免并发穿透。
            self.try_acquire_inflight(cache_key).ok()
        } else {
            loop {
                match self.try_acquire_inflight(cache_key) {
                    Ok(guard) => break Some(guard),
                    Err(notify) => {
                        Self::wait_inflight(notify, cancel).await?;
                        if let Some(cached) = self.read_l1::<T>(cache_key).await {
                            return Ok(cached);
                        }
                    }
                }
            }
        };

        // 抢占 leader 后再次核对 L1，防止刚在上一步等待切换期间写入完成。
        if !force_refresh && let Some(cached) = self.read_l1::<T>(cache_key).await {
            return Ok(cached);
        }

        let value = fetcher().await?;
        self.write_l1_and_l2(cache_key, endpoint, symbol, &value, ttl_secs)
            .await;
        Ok(value)
    }

    pub async fn quote(
        &self,
        provider: &dyn FinancialDataProvider,
        symbol: &Symbol,
        force_refresh: bool,
        cancel: CancellationToken,
    ) -> Result<Quote, DataError> {
        let sym_upper = symbol.as_str().to_uppercase();
        let key = format!("fmp:v1:quote:{sym_upper}");
        self.get_or_fetch(
            &key,
            "quote",
            Some(&sym_upper),
            TTL_QUOTE_SECS,
            force_refresh,
            &cancel,
            || provider.quote(symbol, cancel.clone()),
        )
        .await
    }

    pub async fn company_profile(
        &self,
        provider: &dyn FinancialDataProvider,
        symbol: &Symbol,
        cancel: CancellationToken,
    ) -> Result<CompanyProfile, DataError> {
        let sym_upper = symbol.as_str().to_uppercase();
        let key = format!("fmp:v1:profile:{sym_upper}");
        self.get_or_fetch(
            &key,
            "profile",
            Some(&sym_upper),
            TTL_PROFILE_SECS,
            false,
            &cancel,
            || provider.company_profile(symbol, cancel.clone()),
        )
        .await
    }

    pub async fn search(
        &self,
        provider: &dyn FinancialDataProvider,
        query: &str,
        cancel: CancellationToken,
    ) -> Result<Vec<SymbolSearchHit>, DataError> {
        let norm = query.trim().to_uppercase();
        let key = format!("fmp:v1:search:{norm}");
        self.get_or_fetch(
            &key,
            "search",
            None,
            TTL_SEARCH_SECS,
            false,
            &cancel,
            || provider.search(query, cancel.clone()),
        )
        .await
    }

    pub async fn income_statements(
        &self,
        provider: &dyn FinancialDataProvider,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<IncomeStatementRow>, DataError> {
        let sym_upper = request.symbol.as_str().to_uppercase();
        let key = format!(
            "fmp:v1:income:{sym_upper}:{}:{}",
            request.period.as_fmp_query(),
            request.limit.max(1)
        );
        self.get_or_fetch(
            &key,
            "income-statement",
            Some(&sym_upper),
            TTL_STATEMENTS_SECS,
            false,
            &cancel,
            || provider.income_statements(request.clone(), cancel.clone()),
        )
        .await
    }

    pub async fn balance_sheets(
        &self,
        provider: &dyn FinancialDataProvider,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<BalanceSheetRow>, DataError> {
        let sym_upper = request.symbol.as_str().to_uppercase();
        let key = format!(
            "fmp:v1:balance:{sym_upper}:{}:{}",
            request.period.as_fmp_query(),
            request.limit.max(1)
        );
        self.get_or_fetch(
            &key,
            "balance-sheet-statement",
            Some(&sym_upper),
            TTL_STATEMENTS_SECS,
            false,
            &cancel,
            || provider.balance_sheets(request.clone(), cancel.clone()),
        )
        .await
    }

    pub async fn cash_flows(
        &self,
        provider: &dyn FinancialDataProvider,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<CashFlowRow>, DataError> {
        let sym_upper = request.symbol.as_str().to_uppercase();
        let key = format!(
            "fmp:v1:cashflow:{sym_upper}:{}:{}",
            request.period.as_fmp_query(),
            request.limit.max(1)
        );
        self.get_or_fetch(
            &key,
            "cash-flow-statement",
            Some(&sym_upper),
            TTL_STATEMENTS_SECS,
            false,
            &cancel,
            || provider.cash_flows(request.clone(), cancel.clone()),
        )
        .await
    }

    pub async fn key_metrics(
        &self,
        provider: &dyn FinancialDataProvider,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<KeyMetricsRow>, DataError> {
        let sym_upper = request.symbol.as_str().to_uppercase();
        let key = format!(
            "fmp:v1:metrics:{sym_upper}:{}:{}",
            request.period.as_fmp_query(),
            request.limit.max(1)
        );
        self.get_or_fetch(
            &key,
            "key-metrics",
            Some(&sym_upper),
            TTL_STATEMENTS_SECS,
            false,
            &cancel,
            || provider.key_metrics(request.clone(), cancel.clone()),
        )
        .await
    }

    pub async fn financial_ratios(
        &self,
        provider: &dyn FinancialDataProvider,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<FinancialRatiosRow>, DataError> {
        let sym_upper = request.symbol.as_str().to_uppercase();
        let key = format!(
            "fmp:v1:ratios:{sym_upper}:{}:{}",
            request.period.as_fmp_query(),
            request.limit.max(1)
        );
        self.get_or_fetch(
            &key,
            "ratios",
            Some(&sym_upper),
            TTL_STATEMENTS_SECS,
            false,
            &cancel,
            || provider.financial_ratios(request.clone(), cancel.clone()),
        )
        .await
    }

    pub async fn financial_statements(
        &self,
        provider: &dyn FinancialDataProvider,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<FinancialStatements, DataError> {
        let sym_upper = request.symbol.as_str().to_uppercase();
        let key = format!(
            "fmp:v1:statements:{sym_upper}:{}:{}",
            request.period.as_fmp_query(),
            request.limit.max(1)
        );
        self.get_or_fetch(
            &key,
            "financial-statements",
            Some(&sym_upper),
            TTL_STATEMENTS_SECS,
            false,
            &cancel,
            || provider.financial_statements(request.clone(), cancel.clone()),
        )
        .await
    }

    pub async fn screen_stocks(
        &self,
        provider: &dyn FinancialDataProvider,
        filter: ScreenerFilter,
        cancel: CancellationToken,
    ) -> Result<Vec<ScreenerResult>, DataError> {
        let key = format!(
            "fmp:v1:screener:{}:{}:{:?}:{:?}:{:?}:{:?}",
            filter.sector.as_deref().unwrap_or(""),
            filter.exchange.as_deref().unwrap_or(""),
            filter.market_cap_more_than,
            filter.market_cap_lower_than,
            filter.beta_lower_than,
            filter.limit,
        );
        self.get_or_fetch(
            &key,
            "company-screener",
            None,
            TTL_SCREENER_SECS,
            false,
            &cancel,
            || provider.screen_stocks(filter.clone(), cancel.clone()),
        )
        .await
    }

    pub async fn analyst_estimates(
        &self,
        provider: &dyn FinancialDataProvider,
        symbol: &Symbol,
        limit: usize,
        cancel: CancellationToken,
    ) -> Result<Vec<AnalystEstimateRow>, DataError> {
        let sym_upper = symbol.as_str().to_uppercase();
        let key = format!("fmp:v1:estimates:{sym_upper}:{limit}");
        self.get_or_fetch(
            &key,
            "analyst-estimates",
            Some(&sym_upper),
            TTL_ANALYST_ESTIMATES_SECS,
            false,
            &cancel,
            || provider.analyst_estimates(symbol, limit, cancel.clone()),
        )
        .await
    }

    pub async fn stock_news(
        &self,
        provider: &dyn FinancialDataProvider,
        symbol: &Symbol,
        limit: usize,
        cancel: CancellationToken,
    ) -> Result<Vec<StockNewsItem>, DataError> {
        let sym_upper = symbol.as_str().to_uppercase();
        let key = format!("fmp:v1:news:{sym_upper}:{limit}");
        self.get_or_fetch(
            &key,
            "stock-news",
            Some(&sym_upper),
            TTL_STOCK_NEWS_SECS,
            false,
            &cancel,
            || provider.stock_news(symbol, limit, cancel.clone()),
        )
        .await
    }

    pub async fn revenue_segmentation(
        &self,
        provider: &dyn FinancialDataProvider,
        symbol: &Symbol,
        cancel: CancellationToken,
    ) -> Result<Vec<RevenueSegmentItem>, DataError> {
        let sym_upper = symbol.as_str().to_uppercase();
        let key = format!("fmp:v1:revseg:{sym_upper}");
        self.get_or_fetch(
            &key,
            "revenue-product-segmentation",
            Some(&sym_upper),
            TTL_REVENUE_SEG_SECS,
            false,
            &cancel,
            || provider.revenue_segmentation(symbol, cancel.clone()),
        )
        .await
    }

    pub async fn earning_call_transcript(
        &self,
        provider: &dyn FinancialDataProvider,
        symbol: &Symbol,
        year: i32,
        quarter: i32,
        cancel: CancellationToken,
    ) -> Result<Option<EarningsTranscript>, DataError> {
        let sym_upper = symbol.as_str().to_uppercase();
        let key = format!("fmp:v1:transcript:{sym_upper}:{year}:Q{quarter}");
        self.get_or_fetch(
            &key,
            "earning-call-transcript",
            Some(&sym_upper),
            TTL_TRANSCRIPT_SECS,
            false,
            &cancel,
            || provider.earning_call_transcript(symbol, year, quarter, cancel.clone()),
        )
        .await
    }

    /// 获取历史 K 线并执行增量同步（当 `to` 未指定时，复用意已持久化底座只请求尾端增量）。
    pub async fn historical_prices_incremental(
        &self,
        provider: &dyn FinancialDataProvider,
        request: HistoricalPriceRequest,
        force: bool,
        cancel: CancellationToken,
    ) -> Result<Vec<Candle>, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }

        let sym_upper = request.symbol.as_str().to_uppercase();
        let interval_tag = match request.interval {
            CandleInterval::Daily => "daily",
            CandleInterval::FiveMin => "5min",
        };

        // 明确指定了截止日期的历史区间属于不可变历史查询，走普通二级缓存即可。
        if request.to.is_some() {
            let key = format!(
                "fmp:v1:candles_range:{interval_tag}:{sym_upper}:{}:{}:{:?}",
                request.from.as_deref().unwrap_or(""),
                request.to.as_deref().unwrap_or(""),
                request.limit
            );
            return self
                .get_or_fetch(
                    &key,
                    "historical-price-range",
                    Some(&sym_upper),
                    TTL_HISTORICAL_RANGE_SECS,
                    force,
                    &cancel,
                    || provider.historical_prices(request.clone(), cancel.clone()),
                )
                .await;
        }

        let base_key = format!("fmp:v1:candles:{interval_tag}:{sym_upper}");
        let (persist_ttl, debounce_secs, max_bars) = match request.interval {
            CandleInterval::Daily => (
                TTL_CANDLES_DAILY_PERSIST_SECS,
                DEBOUNCE_CANDLES_DAILY_SECS,
                MAX_CACHED_DAILY_BARS,
            ),
            CandleInterval::FiveMin => (
                TTL_CANDLES_5MIN_PERSIST_SECS,
                DEBOUNCE_CANDLES_5MIN_SECS,
                MAX_CACHED_5MIN_BARS,
            ),
        };

        // 对同一底座 key 做 singleflight，避免切标的/轮询并发触发多次增量请求。
        let _guard = if force {
            self.try_acquire_inflight(&base_key).ok()
        } else {
            loop {
                match self.try_acquire_inflight(&base_key) {
                    Ok(guard) => break Some(guard),
                    Err(notify) => {
                        Self::wait_inflight(notify, &cancel).await?;
                        if let Some(series) = self.read_l1::<CachedCandleSeries>(&base_key).await
                            && !needs_full_backfill(&series, &request)
                            && is_within_debounce(&series.synced_at, debounce_secs)
                        {
                            return Ok(slice_candles(
                                &series.candles,
                                request.from.as_deref(),
                                request.limit,
                            ));
                        }
                    }
                }
            }
        };

        let existing = self.read_l1_or_l2::<CachedCandleSeries>(&base_key).await;
        let Some(existing_series) = existing else {
            // 首次冷启动：拉取底座并持久化。
            let base_req = HistoricalPriceRequest {
                symbol: request.symbol.clone(),
                from: request.from.clone(),
                to: None,
                interval: request.interval,
                limit: None,
            };
            let fetched = provider.historical_prices(base_req, cancel.clone()).await?;
            let merged = merge_candles(&[], &fetched, max_bars);
            let series = CachedCandleSeries {
                candles: merged.clone(),
                synced_at: Utc::now().to_rfc3339(),
                covered_from: request.from.clone(),
            };
            self.write_l1_and_l2(
                &base_key,
                "historical-price-series",
                Some(&sym_upper),
                &series,
                persist_ttl,
            )
            .await;
            return Ok(slice_candles(
                &merged,
                request.from.as_deref(),
                request.limit,
            ));
        };

        // 已有本地底座，检查是否因为更早的 `from` 或更大 `limit` 需要回补更早历史。
        if needs_full_backfill(&existing_series, &request) {
            let base_req = HistoricalPriceRequest {
                symbol: request.symbol.clone(),
                from: request.from.clone(),
                to: None,
                interval: request.interval,
                limit: None,
            };
            match provider.historical_prices(base_req, cancel.clone()).await {
                Ok(fetched) => {
                    let merged = merge_candles(&existing_series.candles, &fetched, max_bars);
                    let covered_from = combine_covered_from(
                        existing_series.covered_from.as_deref(),
                        request.from.as_deref(),
                    );
                    let series = CachedCandleSeries {
                        candles: merged.clone(),
                        synced_at: Utc::now().to_rfc3339(),
                        covered_from,
                    };
                    self.write_l1_and_l2(
                        &base_key,
                        "historical-price-series",
                        Some(&sym_upper),
                        &series,
                        persist_ttl,
                    )
                    .await;
                    return Ok(slice_candles(
                        &merged,
                        request.from.as_deref(),
                        request.limit,
                    ));
                }
                Err(err) if !existing_series.candles.is_empty() => {
                    tracing::warn!(
                        symbol = %sym_upper,
                        error = %err,
                        "Failed to backfill earlier candles; returning cached series"
                    );
                    return Ok(slice_candles(
                        &existing_series.candles,
                        request.from.as_deref(),
                        request.limit,
                    ));
                }
                Err(err) => return Err(err),
            }
        }

        // 防抖期内置零成本直接返回，不发上游请求。
        if !force && is_within_debounce(&existing_series.synced_at, debounce_secs) {
            return Ok(slice_candles(
                &existing_series.candles,
                request.from.as_deref(),
                request.limit,
            ));
        }

        // 增量起点：从最后一根 K 线的前一个交易日开始拉取，确保最后一条盘中/修正数据与最新柱同步。
        let inc_from = existing_series
            .candles
            .last()
            .map(|c| compute_incremental_from(&c.date, request.interval));

        let delta_req = HistoricalPriceRequest {
            symbol: request.symbol.clone(),
            from: inc_from,
            to: None,
            interval: request.interval,
            limit: None,
        };

        match provider.historical_prices(delta_req, cancel).await {
            Ok(delta) => {
                let merged = merge_candles(&existing_series.candles, &delta, max_bars);
                let series = CachedCandleSeries {
                    candles: merged.clone(),
                    synced_at: Utc::now().to_rfc3339(),
                    covered_from: existing_series.covered_from,
                };
                self.write_l1_and_l2(
                    &base_key,
                    "historical-price-series",
                    Some(&sym_upper),
                    &series,
                    persist_ttl,
                )
                .await;
                Ok(slice_candles(
                    &merged,
                    request.from.as_deref(),
                    request.limit,
                ))
            }
            Err(err) if !existing_series.candles.is_empty() => {
                tracing::warn!(
                    symbol = %sym_upper,
                    error = %err,
                    "Incremental candle sync failed; falling back to persisted cache"
                );
                Ok(slice_candles(
                    &existing_series.candles,
                    request.from.as_deref(),
                    request.limit,
                ))
            }
            Err(err) => Err(err),
        }
    }
}

fn is_within_debounce(synced_at: &str, debounce_secs: i64) -> bool {
    if debounce_secs <= 0 {
        return false;
    }
    parse_iso8601(synced_at)
        .map(|ts| (Utc::now() - ts).num_seconds() < debounce_secs)
        .unwrap_or(false)
}

fn needs_full_backfill(series: &CachedCandleSeries, request: &HistoricalPriceRequest) -> bool {
    if series.candles.is_empty() {
        return true;
    }
    if let (Some(req_from), Some(covered)) = (&request.from, &series.covered_from) {
        let req_day = req_from.get(..10).unwrap_or(req_from);
        let cov_day = covered.get(..10).unwrap_or(covered);
        if req_day < cov_day {
            return true;
        }
    }
    if request.from.is_none()
        && series.covered_from.is_some()
        && let Some(lim) = request.limit
        && lim > series.candles.len()
    {
        return true;
    }
    false
}

fn combine_covered_from(existing: Option<&str>, new_from: Option<&str>) -> Option<String> {
    match (existing, new_from) {
        (None, _) | (_, None) => None,
        (Some(a), Some(b)) => Some(if a <= b { a } else { b }.to_string()),
    }
}

fn compute_incremental_from(last_date: &str, interval: CandleInterval) -> String {
    let day_prefix = last_date.get(..10).unwrap_or(last_date);
    match interval {
        CandleInterval::Daily => {
            if let Ok(parsed) = NaiveDate::parse_from_str(day_prefix, "%Y-%m-%d") {
                return (parsed - ChronoDuration::days(1))
                    .format("%Y-%m-%d")
                    .to_string();
            }
            last_date.to_string()
        }
        CandleInterval::FiveMin => day_prefix.to_string(),
    }
}

fn merge_candles(existing: &[Candle], delta: &[Candle], max_bars: usize) -> Vec<Candle> {
    let mut map: BTreeMap<String, Candle> = BTreeMap::new();
    for c in existing {
        map.insert(c.date.clone(), c.clone());
    }
    for c in delta {
        map.insert(c.date.clone(), c.clone());
    }
    let mut out: Vec<Candle> = map.into_values().collect();
    if out.len() > max_bars {
        out = out.split_off(out.len() - max_bars);
    }
    out
}

fn slice_candles(candles: &[Candle], from: Option<&str>, limit: Option<usize>) -> Vec<Candle> {
    let mut filtered: Vec<Candle> = if let Some(f) = from {
        let f_day = f.get(..10).unwrap_or(f);
        candles
            .iter()
            .filter(|c| c.date.get(..10).unwrap_or(&c.date) >= f_day)
            .cloned()
            .collect()
    } else {
        candles.to_vec()
    };
    if let Some(lim) = limit
        && filtered.len() > lim
    {
        filtered = filtered.split_off(filtered.len() - lim);
    }
    filtered
}

/// 将实时 `/quote` 行情融合到内存 K 线序列末尾，实现 30 秒级盘中实况联动而无需重拉全量历史。
/// 若周末或休市报价无任何新增变化，不会凭空追加假柱。
pub fn merge_quote_into_candles(candles: &mut Vec<Candle>, quote: &Quote) -> bool {
    let Some(last) = candles.last_mut() else {
        return false;
    };

    // 5 分钟等带时间分的序列仅原位更新最新一根柱的高低收与成交量，不跨日期拼接。
    if last.date.len() > 10 {
        return update_candle_in_place(last, quote);
    }

    let today_str = quote.retrieved_at.format("%Y-%m-%d").to_string();
    if last.date >= today_str {
        return update_candle_in_place(last, quote);
    }

    // 仅在工作日且报价相对上一收盘柱发生实际变动时追加当日实时柱，防止周末制造假 K 线。
    let weekday = quote.retrieved_at.weekday();
    let is_weekday = !matches!(weekday, chrono::Weekday::Sat | chrono::Weekday::Sun);
    if !is_weekday {
        return false;
    }

    let has_live_change = quote.price != last.close
        || quote.open.is_some_and(|o| o != last.open)
        || quote.volume.is_some_and(|v| v > 0 && v != last.volume);
    if !has_live_change {
        return false;
    }

    let open = quote.open.unwrap_or(quote.price);
    let mut high = open.max(quote.price);
    if let Some(dh) = quote.day_high {
        high = high.max(dh);
    }
    let mut low = open.min(quote.price);
    if let Some(dl) = quote.day_low {
        low = low.min(dl);
    }

    candles.push(Candle {
        date: today_str,
        open,
        high,
        low,
        close: quote.price,
        volume: quote.volume.unwrap_or(0),
        change: quote.change,
        change_percent: quote.change_percent,
    });
    true
}

fn update_candle_in_place(last: &mut Candle, quote: &Quote) -> bool {
    let mut changed = false;

    if last.close != quote.price {
        last.close = quote.price;
        changed = true;
    }
    let mut next_high = last.high.max(quote.price);
    if let Some(dh) = quote.day_high {
        next_high = next_high.max(dh);
    }
    if next_high != last.high {
        last.high = next_high;
        changed = true;
    }
    let mut next_low = last.low.min(quote.price);
    if let Some(dl) = quote.day_low {
        next_low = next_low.min(dl);
    }
    if next_low != last.low {
        last.low = next_low;
        changed = true;
    }
    if let Some(v) = quote.volume
        && v > last.volume
    {
        last.volume = v;
        changed = true;
    }
    if quote.change.is_some() && last.change != quote.change {
        last.change = quote.change;
        changed = true;
    }
    if quote.change_percent.is_some() && last.change_percent != quote.change_percent {
        last.change_percent = quote.change_percent;
        changed = true;
    }

    changed
}

/// 将实时 `/quote` 融合到分时 / 五日分钟线序列末尾：
/// 若仍处于最后一点同 5 分钟时间桶，则原位更新高低收；若跨入工作日的下一个 5 分钟桶且价格变动，则追加新分时点。
pub fn merge_quote_into_intraday(points: &mut Vec<Candle>, quote: &Quote) -> bool {
    let Some(last) = points.last() else {
        return false;
    };
    let last_date = last.date.clone();
    let last_close = last.close;

    let bucket_min = (quote.retrieved_at.minute() / 5) * 5;
    let bucket_ts = format!(
        "{} {:02}:{:02}:00",
        quote.retrieved_at.format("%Y-%m-%d"),
        quote.retrieved_at.hour(),
        bucket_min
    );

    if bucket_ts <= last_date {
        let Some(last_mut) = points.last_mut() else {
            return false;
        };
        let mut changed = false;
        if last_mut.close != quote.price {
            last_mut.close = quote.price;
            changed = true;
        }
        let next_high = last_mut.high.max(quote.price);
        if next_high != last_mut.high {
            last_mut.high = next_high;
            changed = true;
        }
        let next_low = last_mut.low.min(quote.price);
        if next_low != last_mut.low {
            last_mut.low = next_low;
            changed = true;
        }
        if quote.change.is_some() && last_mut.change != quote.change {
            last_mut.change = quote.change;
            changed = true;
        }
        if quote.change_percent.is_some() && last_mut.change_percent != quote.change_percent {
            last_mut.change_percent = quote.change_percent;
            changed = true;
        }
        return changed;
    }

    let weekday = quote.retrieved_at.weekday();
    if matches!(weekday, chrono::Weekday::Sat | chrono::Weekday::Sun) {
        return false;
    }
    if quote.price == last_close {
        return false;
    }

    let today_prefix = &bucket_ts[..10];
    let existing_today_vol: i64 = points
        .iter()
        .filter(|c| c.date.get(..10) == Some(today_prefix))
        .map(|c| c.volume)
        .sum();
    let delta_vol = quote
        .volume
        .map(|v| v.saturating_sub(existing_today_vol).max(0))
        .unwrap_or(0);

    let open = last_close;
    let close = quote.price;
    points.push(Candle {
        date: bucket_ts,
        open,
        high: open.max(close),
        low: open.min(close),
        close,
        volume: delta_vol,
        change: quote.change,
        change_percent: quote.change_percent,
    });
    true
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;
    use chrono::TimeZone;
    use rust_decimal::Decimal;
    use tokio::sync::Mutex;

    use folio_finance::ProviderCapabilities;

    use super::*;

    struct CountingProvider {
        quote_calls: AtomicUsize,
        history_calls: AtomicUsize,
        quote_price: StdMutex<Decimal>,
        candles: StdMutex<Vec<Candle>>,
        last_history_from: StdMutex<Vec<Option<String>>>,
        fail_history: StdMutex<bool>,
    }

    impl CountingProvider {
        fn new(price: i64, candles: Vec<Candle>) -> Self {
            Self {
                quote_calls: AtomicUsize::new(0),
                history_calls: AtomicUsize::new(0),
                quote_price: StdMutex::new(Decimal::from(price)),
                candles: StdMutex::new(candles),
                last_history_from: StdMutex::new(Vec::new()),
                fail_history: StdMutex::new(false),
            }
        }
    }

    #[async_trait]
    impl FinancialDataProvider for CountingProvider {
        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities::mock()
        }

        async fn search(
            &self,
            _query: &str,
            _cancel: CancellationToken,
        ) -> Result<Vec<SymbolSearchHit>, DataError> {
            Ok(Vec::new())
        }

        async fn quote(
            &self,
            symbol: &Symbol,
            _cancel: CancellationToken,
        ) -> Result<Quote, DataError> {
            self.quote_calls.fetch_add(1, Ordering::SeqCst);
            let price = *self.quote_price.lock().unwrap();
            Ok(Quote {
                symbol: symbol.0.clone(),
                name: Some("Test Corp".to_string()),
                price,
                change: Some(Decimal::from(2)),
                change_percent: Some(1.0),
                day_low: Some(price - Decimal::from(2)),
                day_high: Some(price + Decimal::from(3)),
                year_low: None,
                year_high: None,
                market_cap: None,
                volume: Some(1_000_000),
                avg_volume: None,
                open: Some(price - Decimal::from(1)),
                previous_close: Some(price - Decimal::from(2)),
                exchange: Some("NASDAQ".to_string()),
                currency: "USD".to_string(),
                source: "Test".to_string(),
                endpoint: "quote".to_string(),
                retrieved_at: Utc::now(),
            })
        }

        async fn company_profile(
            &self,
            _symbol: &Symbol,
            _cancel: CancellationToken,
        ) -> Result<CompanyProfile, DataError> {
            unreachable!()
        }

        async fn historical_prices(
            &self,
            request: HistoricalPriceRequest,
            _cancel: CancellationToken,
        ) -> Result<Vec<Candle>, DataError> {
            self.history_calls.fetch_add(1, Ordering::SeqCst);
            self.last_history_from
                .lock()
                .unwrap()
                .push(request.from.clone());
            if *self.fail_history.lock().unwrap() {
                return Err(DataError::NetworkTimeout {
                    endpoint: "historical".to_string(),
                    detail: "simulated error".to_string(),
                });
            }
            let list = self.candles.lock().unwrap().clone();
            Ok(slice_candles(&list, request.from.as_deref(), request.limit))
        }

        async fn income_statements(
            &self,
            _request: StatementRequest,
            _cancel: CancellationToken,
        ) -> Result<Vec<IncomeStatementRow>, DataError> {
            Ok(Vec::new())
        }

        async fn balance_sheets(
            &self,
            _request: StatementRequest,
            _cancel: CancellationToken,
        ) -> Result<Vec<BalanceSheetRow>, DataError> {
            Ok(Vec::new())
        }

        async fn cash_flows(
            &self,
            _request: StatementRequest,
            _cancel: CancellationToken,
        ) -> Result<Vec<CashFlowRow>, DataError> {
            Ok(Vec::new())
        }

        async fn key_metrics(
            &self,
            _request: StatementRequest,
            _cancel: CancellationToken,
        ) -> Result<Vec<KeyMetricsRow>, DataError> {
            Ok(Vec::new())
        }

        async fn financial_ratios(
            &self,
            _request: StatementRequest,
            _cancel: CancellationToken,
        ) -> Result<Vec<FinancialRatiosRow>, DataError> {
            Ok(Vec::new())
        }

        async fn financial_statements(
            &self,
            _request: StatementRequest,
            _cancel: CancellationToken,
        ) -> Result<FinancialStatements, DataError> {
            unreachable!()
        }

        async fn screen_stocks(
            &self,
            _filter: ScreenerFilter,
            _cancel: CancellationToken,
        ) -> Result<Vec<ScreenerResult>, DataError> {
            Ok(Vec::new())
        }

        async fn analyst_estimates(
            &self,
            _symbol: &Symbol,
            _limit: usize,
            _cancel: CancellationToken,
        ) -> Result<Vec<AnalystEstimateRow>, DataError> {
            Ok(Vec::new())
        }

        async fn stock_news(
            &self,
            _symbol: &Symbol,
            _limit: usize,
            _cancel: CancellationToken,
        ) -> Result<Vec<StockNewsItem>, DataError> {
            Ok(Vec::new())
        }

        async fn revenue_segmentation(
            &self,
            _symbol: &Symbol,
            _cancel: CancellationToken,
        ) -> Result<Vec<RevenueSegmentItem>, DataError> {
            Ok(Vec::new())
        }

        async fn earning_call_transcript(
            &self,
            _symbol: &Symbol,
            _year: i32,
            _quarter: i32,
            _cancel: CancellationToken,
        ) -> Result<Option<EarningsTranscript>, DataError> {
            Ok(None)
        }
    }

    struct SlowProvider {
        calls: AtomicUsize,
        gate: Arc<Mutex<()>>,
    }

    #[async_trait]
    impl FinancialDataProvider for SlowProvider {
        fn capabilities(&self) -> ProviderCapabilities {
            CountingProvider::new(100, Vec::new()).capabilities()
        }

        async fn search(
            &self,
            _query: &str,
            _cancel: CancellationToken,
        ) -> Result<Vec<SymbolSearchHit>, DataError> {
            Ok(Vec::new())
        }

        async fn quote(
            &self,
            symbol: &Symbol,
            _cancel: CancellationToken,
        ) -> Result<Quote, DataError> {
            let _lock = self.gate.lock().await;
            tokio::time::sleep(Duration::from_millis(25)).await;
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(Quote {
                symbol: symbol.0.clone(),
                name: None,
                price: Decimal::from(155),
                change: None,
                change_percent: None,
                day_low: None,
                day_high: None,
                year_low: None,
                year_high: None,
                market_cap: None,
                volume: None,
                avg_volume: None,
                open: None,
                previous_close: None,
                exchange: None,
                currency: "USD".to_string(),
                source: "Slow".to_string(),
                endpoint: "quote".to_string(),
                retrieved_at: Utc::now(),
            })
        }

        async fn company_profile(
            &self,
            _symbol: &Symbol,
            _cancel: CancellationToken,
        ) -> Result<CompanyProfile, DataError> {
            unreachable!()
        }

        async fn historical_prices(
            &self,
            _request: HistoricalPriceRequest,
            _cancel: CancellationToken,
        ) -> Result<Vec<Candle>, DataError> {
            Ok(Vec::new())
        }

        async fn income_statements(
            &self,
            _request: StatementRequest,
            _cancel: CancellationToken,
        ) -> Result<Vec<IncomeStatementRow>, DataError> {
            Ok(Vec::new())
        }

        async fn balance_sheets(
            &self,
            _request: StatementRequest,
            _cancel: CancellationToken,
        ) -> Result<Vec<BalanceSheetRow>, DataError> {
            Ok(Vec::new())
        }

        async fn cash_flows(
            &self,
            _request: StatementRequest,
            _cancel: CancellationToken,
        ) -> Result<Vec<CashFlowRow>, DataError> {
            Ok(Vec::new())
        }

        async fn key_metrics(
            &self,
            _request: StatementRequest,
            _cancel: CancellationToken,
        ) -> Result<Vec<KeyMetricsRow>, DataError> {
            Ok(Vec::new())
        }

        async fn financial_ratios(
            &self,
            _request: StatementRequest,
            _cancel: CancellationToken,
        ) -> Result<Vec<FinancialRatiosRow>, DataError> {
            Ok(Vec::new())
        }

        async fn financial_statements(
            &self,
            _request: StatementRequest,
            _cancel: CancellationToken,
        ) -> Result<FinancialStatements, DataError> {
            unreachable!()
        }

        async fn screen_stocks(
            &self,
            _filter: ScreenerFilter,
            _cancel: CancellationToken,
        ) -> Result<Vec<ScreenerResult>, DataError> {
            Ok(Vec::new())
        }

        async fn analyst_estimates(
            &self,
            _symbol: &Symbol,
            _limit: usize,
            _cancel: CancellationToken,
        ) -> Result<Vec<AnalystEstimateRow>, DataError> {
            Ok(Vec::new())
        }

        async fn stock_news(
            &self,
            _symbol: &Symbol,
            _limit: usize,
            _cancel: CancellationToken,
        ) -> Result<Vec<StockNewsItem>, DataError> {
            Ok(Vec::new())
        }

        async fn revenue_segmentation(
            &self,
            _symbol: &Symbol,
            _cancel: CancellationToken,
        ) -> Result<Vec<RevenueSegmentItem>, DataError> {
            Ok(Vec::new())
        }

        async fn earning_call_transcript(
            &self,
            _symbol: &Symbol,
            _year: i32,
            _quarter: i32,
            _cancel: CancellationToken,
        ) -> Result<Option<EarningsTranscript>, DataError> {
            Ok(None)
        }
    }

    fn make_candle(date: &str, close: i64) -> Candle {
        Candle {
            date: date.to_string(),
            open: Decimal::from(close - 1),
            high: Decimal::from(close + 2),
            low: Decimal::from(close - 2),
            close: Decimal::from(close),
            volume: 500_000,
            change: Some(Decimal::from(1)),
            change_percent: Some(1.0),
        }
    }

    #[tokio::test]
    async fn l1_and_l2_cache_hits_and_force_refresh_work() {
        let pool = StoragePool::connect_in_memory().await.unwrap();
        let cache = MarketDataCache::new(pool.clone());
        let provider = CountingProvider::new(140, Vec::new());
        let sym = Symbol::new("NVDA");

        // 1. 首次未命中 -> 请求上游 1 次并写入 L1 + L2
        let q1 = cache
            .quote(&provider, &sym, false, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(q1.price, Decimal::from(140));
        assert_eq!(provider.quote_calls.load(Ordering::SeqCst), 1);

        // 2. 命中 L1 -> 0 次上游请求
        let q2 = cache
            .quote(&provider, &sym, false, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(q2.price, Decimal::from(140));
        assert_eq!(provider.quote_calls.load(Ordering::SeqCst), 1);

        // 3. 模拟重启清空 L1，仍命中 SQLite L2 -> 0 次上游请求并回填 L1
        cache.l1.lock().await.clear();
        let q3 = cache
            .quote(&provider, &sym, false, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(q3.price, Decimal::from(140));
        assert_eq!(provider.quote_calls.load(Ordering::SeqCst), 1);
        assert!(cache.stats().await.entry_count >= 1);

        // 4. force_refresh 穿透缓存拿新价格并覆写 L1 + L2
        *provider.quote_price.lock().unwrap() = Decimal::from(148);
        let q4 = cache
            .quote(&provider, &sym, true, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(q4.price, Decimal::from(148));
        assert_eq!(provider.quote_calls.load(Ordering::SeqCst), 2);

        let q5 = cache
            .quote(&provider, &sym, false, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(q5.price, Decimal::from(148));
        assert_eq!(provider.quote_calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn singleflight_coalesces_concurrent_requests() {
        let pool = StoragePool::connect_in_memory().await.unwrap();
        let cache = Arc::new(MarketDataCache::new(pool));
        let provider = Arc::new(SlowProvider {
            calls: AtomicUsize::new(0),
            gate: Arc::new(Mutex::new(())),
        });

        let mut handles = Vec::new();
        for _ in 0..8 {
            let c = Arc::clone(&cache);
            let p = Arc::clone(&provider);
            handles.push(tokio::spawn(async move {
                c.quote(
                    p.as_ref(),
                    &Symbol::new("AAPL"),
                    false,
                    CancellationToken::new(),
                )
                .await
                .unwrap()
            }));
        }

        for h in handles {
            let q = h.await.unwrap();
            assert_eq!(q.price, Decimal::from(155));
        }
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn historical_candles_sync_incrementally_and_degrade_gracefully() {
        let pool = StoragePool::connect_in_memory().await.unwrap();
        let cache = MarketDataCache::new(pool);
        let provider = CountingProvider::new(
            102,
            vec![
                make_candle("2026-12-01", 100),
                make_candle("2026-12-02", 101),
                make_candle("2026-12-03", 102),
            ],
        );

        let req = HistoricalPriceRequest {
            symbol: Symbol::new("600519.SS"),
            from: None,
            to: None,
            interval: CandleInterval::Daily,
            limit: Some(120),
        };

        // 首次全量底座拉取（不带 from）
        let c1 = cache
            .historical_prices_incremental(&provider, req.clone(), false, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(c1.len(), 3);
        assert_eq!(provider.history_calls.load(Ordering::SeqCst), 1);
        assert_eq!(*provider.last_history_from.lock().unwrap(), vec![None]);

        // 防抖窗口内再次调用（force = false）：0 次上游请求
        let c2 = cache
            .historical_prices_incremental(&provider, req.clone(), false, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(c2.len(), 3);
        assert_eq!(provider.history_calls.load(Ordering::SeqCst), 1);

        // 上游新增一根 12-04 柱并修正 12-03，执行增量同步（force = true）
        *provider.candles.lock().unwrap() = vec![
            make_candle("2026-12-02", 105),
            make_candle("2026-12-03", 108),
            make_candle("2026-12-04", 112),
        ];
        let c3 = cache
            .historical_prices_incremental(&provider, req.clone(), true, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(provider.history_calls.load(Ordering::SeqCst), 2);
        // 第 2 次请求应该带 from = 2026-12-02（即最后一根 12-03 回退 1 天）
        assert_eq!(
            provider.last_history_from.lock().unwrap()[1].as_deref(),
            Some("2026-12-02")
        );
        // 保留了 12-01 历史底座 + 更新了 12-02/03 + 追加了 12-04
        assert_eq!(c3.len(), 4);
        assert_eq!(c3[0].date, "2026-12-01");
        assert_eq!(c3[2].close, Decimal::from(108));
        assert_eq!(c3[3].date, "2026-12-04");
        assert_eq!(c3[3].close, Decimal::from(112));

        // 增量失败时优雅降级返回本地 4 根缓存，不报错清屏
        *provider.fail_history.lock().unwrap() = true;
        let c4 = cache
            .historical_prices_incremental(&provider, req, true, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(c4.len(), 4);
    }

    #[test]
    fn merge_quote_updates_in_place_appends_weekday_and_skips_weekend() {
        let mut candles = vec![make_candle("2026-12-04", 100)]; // 周五

        // 1. 同一日：原位更新高低收
        let friday_quote = Quote {
            symbol: "NVDA".to_string(),
            name: None,
            price: Decimal::from(105),
            change: Some(Decimal::from(5)),
            change_percent: Some(5.0),
            day_low: Some(Decimal::from(97)),
            day_high: Some(Decimal::from(106)),
            year_low: None,
            year_high: None,
            market_cap: None,
            volume: Some(900_000),
            avg_volume: None,
            open: Some(Decimal::from(99)),
            previous_close: Some(Decimal::from(99)),
            exchange: Some("NASDAQ".to_string()),
            currency: "USD".to_string(),
            source: "FMP".to_string(),
            endpoint: "quote".to_string(),
            retrieved_at: Utc.with_ymd_and_hms(2026, 12, 4, 20, 0, 0).unwrap(),
        };
        assert!(merge_quote_into_candles(&mut candles, &friday_quote));
        assert_eq!(candles.len(), 1);
        assert_eq!(candles[0].close, Decimal::from(105));
        assert_eq!(candles[0].high, Decimal::from(106));
        assert_eq!(candles[0].low, Decimal::from(97));
        assert_eq!(candles[0].volume, 900_000);

        // 2. 周日看盘静态报价：不应造假柱
        let sunday_quote = Quote {
            retrieved_at: Utc.with_ymd_and_hms(2026, 12, 6, 14, 0, 0).unwrap(),
            ..friday_quote.clone()
        };
        assert!(!merge_quote_into_candles(&mut candles, &sunday_quote));
        assert_eq!(candles.len(), 1);

        // 3. 周一开盘新价格：追加新日线柱
        let monday_quote = Quote {
            price: Decimal::from(109),
            open: Some(Decimal::from(107)),
            day_high: Some(Decimal::from(110)),
            day_low: Some(Decimal::from(106)),
            volume: Some(400_000),
            retrieved_at: Utc.with_ymd_and_hms(2026, 12, 7, 15, 0, 0).unwrap(),
            ..friday_quote
        };
        assert!(merge_quote_into_candles(&mut candles, &monday_quote));
        assert_eq!(candles.len(), 2);
        assert_eq!(candles[1].date, "2026-12-07");
        assert_eq!(candles[1].open, Decimal::from(107));
        assert_eq!(candles[1].close, Decimal::from(109));
    }

    #[test]
    fn merge_quote_into_intraday_updates_same_bucket_and_appends_next() {
        let mut pts = vec![Candle {
            date: "2026-12-07 14:30:00".to_string(),
            open: Decimal::from(100),
            high: Decimal::from(101),
            low: Decimal::from(99),
            close: Decimal::from(100),
            volume: 100_000,
            change: None,
            change_percent: None,
        }];

        let same_bucket = Quote {
            symbol: "0700.HK".to_string(),
            name: None,
            price: Decimal::from(102),
            change: Some(Decimal::from(2)),
            change_percent: Some(2.0),
            day_low: None,
            day_high: None,
            year_low: None,
            year_high: None,
            market_cap: None,
            volume: Some(130_000),
            avg_volume: None,
            open: None,
            previous_close: None,
            exchange: Some("HKSE".to_string()),
            currency: "HKD".to_string(),
            source: "FMP".to_string(),
            endpoint: "quote".to_string(),
            retrieved_at: Utc.with_ymd_and_hms(2026, 12, 7, 14, 33, 20).unwrap(),
        };
        assert!(merge_quote_into_intraday(&mut pts, &same_bucket));
        assert_eq!(pts.len(), 1);
        assert_eq!(pts[0].close, Decimal::from(102));
        assert_eq!(pts[0].high, Decimal::from(102));

        let next_bucket = Quote {
            price: Decimal::from(104),
            volume: Some(150_000),
            retrieved_at: Utc.with_ymd_and_hms(2026, 12, 7, 14, 36, 0).unwrap(),
            ..same_bucket
        };
        assert!(merge_quote_into_intraday(&mut pts, &next_bucket));
        assert_eq!(pts.len(), 2);
        assert_eq!(pts[1].date, "2026-12-07 14:35:00");
        assert_eq!(pts[1].open, Decimal::from(102));
        assert_eq!(pts[1].close, Decimal::from(104));
        assert_eq!(pts[1].volume, 50_000);
    }
}
