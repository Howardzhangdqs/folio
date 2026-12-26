use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{Duration, NaiveDate, Utc};
use rust_decimal::Decimal;
use tokio_util::sync::CancellationToken;

use crate::fmp::error::DataError;
use crate::indicators::synthesize_intraday_for_market;
use crate::models::{
    AnalystEstimateRow, BalanceSheetRow, Candle, CandleInterval, CashFlowRow, CompanyProfile,
    EarningsTranscript, FinancialRatiosRow, FinancialStatements, HistoricalPriceRequest,
    IncomeStatementRow, KeyMetricsRow, MarketRegion, ProviderCapabilities, Quote,
    RevenueSegmentItem, ScreenerFilter, ScreenerResult, StatementRequest, StockNewsItem, Symbol,
    SymbolSearchHit,
};
use crate::provider::FinancialDataProvider;

#[derive(Debug, Clone)]
struct MockStockBundle {
    profile: CompanyProfile,
    quote: Quote,
    candles: Vec<Candle>,
    income: Vec<IncomeStatementRow>,
    balance: Vec<BalanceSheetRow>,
    cash_flow: Vec<CashFlowRow>,
    metrics: Vec<KeyMetricsRow>,
    ratios: Vec<FinancialRatiosRow>,
    estimates: Vec<AnalystEstimateRow>,
    news: Vec<StockNewsItem>,
    segments: Vec<RevenueSegmentItem>,
    transcript: EarningsTranscript,
}

/// 完全离线运行的模拟金融数据源（遵循 FMP AI Policy 合规开发红线，供开发期与自动化回归测试使用）。
#[derive(Debug, Clone)]
pub struct MockFinancialProvider {
    stocks: HashMap<String, MockStockBundle>,
}

impl Default for MockFinancialProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl MockFinancialProvider {
    pub fn new() -> Self {
        let mut stocks = HashMap::new();
        stocks.insert("NVDA".to_string(), build_nvda());
        stocks.insert("AAPL".to_string(), build_aapl());
        stocks.insert("MSFT".to_string(), build_msft());
        stocks.insert("AMD".to_string(), build_amd());
        stocks.insert("TSM".to_string(), build_tsm());
        stocks.insert("0700.HK".to_string(), build_tencent_hk());
        stocks.insert("9988.HK".to_string(), build_alibaba_hk());
        stocks.insert("3690.HK".to_string(), build_meituan_hk());
        stocks.insert("1810.HK".to_string(), build_xiaomi_hk());
        stocks.insert("600519.SS".to_string(), build_moutai_cn());
        stocks.insert("601318.SS".to_string(), build_pingan_cn());
        stocks.insert("600036.SS".to_string(), build_cmb_cn());
        stocks.insert("601398.SS".to_string(), build_icbc_cn());
        stocks.insert("300750.SZ".to_string(), build_catl_cn());
        Self { stocks }
    }

    fn get_bundle(&self, symbol: &Symbol, endpoint: &str) -> Result<&MockStockBundle, DataError> {
        self.stocks
            .get(&symbol.0)
            .ok_or_else(|| DataError::EmptyResponse {
                endpoint: endpoint.to_string(),
                symbol: symbol.0.clone(),
            })
    }
}

