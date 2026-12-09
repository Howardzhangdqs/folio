use std::fmt;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use reqwest::StatusCode;
use rust_decimal::Decimal;
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::fmp::dto::{
    FmpAnalystEstimateDto, FmpBalanceSheetDto, FmpCandleDto, FmpCashFlowDto, FmpIncomeDto,
    FmpKeyMetricsDto, FmpNewsDto, FmpProfileDto, FmpQuoteDto, FmpRatiosDto, FmpScreenerDto,
    FmpSearchDto, FmpTranscriptDto,
};
use crate::fmp::endpoints::{
    ANALYST_ESTIMATES, BALANCE_SHEET_STATEMENT, CASH_FLOW_STATEMENT, COMPANY_SCREENER,
    EARNING_CALL_TRANSCRIPT, FMP_STABLE_BASE_URL, HISTORICAL_CHART_5MIN, HISTORICAL_PRICE_EOD_FULL,
    INCOME_STATEMENT, KEY_METRICS, PROFILE, QUOTE, RATIOS, REVENUE_PRODUCT_SEGMENTATION,
    SEARCH_NAME, SEARCH_SYMBOL, STOCK_NEWS,
};
use crate::fmp::error::DataError;
use crate::fmp::scheduler::FmpRequestScheduler;
use crate::models::{
    AnalystEstimateRow, BalanceSheetRow, Candle, CandleInterval, CashFlowRow, CompanyProfile,
    EarningsTranscript, FinancialRatiosRow, FinancialStatements, FmpTier, HistoricalPriceRequest,
    IncomeStatementRow, KeyMetricsRow, ProviderCapabilities, Quote, RevenueSegmentItem,
    ScreenerFilter, ScreenerResult, StatementRequest, StockNewsItem, Symbol, SymbolSearchHit,
};
use crate::provider::FinancialDataProvider;

/// FMP Stable API 官方客户端，通过 `apikey` HTTP Header 认证，绝不将密钥放入 URL Query。
pub struct FmpProvider {
    http: reqwest::Client,
    base_url: String,
    api_key: SecretString,
    scheduler: Arc<FmpRequestScheduler>,
    capabilities: RwLock<ProviderCapabilities>,
}

impl fmt::Debug for FmpProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FmpProvider")
            .field("base_url", &self.base_url)
            .field("api_key", &"[REDACTED]")
            .finish()
    }
}