#[async_trait]
impl FinancialDataProvider for MockFinancialProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities::mock()
    }

    async fn search(
        &self,
        query: &str,
        cancel: CancellationToken,
    ) -> Result<Vec<SymbolSearchHit>, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        let q = query.trim().to_uppercase();
        let mut hits: Vec<SymbolSearchHit> = self
            .stocks
            .values()
            .filter(|b| {
                q.is_empty()
                    || b.profile.symbol.contains(&q)
                    || b.profile.company_name.to_uppercase().contains(&q)
                    || b.profile
                        .sector
                        .as_deref()
                        .unwrap_or("")
                        .to_uppercase()
                        .contains(&q)
            })
            .map(|b| SymbolSearchHit {
                symbol: b.profile.symbol.clone(),
                name: b.profile.company_name.clone(),
                currency: Some(b.profile.currency.clone()),
                exchange: b.profile.exchange.clone(),
                source: "MockFMP".to_string(),
            })
            .collect();
        hits.sort_by(|a, b| a.symbol.cmp(&b.symbol));
        Ok(hits)
    }

    async fn quote(&self, symbol: &Symbol, cancel: CancellationToken) -> Result<Quote, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        Ok(self.get_bundle(symbol, "quote")?.quote.clone())
    }

    async fn company_profile(
        &self,
        symbol: &Symbol,
        cancel: CancellationToken,
    ) -> Result<CompanyProfile, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        Ok(self.get_bundle(symbol, "profile")?.profile.clone())
    }

    async fn historical_prices(
        &self,
        request: HistoricalPriceRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<Candle>, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        let bundle = self.get_bundle(&request.symbol, "historical-price-eod/full")?;
        let mut candles = if matches!(request.interval, CandleInterval::FiveMin) {
            let region = MarketRegion::detect(
                request.symbol.as_str(),
                bundle.quote.exchange.as_deref(),
                Some(bundle.profile.currency.as_str()),
            );
            synthesize_intraday_for_market(&bundle.candles, Some(&bundle.quote), 5, region)
        } else {
            bundle.candles.clone()
        };
        let from_day = request.from.as_deref().map(|s| s.get(..10).unwrap_or(s));
        let to_day = request.to.as_deref().map(|s| s.get(..10).unwrap_or(s));
        if from_day.is_some() || to_day.is_some() {
            candles.retain(|c| {
                let c_day = c.date.get(..10).unwrap_or(&c.date);
                let ge_from = from_day.is_none_or(|f| c_day >= f);
                let le_to = to_day.is_none_or(|t| c_day <= t);
                ge_from && le_to
            });
        }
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
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        let bundle = self.get_bundle(&request.symbol, "income-statement")?;
        Ok(bundle
            .income
            .iter()
            .take(request.limit.max(1))
            .cloned()
            .collect())
    }

    async fn balance_sheets(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<BalanceSheetRow>, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        let bundle = self.get_bundle(&request.symbol, "balance-sheet-statement")?;
        Ok(bundle
            .balance
            .iter()
            .take(request.limit.max(1))
            .cloned()
            .collect())
    }

    async fn cash_flows(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<CashFlowRow>, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        let bundle = self.get_bundle(&request.symbol, "cash-flow-statement")?;
        Ok(bundle
            .cash_flow
            .iter()
            .take(request.limit.max(1))
            .cloned()
            .collect())
    }

    async fn key_metrics(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<KeyMetricsRow>, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        let bundle = self.get_bundle(&request.symbol, "key-metrics")?;
        Ok(bundle
            .metrics
            .iter()
            .take(request.limit.max(1))
            .cloned()
            .collect())
    }

    async fn financial_ratios(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<FinancialRatiosRow>, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        let bundle = self.get_bundle(&request.symbol, "ratios")?;
        Ok(bundle
            .ratios
            .iter()
            .take(request.limit.max(1))
            .cloned()
            .collect())
    }

    async fn financial_statements(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<FinancialStatements, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        let bundle = self.get_bundle(&request.symbol, "financial-statements")?;
        let lim = request.limit.max(1);
        Ok(FinancialStatements {
            symbol: request.symbol.0,
            period: request.period,
            income_statements: bundle.income.iter().take(lim).cloned().collect(),
            balance_sheets: bundle.balance.iter().take(lim).cloned().collect(),
            cash_flows: bundle.cash_flow.iter().take(lim).cloned().collect(),
            key_metrics: bundle.metrics.iter().take(lim).cloned().collect(),
            ratios: bundle.ratios.iter().take(lim).cloned().collect(),
            source: "MockFMP".to_string(),
            retrieved_at: Utc::now(),
        })
    }

    async fn screen_stocks(
        &self,
        filter: ScreenerFilter,
        cancel: CancellationToken,
    ) -> Result<Vec<ScreenerResult>, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        let mut results: Vec<ScreenerResult> = self
            .stocks
            .values()
            .filter(|b| {
                if let Some(sec) = &filter.sector
                    && !b
                        .profile
                        .sector
                        .as_deref()
                        .unwrap_or("")
                        .eq_ignore_ascii_case(sec)
                {
                    return false;
                }
                if let Some(ex) = &filter.exchange
                    && !b
                        .profile
                        .exchange
                        .as_deref()
                        .unwrap_or("")
                        .eq_ignore_ascii_case(ex)
                {
                    return false;
                }
                if let Some(min_mc) = filter.market_cap_more_than
                    && b.quote.market_cap.unwrap_or(Decimal::ZERO) < Decimal::from(min_mc)
                {
                    return false;
                }
                true
            })
            .map(|b| ScreenerResult {
                symbol: b.profile.symbol.clone(),
                company_name: b.profile.company_name.clone(),
                market_cap: b.quote.market_cap,
                sector: b.profile.sector.clone(),
                industry: b.profile.industry.clone(),
                price: Some(b.quote.price),
                beta: b.profile.beta,
                exchange: b.profile.exchange.clone(),
            })
            .collect();
        results.sort_by_key(|a| std::cmp::Reverse(a.market_cap));
        if let Some(lim) = filter.limit {
            results.truncate(lim);
        }
        Ok(results)
    }

    async fn analyst_estimates(
        &self,
        symbol: &Symbol,
        limit: usize,
        cancel: CancellationToken,
    ) -> Result<Vec<AnalystEstimateRow>, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        let bundle = self.get_bundle(symbol, "analyst-estimates")?;
        Ok(bundle
            .estimates
            .iter()
            .take(limit.max(1))
            .cloned()
            .collect())
    }

    async fn stock_news(
        &self,
        symbol: &Symbol,
        limit: usize,
        cancel: CancellationToken,
    ) -> Result<Vec<StockNewsItem>, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        let bundle = self.get_bundle(symbol, "news/stock")?;
        Ok(bundle.news.iter().take(limit.max(1)).cloned().collect())
    }

    async fn revenue_segmentation(
        &self,
        symbol: &Symbol,
        cancel: CancellationToken,
    ) -> Result<Vec<RevenueSegmentItem>, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        Ok(self
            .get_bundle(symbol, "revenue-product-segmentation")?
            .segments
            .clone())
    }

    async fn earning_call_transcript(
        &self,
        symbol: &Symbol,
        _year: i32,
        _quarter: i32,
        cancel: CancellationToken,
    ) -> Result<Option<EarningsTranscript>, DataError> {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        Ok(Some(
            self.get_bundle(symbol, "earning-call-transcript")?
                .transcript
                .clone(),
        ))
    }
}