impl FmpProvider {
    pub fn new(
        api_key: SecretString,
        scheduler: Arc<FmpRequestScheduler>,
    ) -> Result<Self, DataError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(8))
            .build()
            .map_err(|e| DataError::NetworkTimeout {
                endpoint: "client_init".to_string(),
                detail: e.to_string(),
            })?;

        Ok(Self {
            http,
            base_url: FMP_STABLE_BASE_URL.to_string(),
            api_key,
            scheduler,
            capabilities: RwLock::new(ProviderCapabilities::unknown_fmp()),
        })
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    pub fn with_capabilities(self, caps: ProviderCapabilities) -> Self {
        if let Ok(mut guard) = self.capabilities.write() {
            *guard = caps;
        }
        self
    }

    /// 校验 FMP API Key 并主动探测 P0/P1/P2 订阅权限档位。
    pub async fn validate_key_and_probe(
        &self,
        cancel: CancellationToken,
    ) -> Result<ProviderCapabilities, DataError> {
        // 1. 必过基础校验：使用 AAPL 探测 /quote 与 /profile
        let _ = self.quote(&Symbol::new("AAPL"), cancel.clone()).await?;
        let _ = self
            .company_profile(&Symbol::new("AAPL"), cancel.clone())
            .await?;

        // 2. 依次探测 P0/P1/P2 权限以推断订阅档位（遇到 403 只标记不可用，不中断验证）
        let has_screener = self
            .probe_endpoint(COMPANY_SCREENER, &[("limit", "1")], cancel.clone())
            .await?;
        let has_intraday = self
            .probe_endpoint(HISTORICAL_CHART_5MIN, &[("symbol", "AAPL")], cancel.clone())
            .await?;
        let has_transcript = self
            .probe_endpoint(
                EARNING_CALL_TRANSCRIPT,
                &[("symbol", "AAPL"), ("year", "2024"), ("quarter", "4")],
                cancel,
            )
            .await?;

        let inferred_tier = if has_transcript {
            FmpTier::Ultimate
        } else if has_intraday {
            FmpTier::Premium
        } else if has_screener {
            FmpTier::Starter
        } else {
            FmpTier::Basic
        };

        self.scheduler
            .set_max_per_minute(inferred_tier.max_requests_per_minute())
            .await;

        let mut caps = self
            .capabilities
            .write()
            .map_err(|_| DataError::Cancelled)?;
        caps.verified = true;
        caps.tier = inferred_tier;
        caps.last_probed_at = Some(Utc::now());
        Ok(caps.clone())
    }

    async fn probe_endpoint(
        &self,
        endpoint: &str,
        params: &[(&str, &str)],
        cancel: CancellationToken,
    ) -> Result<bool, DataError> {
        match self.get_json_text(endpoint, params, cancel).await {
            Ok(_) => Ok(true),
            Err(DataError::UnauthorizedEndpoint { .. }) => Ok(false),
            Err(DataError::EmptyResponse { .. }) => Ok(true),
            Err(other) => Err(other),
        }
    }

    async fn get_json_text(
        &self,
        endpoint: &str,
        params: &[(&str, &str)],
        cancel: CancellationToken,
    ) -> Result<String, DataError> {
        let mut query_parts: Vec<String> = params.iter().map(|(k, v)| format!("{k}={v}")).collect();
        query_parts.sort();
        let dedup_key = format!("fmp:{endpoint}:{}", query_parts.join("&"));

        let url = format!("{}{}", self.base_url, endpoint);
        let owned_params: Vec<(String, String)> = params
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();

        let resp_res = self
            .scheduler
            .schedule(&dedup_key, &cancel, || async {
                self.execute_with_retry(endpoint, &url, &owned_params, &cancel)
                    .await
            })
            .await;

        match &resp_res {
            Ok(_) => {
                if let Ok(mut caps) = self.capabilities.write() {
                    caps.mark_available(endpoint);
                }
            }
            Err(DataError::UnauthorizedEndpoint { .. }) => {
                if let Ok(mut caps) = self.capabilities.write() {
                    caps.mark_unavailable(endpoint);
                }
            }
            _ => {}
        }

        resp_res
    }

    async fn execute_with_retry(
        &self,
        endpoint: &str,
        url: &str,
        params: &[(String, String)],
        cancel: &CancellationToken,
    ) -> Result<String, DataError> {
        let max_attempts = 3usize;
        let mut attempt = 0usize;
        loop {
            attempt += 1;
            if cancel.is_cancelled() {
                return Err(DataError::Cancelled);
            }

            let parsed_url = reqwest::Url::parse_with_params(url, params).map_err(|e| {
                DataError::InvalidResponse {
                    endpoint: endpoint.to_string(),
                    detail: format!("failed to build request URL: {e}"),
                }
            })?;

            let req = self
                .http
                .get(parsed_url)
                .header("apikey", self.api_key.expose_secret())
                .header("Accept", "application/json");

            let send_res = tokio::select! {
                _ = cancel.cancelled() => return Err(DataError::Cancelled),
                res = req.send() => res,
            };

            let resp = match send_res {
                Ok(r) => r,
                Err(err) => {
                    let mapped = DataError::NetworkTimeout {
                        endpoint: endpoint.to_string(),
                        detail: err.to_string(),
                    };
                    if attempt < max_attempts && mapped.is_retryable() {
                        let backoff = Duration::from_millis(250 * (1 << attempt));
                        tokio::select! {
                            _ = cancel.cancelled() => return Err(DataError::Cancelled),
                            _ = tokio::time::sleep(backoff) => continue,
                        }
                    }
                    return Err(mapped);
                }
            };

            let status = resp.status();
            let retry_after = resp
                .headers()
                .get("Retry-After")
                .and_then(|h| h.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok());

            let body = resp.text().await.map_err(|e| DataError::InvalidResponse {
                endpoint: endpoint.to_string(),
                detail: e.to_string(),
            })?;

            match status {
                StatusCode::OK => return Ok(body),
                StatusCode::UNAUTHORIZED => {
                    return Err(DataError::InvalidApiKey(
                        "FMP returned 401 Unauthorized; check your API key".to_string(),
                    ));
                }
                StatusCode::FORBIDDEN => {
                    return Err(DataError::UnauthorizedEndpoint {
                        endpoint: endpoint.to_string(),
                        detail: extract_error_message(&body),
                    });
                }
                StatusCode::TOO_MANY_REQUESTS => {
                    return Err(DataError::RateLimited {
                        retry_after_secs: retry_after,
                        detail: extract_error_message(&body),
                    });
                }
                s if s.is_server_error() => {
                    let err = DataError::ServerError {
                        status: s.as_u16(),
                        detail: extract_error_message(&body),
                    };
                    if attempt < max_attempts {
                        let backoff = Duration::from_millis(300 * (1 << attempt));
                        tokio::select! {
                            _ = cancel.cancelled() => return Err(DataError::Cancelled),
                            _ = tokio::time::sleep(backoff) => continue,
                        }
                    }
                    return Err(err);
                }
                other => {
                    return Err(DataError::InvalidResponse {
                        endpoint: endpoint.to_string(),
                        detail: format!(
                            "HTTP {}: {}",
                            other.as_u16(),
                            extract_error_message(&body)
                        ),
                    });
                }
            }
        }
    }

    fn parse_vec<T: serde::de::DeserializeOwned>(
        endpoint: &str,
        body: &str,
    ) -> Result<Vec<T>, DataError> {
        if body.trim().is_empty() {
            return Ok(Vec::new());
        }
        // FMP 有时在 HTTP 200 下返回 {"Error Message": "..."}
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(body)
            && let Some(msg) = map.get("Error Message").and_then(|v| v.as_str())
        {
            let lower = msg.to_lowercase();
            if lower.contains("invalid api key") {
                return Err(DataError::InvalidApiKey(msg.to_string()));
            }
            if lower.contains("upgrade")
                || lower.contains("limit")
                || lower.contains("subscription")
            {
                return Err(DataError::UnauthorizedEndpoint {
                    endpoint: endpoint.to_string(),
                    detail: msg.to_string(),
                });
            }
            return Err(DataError::InvalidResponse {
                endpoint: endpoint.to_string(),
                detail: msg.to_string(),
            });
        }

        serde_json::from_str::<Vec<T>>(body).map_err(|e| DataError::InvalidResponse {
            endpoint: endpoint.to_string(),
            detail: e.to_string(),
        })
    }
}