fn dec(val: &str) -> Decimal {
    val.parse::<Decimal>().unwrap_or(Decimal::ZERO)
}

fn generate_candles(
    start_price: f64,
    drift: f64,
    vol: f64,
    phase: f64,
    count: usize,
) -> Vec<Candle> {
    let mut out = Vec::with_capacity(count);
    let mut price = start_price;
    let start_date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    let mut day_offset = 0i64;

    for i in 0..count {
        // 跳过周末
        loop {
            let d = start_date + Duration::days(day_offset);
            let wd = d.format("%u").to_string();
            if wd != "6" && wd != "7" {
                let wave = ((i as f64) * 0.27 + phase).sin() * vol
                    + ((i as f64) * 0.11 + phase * 1.7).cos() * (vol * 0.6);
                let open = price;
                let close = (open * (1.0 + drift + wave)).max(5.0);
                let high = open.max(close) * (1.0 + vol * 0.45);
                let low = open.min(close) * (1.0 - vol * 0.42);
                let volume = 25_000_000 + ((i as i64 * 1_732_451) % 35_000_000);
                let change = close - open;
                let change_pct = if open > 0.0 {
                    (change / open) * 100.0
                } else {
                    0.0
                };
                out.push(Candle {
                    date: d.format("%Y-%m-%d").to_string(),
                    open: Decimal::from_f64_retain(open).unwrap().round_dp(2),
                    high: Decimal::from_f64_retain(high).unwrap().round_dp(2),
                    low: Decimal::from_f64_retain(low).unwrap().round_dp(2),
                    close: Decimal::from_f64_retain(close).unwrap().round_dp(2),
                    volume,
                    change: Some(Decimal::from_f64_retain(change).unwrap().round_dp(2)),
                    change_percent: Some(change_pct),
                });
                price = close;
                day_offset += 1;
                break;
            }
            day_offset += 1;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn make_bundle(
    symbol: &str,
    company_name: &str,
    exchange: &str,
    currency: &str,
    country: &str,
    sector: &str,
    industry: &str,
    ceo: &str,
    beta: f64,
    start_price: f64,
    drift: f64,
    phase: f64,
    market_cap_b: i64,
    shares_m: i64,
    revs_b: [i64; 4],
    gm_pct: f64,
    om_pct: f64,
    fcf_b: [i64; 4],
    cash_b: i64,
    debt_b: i64,
    pe: f64,
    ev_ebitda: f64,
    description: &str,
) -> MockStockBundle {
    let now = Utc::now();
    let candles = generate_candles(start_price, drift * (120.0 / 750.0), 0.018, phase, 750);
    let last = candles.last().unwrap();
    let prev = &candles[candles.len() - 2];
    let price = last.close;
    let change = price - prev.close;
    let change_pct = last.change_percent.unwrap_or(1.1);

    let profile = CompanyProfile {
        symbol: symbol.to_string(),
        company_name: company_name.to_string(),
        currency: currency.to_string(),
        exchange: Some(exchange.to_string()),
        sector: Some(sector.to_string()),
        industry: Some(industry.to_string()),
        country: Some(country.to_string()),
        website: Some(format!("https://www.{}.com", symbol.to_lowercase())),
        ceo: Some(ceo.to_string()),
        full_time_employees: Some(36_000),
        market_cap: Some(Decimal::from(market_cap_b * 1_000_000_000)),
        price: Some(price),
        beta: Some(beta),
        description: Some(description.to_string()),
        ipo_date: Some("1999-01-22".to_string()),
        source: "MockFMP".to_string(),
        endpoint: "profile".to_string(),
        retrieved_at: now,
    };

    let quote = Quote {
        symbol: symbol.to_string(),
        name: Some(company_name.to_string()),
        price,
        change: Some(change),
        change_percent: Some(change_pct),
        day_low: Some(last.low),
        day_high: Some(last.high),
        year_low: candles.iter().map(|c| c.low).min(),
        year_high: candles.iter().map(|c| c.high).max(),
        market_cap: Some(Decimal::from(market_cap_b * 1_000_000_000)),
        volume: Some(last.volume),
        avg_volume: Some(38_500_000),
        open: Some(last.open),
        previous_close: Some(prev.close),
        exchange: Some(exchange.to_string()),
        currency: currency.to_string(),
        source: "MockFMP".to_string(),
        endpoint: "quote".to_string(),
        retrieved_at: now,
    };

    let years = [2025, 2024, 2023, 2022];
    let mut income = Vec::new();
    let mut balance = Vec::new();
    let mut cash_flow = Vec::new();
    let mut metrics = Vec::new();
    let mut ratios = Vec::new();

    for (idx, yr) in years.iter().enumerate() {
        let rev = Decimal::from(revs_b[idx] * 1_000_000_000);
        let gp = (rev * Decimal::from_f64_retain(gm_pct / 100.0).unwrap()).round_dp(0);
        let cost = rev - gp;
        let op_inc = (rev * Decimal::from_f64_retain(om_pct / 100.0).unwrap()).round_dp(0);
        let opex = gp - op_inc;
        let rd = (opex * dec("0.65")).round_dp(0);
        let net_inc = (op_inc * dec("0.84")).round_dp(0);
        let ebitda = (op_inc * dec("1.08")).round_dp(0);
        let shares = shares_m * 1_000_000;
        let eps = (net_inc / Decimal::from(shares)).round_dp(2);
        let date = format!("{yr}-01-31");

        income.push(IncomeStatementRow {
            date: date.clone(),
            symbol: symbol.to_string(),
            reported_currency: currency.to_string(),
            fiscal_year: Some(*yr),
            period: "FY".to_string(),
            revenue: Some(rev),
            cost_of_revenue: Some(cost),
            gross_profit: Some(gp),
            research_and_development_expenses: Some(rd),
            operating_expenses: Some(opex),
            operating_income: Some(op_inc),
            net_income: Some(net_inc),
            ebitda: Some(ebitda),
            eps: Some(eps),
            eps_diluted: Some(eps),
            weighted_average_shs_out_dil: Some(shares),
        });

        let cash = Decimal::from((cash_b - idx as i64 * 4).max(4) * 1_000_000_000);
        let debt = Decimal::from(debt_b * 1_000_000_000);
        let equity = cash + rev * dec("0.45");
        balance.push(BalanceSheetRow {
            date: date.clone(),
            symbol: symbol.to_string(),
            reported_currency: currency.to_string(),
            fiscal_year: Some(*yr),
            period: "FY".to_string(),
            cash_and_cash_equivalents: Some(cash / dec("2")),
            short_term_investments: Some(cash / dec("2")),
            total_current_assets: Some(cash + rev * dec("0.22")),
            total_assets: Some(equity + debt + rev * dec("0.2")),
            total_current_liabilities: Some(rev * dec("0.18")),
            short_term_debt: Some(debt * dec("0.15")),
            long_term_debt: Some(debt * dec("0.85")),
            total_debt: Some(debt),
            total_liabilities: Some(debt + rev * dec("0.22")),
            total_stockholders_equity: Some(equity),
        });

        let fcf = Decimal::from(fcf_b[idx] * 1_000_000_000);
        let capex = (fcf * dec("0.12")).round_dp(0);
        cash_flow.push(CashFlowRow {
            date: date.clone(),
            symbol: symbol.to_string(),
            reported_currency: currency.to_string(),
            fiscal_year: Some(*yr),
            period: "FY".to_string(),
            operating_cash_flow: Some(fcf + capex),
            capital_expenditure: Some(-capex),
            free_cash_flow: Some(fcf),
            dividends_paid: Some(-(fcf * dec("0.08")).round_dp(0)),
            common_stock_repurchased: Some(-(fcf * dec("0.32")).round_dp(0)),
            depreciation_and_amortization: Some((ebitda - op_inc).max(Decimal::ZERO)),
        });

        metrics.push(KeyMetricsRow {
            date: date.clone(),
            symbol: symbol.to_string(),
            period: "FY".to_string(),
            fiscal_year: Some(*yr),
            market_cap: Some(Decimal::from(market_cap_b * 1_000_000_000)),
            enterprise_value: Some(Decimal::from(market_cap_b * 1_000_000_000) + debt - cash),
            pe_ratio: Some(pe + idx as f64 * 1.8),
            ev_to_ebitda: Some(ev_ebitda + idx as f64 * 1.4),
            price_to_sales_ratio: Some((market_cap_b as f64) / (revs_b[idx].max(1) as f64)),
            pb_ratio: Some(8.5),
            free_cash_flow_yield: Some((fcf_b[idx] as f64) / (market_cap_b.max(1) as f64)),
            roe: Some(0.42 - idx as f64 * 0.04),
            roic: Some(0.36 - idx as f64 * 0.03),
        });

        ratios.push(FinancialRatiosRow {
            date,
            symbol: symbol.to_string(),
            period: "FY".to_string(),
            fiscal_year: Some(*yr),
            gross_profit_margin: Some(gm_pct / 100.0),
            operating_profit_margin: Some(om_pct / 100.0),
            net_profit_margin: Some((om_pct * 0.84) / 100.0),
            current_ratio: Some(2.85),
            debt_to_equity_ratio: Some(0.24),
            asset_turnover: Some(1.18),
        });
    }

    let estimates = vec![
        AnalystEstimateRow {
            symbol: symbol.to_string(),
            date: "2027-01-31".to_string(),
            estimated_revenue_avg: Some(Decimal::from((revs_b[0] * 128 / 100) * 1_000_000_000)),
            estimated_revenue_low: Some(Decimal::from((revs_b[0] * 118 / 100) * 1_000_000_000)),
            estimated_revenue_high: Some(Decimal::from((revs_b[0] * 138 / 100) * 1_000_000_000)),
            estimated_eps_avg: Some(
                (income[0].eps.unwrap_or(dec("3.0")) * dec("1.30")).round_dp(2),
            ),
            estimated_eps_low: Some(
                (income[0].eps.unwrap_or(dec("3.0")) * dec("1.18")).round_dp(2),
            ),
            estimated_eps_high: Some(
                (income[0].eps.unwrap_or(dec("3.0")) * dec("1.42")).round_dp(2),
            ),
            number_analysts_estimated_revenue: Some(42),
            number_analysts_estimated_eps: Some(44),
        },
        AnalystEstimateRow {
            symbol: symbol.to_string(),
            date: "2028-01-31".to_string(),
            estimated_revenue_avg: Some(Decimal::from((revs_b[0] * 155 / 100) * 1_000_000_000)),
            estimated_revenue_low: Some(Decimal::from((revs_b[0] * 140 / 100) * 1_000_000_000)),
            estimated_revenue_high: Some(Decimal::from((revs_b[0] * 172 / 100) * 1_000_000_000)),
            estimated_eps_avg: Some(
                (income[0].eps.unwrap_or(dec("3.0")) * dec("1.58")).round_dp(2),
            ),
            estimated_eps_low: Some(
                (income[0].eps.unwrap_or(dec("3.0")) * dec("1.42")).round_dp(2),
            ),
            estimated_eps_high: Some(
                (income[0].eps.unwrap_or(dec("3.0")) * dec("1.75")).round_dp(2),
            ),
            number_analysts_estimated_revenue: Some(36),
            number_analysts_estimated_eps: Some(38),
        },
    ];

    let news = vec![
        StockNewsItem {
            symbol: symbol.to_string(),
            published_date: "2026-12-03 08:30:00".to_string(),
            title: format!(
                "{company_name} expands next-generation platform capacity for enterprise AI workloads"
            ),
            publisher: Some("Folio Mock Wire".to_string()),
            url: Some(format!(
                "https://example.com/news/{}/capacity",
                symbol.to_lowercase()
            )),
            text: format!(
                "Simulated research wire coverage noting resilient gross margin execution and strong hyperscaler demand for {symbol}."
            ),
        },
        StockNewsItem {
            symbol: symbol.to_string(),
            published_date: "2026-11-21 16:05:00".to_string(),
            title: format!(
                "{symbol} quarterly institutional positioning and capex guidance review"
            ),
            publisher: Some("Market Desk Mock".to_string()),
            url: Some(format!(
                "https://example.com/news/{}/guidance",
                symbol.to_lowercase()
            )),
            text: format!(
                "Institutional analysts reviewed free cash flow conversion and capital allocation discipline at {company_name}."
            ),
        },
    ];

    let segments = vec![
        RevenueSegmentItem {
            fiscal_year: Some(2025),
            date: "2025-01-31".to_string(),
            segment: "Core Platform / Data Center".to_string(),
            revenue: (income[0].revenue.unwrap() * dec("0.72")).round_dp(0),
        },
        RevenueSegmentItem {
            fiscal_year: Some(2025),
            date: "2025-01-31".to_string(),
            segment: "Client & Ecosystem".to_string(),
            revenue: (income[0].revenue.unwrap() * dec("0.28")).round_dp(0),
        },
    ];

    let transcript = EarningsTranscript {
        symbol: symbol.to_string(),
        quarter: 4,
        year: 2025,
        date: "2025-02-26".to_string(),
        content: format!(
            "[Mock Earnings Transcript] {company_name} management highlighted sustained customer demand, disciplined operating leverage, and multi-year product roadmap visibility."
        ),
    };

    MockStockBundle {
        profile,
        quote,
        candles,
        income,
        balance,
        cash_flow,
        metrics,
        ratios,
        estimates,
        news,
        segments,
        transcript,
    }
}

fn build_nvda() -> MockStockBundle {
    make_bundle(
        "NVDA",
        "NVIDIA Corporation",
        "NASDAQ",
        "USD",
        "US",
        "Technology",
        "Semiconductors",
        "Jensen Huang",
        1.64,
        118.0,
        0.0022,
        0.4,
        3480,
        24_500,
        [131, 61, 27, 27],
        75.0,
        62.4,
        [72, 27, 4, 8],
        43,
        10,
        46.5,
        38.2,
        "NVIDIA designs accelerated computing GPUs, networking fabrics, and full-stack CUDA AI software platforms.",
    )
}

fn build_aapl() -> MockStockBundle {
    make_bundle(
        "AAPL",
        "Apple Inc.",
        "NASDAQ",
        "USD",
        "US",
        "Technology",
        "Consumer Electronics",
        "Tim Cook",
        1.22,
        212.0,
        0.0011,
        1.2,
        3520,
        15_200,
        [395, 383, 394, 366],
        46.2,
        31.5,
        [108, 100, 111, 93],
        65,
        98,
        33.4,
        25.6,
        "Apple designs consumer hardware devices, silicon, operating systems, and high-margin recurring digital services.",
    )
}

fn build_msft() -> MockStockBundle {
    make_bundle(
        "MSFT",
        "Microsoft Corporation",
        "NASDAQ",
        "USD",
        "US",
        "Technology",
        "Software - Infrastructure",
        "Satya Nadella",
        0.92,
        405.0,
        0.0010,
        2.1,
        3210,
        7_430,
        [262, 245, 212, 198],
        69.5,
        44.8,
        [74, 65, 59, 65],
        78,
        64,
        34.2,
        24.9,
        "Microsoft develops cloud computing (Azure), productivity software, developer tools, and enterprise AI copilots.",
    )
}

fn build_amd() -> MockStockBundle {
    make_bundle(
        "AMD",
        "Advanced Micro Devices, Inc.",
        "NASDAQ",
        "USD",
        "US",
        "Technology",
        "Semiconductors",
        "Lisa Su",
        1.68,
        142.0,
        0.0015,
        3.0,
        248,
        1_620,
        [27, 23, 24, 16],
        49.8,
        19.5,
        [4, 2, 3, 3],
        5,
        2,
        42.0,
        31.5,
        "AMD designs high-performance x86 CPUs, data center AI accelerators, and adaptive embedded SoCs.",
    )
}

fn build_tsm() -> MockStockBundle {
    make_bundle(
        "TSM",
        "Taiwan Semiconductor Manufacturing",
        "NYSE",
        "USD",
        "US",
        "Technology",
        "Semiconductors",
        "C. C. Wei",
        1.18,
        172.0,
        0.0016,
        4.2,
        960,
        5_180,
        [90, 69, 73, 57],
        56.1,
        45.2,
        [28, 19, 25, 16],
        64,
        30,
        27.4,
        16.8,
        "TSMC is the world's leading dedicated semiconductor foundry across leading-edge logic and advanced packaging.",
    )
}

fn build_tencent_hk() -> MockStockBundle {
    make_bundle(
        "0700.HK",
        "腾讯控股",
        "HKSE",
        "HKD",
        "HK",
        "Communication Services",
        "Internet Content & Information",
        "马化腾",
        0.95,
        386.0,
        0.0014,
        1.7,
        3850,
        9_280,
        [660, 609, 555, 560],
        52.8,
        31.6,
        [185, 166, 128, 118],
        410,
        340,
        18.6,
        13.2,
        "腾讯控股是中国领先的互联网科技平台，覆盖社交通讯（微信/QQ）、数字内容游戏、金融科技与企业云服务。",
    )
}

fn build_alibaba_hk() -> MockStockBundle {
    make_bundle(
        "9988.HK",
        "阿里巴巴-W",
        "HKSE",
        "HKD",
        "HK",
        "Consumer Cyclical",
        "Internet Retail",
        "吴泳铭",
        1.08,
        96.0,
        0.0011,
        2.9,
        1920,
        19_100,
        [996, 941, 868, 853],
        38.5,
        15.2,
        [142, 156, 171, 98],
        580,
        210,
        14.8,
        9.6,
        "阿里巴巴集团聚焦电商核心零售与阿里云基础设施及通义千问大模型生态。",
    )
}

fn build_meituan_hk() -> MockStockBundle {
    make_bundle(
        "3690.HK",
        "美团-W",
        "HKSE",
        "HKD",
        "HK",
        "Consumer Cyclical",
        "Internet Retail",
        "王兴",
        1.12,
        142.0,
        0.0014,
        2.6,
        980,
        6_100,
        [338, 277, 220, 179],
        38.4,
        11.2,
        [48, 36, 22, 14],
        165,
        45,
        21.5,
        15.8,
        "美团是中国领先的生活服务电子商务平台，业务涵盖餐饮外卖、到店酒旅与即时零售。",
    )
}

fn build_xiaomi_hk() -> MockStockBundle {
    make_bundle(
        "1810.HK",
        "小米集团-W",
        "HKSE",
        "HKD",
        "HK",
        "Technology",
        "Consumer Electronics",
        "雷军",
        1.25,
        28.5,
        0.0016,
        3.4,
        820,
        24_950,
        [366, 271, 280, 328],
        21.2,
        7.8,
        [32, 24, 18, 15],
        155,
        32,
        26.4,
        18.2,
        "小米集团是以智能手机、AIoT 生态及智能电动汽车为核心的人车家全生态科技企业。",
    )
}

fn build_moutai_cn() -> MockStockBundle {
    make_bundle(
        "600519.SS",
        "贵州茅台",
        "SSE",
        "CNY",
        "CN",
        "Consumer Defensive",
        "Beverages - Wineries & Distilleries",
        "张德芹",
        0.62,
        1485.0,
        0.0008,
        0.9,
        1960,
        1_256,
        [174, 150, 127, 109],
        91.9,
        68.4,
        [86, 74, 62, 54],
        180,
        0,
        22.4,
        16.1,
        "贵州茅台是中国高端酱香型白酒龙头企业，拥有极强品牌壁垒、高毛利率与充沛自由现金流。",
    )
}

fn build_pingan_cn() -> MockStockBundle {
    make_bundle(
        "601318.SS",
        "中国平安",
        "SSE",
        "CNY",
        "CN",
        "Financial Services",
        "Insurance - Diversified",
        "马明哲",
        0.85,
        52.8,
        0.0010,
        1.8,
        960,
        18_210,
        [1028, 914, 875, 1180],
        34.0,
        16.5,
        [128, 112, 98, 105],
        420,
        180,
        8.2,
        6.4,
        "中国平安是以寿险、财险、银行及金融科技为核心的综合金融服务集团。",
    )
}

fn build_cmb_cn() -> MockStockBundle {
    make_bundle(
        "600036.SS",
        "招商银行",
        "SSE",
        "CNY",
        "CN",
        "Financial Services",
        "Banks - Regional",
        "王良",
        0.78,
        39.4,
        0.0009,
        1.4,
        995,
        25_220,
        [337, 339, 345, 331],
        62.0,
        44.0,
        [148, 145, 138, 122],
        680,
        140,
        6.8,
        5.5,
        "招商银行是中国领先的股份制商业银行，在零售银行与财富管理领域具备显著竞争优势。",
    )
}

fn build_icbc_cn() -> MockStockBundle {
    make_bundle(
        "601398.SS",
        "工商银行",
        "SSE",
        "CNY",
        "CN",
        "Financial Services",
        "Banks - Diversified",
        "廖林",
        0.52,
        6.45,
        0.0007,
        0.8,
        2310,
        356_406,
        [821, 843, 918, 943],
        58.0,
        42.0,
        [365, 360, 355, 342],
        2100,
        480,
        6.3,
        5.1,
        "中国工商银行是全球资产规模最大的商业银行之一，提供公司银行、个人金融与资金运营服务。",
    )
}

fn build_catl_cn() -> MockStockBundle {
    make_bundle(
        "300750.SZ",
        "宁德时代",
        "SZSE",
        "CNY",
        "CN",
        "Industrials",
        "Electrical Equipment & Parts",
        "曾毓群",
        1.15,
        238.0,
        0.0013,
        3.6,
        1120,
        4_403,
        [362, 401, 328, 130],
        24.6,
        14.8,
        [58, 49, 28, 12],
        290,
        125,
        20.8,
        12.4,
        "宁德时代是全球领先的新能源动力电池与储能系统制造商，具备深厚电化学研发与规模化制造壁垒。",
    )
}