fn extract_error_message(body: &str) -> String {
    if let Ok(val) = serde_json::from_str::<Value>(body)
        && let Some(msg) = val
            .get("Error Message")
            .or_else(|| val.get("message"))
            .and_then(|v| v.as_str())
    {
        return msg.to_string();
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        "empty error body".to_string()
    } else {
        trimmed.chars().take(200).collect()
    }
}

#[async_trait]
impl FinancialDataProvider for FmpProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        self.capabilities
            .read()
            .map(|c| c.clone())
            .unwrap_or_else(|_| ProviderCapabilities::unknown_fmp())
    }

    async fn search(
        &self,
        query: &str,
        cancel: CancellationToken,
    ) -> Result<Vec<SymbolSearchHit>, DataError> {
        let q = query.trim();
        let sym_body = self
            .get_json_text(
                SEARCH_SYMBOL,
                &[("query", q), ("limit", "10")],
                cancel.clone(),
            )
            .await?;
        let mut hits: Vec<FmpSearchDto> = Self::parse_vec(SEARCH_SYMBOL, &sym_body)?;
        if hits.is_empty() {
            let name_body = self
                .get_json_text(SEARCH_NAME, &[("query", q), ("limit", "10")], cancel)
                .await?;
            hits = Self::parse_vec(SEARCH_NAME, &name_body)?;
        }

        Ok(hits
            .into_iter()
            .filter_map(|dto| {
                let symbol = dto.symbol?;
                Some(SymbolSearchHit {
                    symbol,
                    name: dto.name.unwrap_or_default(),
                    currency: dto.currency,
                    exchange: dto.exchange_short_name.or(dto.exchange),
                    source: "FMP".to_string(),
                })
            })
            .collect())
    }

    async fn quote(&self, symbol: &Symbol, cancel: CancellationToken) -> Result<Quote, DataError> {
        let body = self
            .get_json_text(QUOTE, &[("symbol", symbol.as_str())], cancel)
            .await?;
        let rows: Vec<FmpQuoteDto> = Self::parse_vec(QUOTE, &body)?;
        let dto = rows
            .into_iter()
            .next()
            .ok_or_else(|| DataError::EmptyResponse {
                endpoint: QUOTE.to_string(),
                symbol: symbol.0.clone(),
            })?;
        let price = dto.price.ok_or_else(|| DataError::InvalidResponse {
            endpoint: QUOTE.to_string(),
            detail: "missing price field in quote response".to_string(),
        })?;

        Ok(Quote {
            symbol: dto.symbol.unwrap_or_else(|| symbol.0.clone()),
            name: dto.name,
            price,
            change: dto.change,
            change_percent: dto.change_percentage.or(dto.changes_percentage),
            day_low: dto.day_low,
            day_high: dto.day_high,
            year_low: dto.year_low,
            year_high: dto.year_high,
            market_cap: dto.market_cap,
            volume: dto.volume,
            avg_volume: dto.avg_volume,
            open: dto.open,
            previous_close: dto.previous_close,
            exchange: dto.exchange,
            currency: dto.currency.unwrap_or_else(|| "USD".to_string()),
            source: "FMP".to_string(),
            endpoint: "quote".to_string(),
            retrieved_at: Utc::now(),
        })
    }

    async fn company_profile(
        &self,
        symbol: &Symbol,
        cancel: CancellationToken,
    ) -> Result<CompanyProfile, DataError> {
        let body = self
            .get_json_text(PROFILE, &[("symbol", symbol.as_str())], cancel)
            .await?;
        let rows: Vec<FmpProfileDto> = Self::parse_vec(PROFILE, &body)?;
        let dto = rows
            .into_iter()
            .next()
            .ok_or_else(|| DataError::EmptyResponse {
                endpoint: PROFILE.to_string(),
                symbol: symbol.0.clone(),
            })?;

        Ok(CompanyProfile {
            symbol: dto.symbol.unwrap_or_else(|| symbol.0.clone()),
            company_name: dto.company_name.unwrap_or_else(|| symbol.0.clone()),
            currency: dto.currency.unwrap_or_else(|| "USD".to_string()),
            exchange: dto.exchange_short_name.or(dto.exchange),
            sector: dto.sector,
            industry: dto.industry,
            country: dto.country,
            website: dto.website,
            ceo: dto.ceo,
            full_time_employees: dto.full_time_employees,
            market_cap: dto.market_cap.or(dto.mkt_cap),
            price: dto.price,
            beta: dto.beta,
            description: dto.description,
            ipo_date: dto.ipo_date,
            source: "FMP".to_string(),
            endpoint: "profile".to_string(),
            retrieved_at: Utc::now(),
        })
    }

    async fn historical_prices(
        &self,
        request: HistoricalPriceRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<Candle>, DataError> {
        let endpoint = match request.interval {
            CandleInterval::Daily => HISTORICAL_PRICE_EOD_FULL,
            CandleInterval::FiveMin => HISTORICAL_CHART_5MIN,
        };
        let mut params = vec![("symbol", request.symbol.as_str().to_string())];
        if let Some(from) = &request.from {
            params.push(("from", from.clone()));
        }
        if let Some(to) = &request.to {
            params.push(("to", to.clone()));
        }
        let param_refs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();

        let body = self.get_json_text(endpoint, &param_refs, cancel).await?;
        let rows: Vec<FmpCandleDto> = Self::parse_vec(endpoint, &body)?;
        let mut candles: Vec<Candle> = rows
            .into_iter()
            .filter_map(|dto| {
                Some(Candle {
                    date: dto.date?,
                    open: dto.open?,
                    high: dto.high?,
                    low: dto.low?,
                    close: dto.close?,
                    volume: dto.volume.unwrap_or(0),
                    change: dto.change,
                    change_percent: dto.change_percent,
                })
            })
            .collect();

        // FMP 返回多为降序，统一整理为按时间升序，方便图表与指标计算。
        candles.sort_by(|a, b| a.date.cmp(&b.date));
        if let Some(limit) = request.limit
            && candles.len() > limit
        {
            candles = candles.split_off(candles.len() - limit);
        }
        Ok(candles)
    }

    async fn income_statements(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<IncomeStatementRow>, DataError> {
        let limit_str = request.limit.max(1).to_string();
        let body = self
            .get_json_text(
                INCOME_STATEMENT,
                &[
                    ("symbol", request.symbol.as_str()),
                    ("period", request.period.as_fmp_query()),
                    ("limit", &limit_str),
                ],
                cancel,
            )
            .await?;
        let rows: Vec<FmpIncomeDto> = Self::parse_vec(INCOME_STATEMENT, &body)?;
        Ok(rows
            .into_iter()
            .filter_map(|dto| {
                Some(IncomeStatementRow {
                    date: dto.date?,
                    symbol: dto.symbol.unwrap_or_else(|| request.symbol.0.clone()),
                    reported_currency: dto.reported_currency.unwrap_or_else(|| "USD".to_string()),
                    fiscal_year: dto.fiscal_year,
                    period: dto.period.unwrap_or_else(|| "FY".to_string()),
                    revenue: dto.revenue,
                    cost_of_revenue: dto.cost_of_revenue,
                    gross_profit: dto.gross_profit,
                    research_and_development_expenses: dto.research_and_development_expenses,
                    operating_expenses: dto.operating_expenses,
                    operating_income: dto.operating_income,
                    net_income: dto.net_income,
                    ebitda: dto.ebitda,
                    eps: dto.eps,
                    eps_diluted: dto.eps_diluted,
                    weighted_average_shs_out_dil: dto.weighted_average_shs_out_dil,
                })
            })
            .collect())
    }

    async fn balance_sheets(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<BalanceSheetRow>, DataError> {
        let limit_str = request.limit.max(1).to_string();
        let body = self
            .get_json_text(
                BALANCE_SHEET_STATEMENT,
                &[
                    ("symbol", request.symbol.as_str()),
                    ("period", request.period.as_fmp_query()),
                    ("limit", &limit_str),
                ],
                cancel,
            )
            .await?;
        let rows: Vec<FmpBalanceSheetDto> = Self::parse_vec(BALANCE_SHEET_STATEMENT, &body)?;
        Ok(rows
            .into_iter()
            .filter_map(|dto| {
                Some(BalanceSheetRow {
                    date: dto.date?,
                    symbol: dto.symbol.unwrap_or_else(|| request.symbol.0.clone()),
                    reported_currency: dto.reported_currency.unwrap_or_else(|| "USD".to_string()),
                    fiscal_year: dto.fiscal_year,
                    period: dto.period.unwrap_or_else(|| "FY".to_string()),
                    cash_and_cash_equivalents: dto.cash_and_cash_equivalents,
                    short_term_investments: dto.short_term_investments,
                    total_current_assets: dto.total_current_assets,
                    total_assets: dto.total_assets,
                    total_current_liabilities: dto.total_current_liabilities,
                    short_term_debt: dto.short_term_debt,
                    long_term_debt: dto.long_term_debt,
                    total_debt: dto.total_debt,
                    total_liabilities: dto.total_liabilities,
                    total_stockholders_equity: dto.total_stockholders_equity,
                })
            })
            .collect())
    }

    async fn cash_flows(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<CashFlowRow>, DataError> {
        let limit_str = request.limit.max(1).to_string();
        let body = self
            .get_json_text(
                CASH_FLOW_STATEMENT,
                &[
                    ("symbol", request.symbol.as_str()),
                    ("period", request.period.as_fmp_query()),
                    ("limit", &limit_str),
                ],
                cancel,
            )
            .await?;
        let rows: Vec<FmpCashFlowDto> = Self::parse_vec(CASH_FLOW_STATEMENT, &body)?;
        Ok(rows
            .into_iter()
            .filter_map(|dto| {
                Some(CashFlowRow {
                    date: dto.date?,
                    symbol: dto.symbol.unwrap_or_else(|| request.symbol.0.clone()),
                    reported_currency: dto.reported_currency.unwrap_or_else(|| "USD".to_string()),
                    fiscal_year: dto.fiscal_year,
                    period: dto.period.unwrap_or_else(|| "FY".to_string()),
                    operating_cash_flow: dto.operating_cash_flow,
                    capital_expenditure: dto.capital_expenditure,
                    free_cash_flow: dto.free_cash_flow,
                    dividends_paid: dto.dividends_paid,
                    common_stock_repurchased: dto.common_stock_repurchased,
                    depreciation_and_amortization: dto.depreciation_and_amortization,
                })
            })
            .collect())
    }

    async fn key_metrics(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<KeyMetricsRow>, DataError> {
        let limit_str = request.limit.max(1).to_string();
        let body = self
            .get_json_text(
                KEY_METRICS,
                &[
                    ("symbol", request.symbol.as_str()),
                    ("period", request.period.as_fmp_query()),
                    ("limit", &limit_str),
                ],
                cancel,
            )
            .await?;
        let rows: Vec<FmpKeyMetricsDto> = Self::parse_vec(KEY_METRICS, &body)?;
        Ok(rows
            .into_iter()
            .filter_map(|dto| {
                Some(KeyMetricsRow {
                    date: dto.date?,
                    symbol: dto.symbol.unwrap_or_else(|| request.symbol.0.clone()),
                    period: dto.period.unwrap_or_else(|| "FY".to_string()),
                    fiscal_year: dto.fiscal_year,
                    market_cap: dto.market_cap,
                    enterprise_value: dto.enterprise_value,
                    pe_ratio: dto.pe_ratio,
                    ev_to_ebitda: dto.ev_to_ebitda,
                    price_to_sales_ratio: dto.price_to_sales_ratio,
                    pb_ratio: dto.pb_ratio,
                    free_cash_flow_yield: dto.free_cash_flow_yield,
                    roe: dto.roe.or(dto.return_on_equity),
                    roic: dto.roic.or(dto.return_on_invested_capital),
                })
            })
            .collect())
    }

    async fn financial_ratios(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<FinancialRatiosRow>, DataError> {
        let limit_str = request.limit.max(1).to_string();
        let body = self
            .get_json_text(
                RATIOS,
                &[
                    ("symbol", request.symbol.as_str()),
                    ("period", request.period.as_fmp_query()),
                    ("limit", &limit_str),
                ],
                cancel,
            )
            .await?;
        let rows: Vec<FmpRatiosDto> = Self::parse_vec(RATIOS, &body)?;
        Ok(rows
            .into_iter()
            .filter_map(|dto| {
                Some(FinancialRatiosRow {
                    date: dto.date?,
                    symbol: dto.symbol.unwrap_or_else(|| request.symbol.0.clone()),
                    period: dto.period.unwrap_or_else(|| "FY".to_string()),
                    fiscal_year: dto.fiscal_year,
                    gross_profit_margin: dto.gross_profit_margin,
                    operating_profit_margin: dto.operating_profit_margin,
                    net_profit_margin: dto.net_profit_margin,
                    current_ratio: dto.current_ratio,
                    debt_to_equity_ratio: dto.debt_to_equity_ratio,
                    asset_turnover: dto.asset_turnover,
                })
            })
            .collect())
    }

    async fn financial_statements(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<FinancialStatements, DataError> {
        let (income, balance, cash, metrics, ratios) = tokio::try_join!(
            self.income_statements(request.clone(), cancel.clone()),
            self.balance_sheets(request.clone(), cancel.clone()),
            self.cash_flows(request.clone(), cancel.clone()),
            self.key_metrics(request.clone(), cancel.clone()),
            self.financial_ratios(request.clone(), cancel),
        )?;

        Ok(FinancialStatements {
            symbol: request.symbol.0,
            period: request.period,
            income_statements: income,
            balance_sheets: balance,
            cash_flows: cash,
            key_metrics: metrics,
            ratios,
            source: "FMP".to_string(),
            retrieved_at: Utc::now(),
        })
    }

    async fn screen_stocks(
        &self,
        filter: ScreenerFilter,
        cancel: CancellationToken,
    ) -> Result<Vec<ScreenerResult>, DataError> {
        let mut params: Vec<(String, String)> = Vec::new();
        if let Some(sector) = filter.sector {
            params.push(("sector".to_string(), sector));
        }
        if let Some(exchange) = filter.exchange {
            params.push(("exchange".to_string(), exchange));
        }
        if let Some(mc_min) = filter.market_cap_more_than {
            params.push(("marketCapMoreThan".to_string(), mc_min.to_string()));
        }
        if let Some(mc_max) = filter.market_cap_lower_than {
            params.push(("marketCapLowerThan".to_string(), mc_max.to_string()));
        }
        if let Some(beta_max) = filter.beta_lower_than {
            params.push(("betaLowerThan".to_string(), beta_max.to_string()));
        }
        params.push(("limit".to_string(), filter.limit.unwrap_or(20).to_string()));

        let refs: Vec<(&str, &str)> = params
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let body = self.get_json_text(COMPANY_SCREENER, &refs, cancel).await?;
        let rows: Vec<FmpScreenerDto> = Self::parse_vec(COMPANY_SCREENER, &body)?;
        Ok(rows
            .into_iter()
            .filter_map(|dto| {
                Some(ScreenerResult {
                    symbol: dto.symbol?,
                    company_name: dto.company_name.unwrap_or_default(),
                    market_cap: dto.market_cap,
                    sector: dto.sector,
                    industry: dto.industry,
                    price: dto.price,
                    beta: dto.beta,
                    exchange: dto.exchange_short_name.or(dto.exchange),
                })
            })
            .collect())
    }

    async fn analyst_estimates(
        &self,
        symbol: &Symbol,
        limit: usize,
        cancel: CancellationToken,
    ) -> Result<Vec<AnalystEstimateRow>, DataError> {
        let limit_str = limit.max(1).to_string();
        let body = self
            .get_json_text(
                ANALYST_ESTIMATES,
                &[
                    ("symbol", symbol.as_str()),
                    ("period", "annual"),
                    ("limit", &limit_str),
                ],
                cancel,
            )
            .await?;
        let rows: Vec<FmpAnalystEstimateDto> = Self::parse_vec(ANALYST_ESTIMATES, &body)?;
        Ok(rows
            .into_iter()
            .filter_map(|dto| {
                Some(AnalystEstimateRow {
                    symbol: dto.symbol.unwrap_or_else(|| symbol.0.clone()),
                    date: dto.date?,
                    estimated_revenue_avg: dto.revenue_avg,
                    estimated_revenue_low: dto.revenue_low,
                    estimated_revenue_high: dto.revenue_high,
                    estimated_eps_avg: dto.eps_avg,
                    estimated_eps_low: dto.eps_low,
                    estimated_eps_high: dto.eps_high,
                    number_analysts_estimated_revenue: dto.num_analysts_revenue,
                    number_analysts_estimated_eps: dto.num_analysts_eps,
                })
            })
            .collect())
    }

    async fn stock_news(
        &self,
        symbol: &Symbol,
        limit: usize,
        cancel: CancellationToken,
    ) -> Result<Vec<StockNewsItem>, DataError> {
        let limit_str = limit.max(1).to_string();
        let body = self
            .get_json_text(
                STOCK_NEWS,
                &[("symbols", symbol.as_str()), ("limit", &limit_str)],
                cancel,
            )
            .await?;
        let rows: Vec<FmpNewsDto> = Self::parse_vec(STOCK_NEWS, &body)?;
        Ok(rows
            .into_iter()
            .filter_map(|dto| {
                Some(StockNewsItem {
                    symbol: dto.symbol.unwrap_or_else(|| symbol.0.clone()),
                    published_date: dto.published_date.unwrap_or_default(),
                    title: dto.title?,
                    publisher: dto.publisher.or(dto.site),
                    url: dto.url,
                    text: dto.text.unwrap_or_default(),
                })
            })
            .collect())
    }

    async fn revenue_segmentation(
        &self,
        symbol: &Symbol,
        cancel: CancellationToken,
    ) -> Result<Vec<RevenueSegmentItem>, DataError> {
        let body = self
            .get_json_text(
                REVENUE_PRODUCT_SEGMENTATION,
                &[("symbol", symbol.as_str())],
                cancel,
            )
            .await?;
        let raw_list: Vec<Value> = Self::parse_vec(REVENUE_PRODUCT_SEGMENTATION, &body)?;
        let mut out = Vec::new();
        for item in raw_list {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let date = obj
                .get("date")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let fiscal_year = obj
                .get("fiscalYear")
                .and_then(|v| v.as_i64())
                .and_then(|y| i32::try_from(y).ok());
            if let Some(Value::Object(data_map)) = obj.get("data") {
                for (seg, val) in data_map {
                    if let Ok(Some(rev)) = serde_json::from_value::<Option<Decimal>>(val.clone()) {
                        out.push(RevenueSegmentItem {
                            fiscal_year,
                            date: date.clone(),
                            segment: seg.clone(),
                            revenue: rev,
                        });
                    }
                }
            }
        }
        Ok(out)
    }

    async fn earning_call_transcript(
        &self,
        symbol: &Symbol,
        year: i32,
        quarter: i32,
        cancel: CancellationToken,
    ) -> Result<Option<EarningsTranscript>, DataError> {
        let year_str = year.to_string();
        let q_str = quarter.to_string();
        let body = self
            .get_json_text(
                EARNING_CALL_TRANSCRIPT,
                &[
                    ("symbol", symbol.as_str()),
                    ("year", &year_str),
                    ("quarter", &q_str),
                ],
                cancel,
            )
            .await?;
        let rows: Vec<FmpTranscriptDto> = Self::parse_vec(EARNING_CALL_TRANSCRIPT, &body)?;
        Ok(rows.into_iter().next().and_then(|dto| {
            Some(EarningsTranscript {
                symbol: dto.symbol.unwrap_or_else(|| symbol.0.clone()),
                quarter: dto.quarter.unwrap_or(quarter),
                year: dto.year.unwrap_or(year),
                date: dto.date.unwrap_or_default(),
                content: dto.content?,
            })
        }))
    }
}
