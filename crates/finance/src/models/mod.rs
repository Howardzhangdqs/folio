use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// 强类型股票代码封装，统一大写规整。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Symbol(pub String);

impl Symbol {
    pub fn new(raw: &str) -> Self {
        Self(raw.trim().to_uppercase())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Symbol {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl std::fmt::Display for Symbol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// 市场区域分类（用于港股/A股/美股筛选与涨跌主题色自动联动）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarketRegion {
    Us,
    Hk,
    Cn,
}

impl MarketRegion {
    /// 根据股票代码后缀、交易所名称或币种识别所属市场（美股 / 港股 / A股）。
    pub fn detect(symbol: &str, exchange: Option<&str>, currency: Option<&str>) -> Self {
        let sym = symbol.trim().to_ascii_uppercase();
        if sym.ends_with(".SS")
            || sym.ends_with(".SH")
            || sym.ends_with(".SZ")
            || sym.ends_with(".BJ")
        {
            return Self::Cn;
        }
        if sym.ends_with(".HK") {
            return Self::Hk;
        }

        if let Some(ex) = exchange {
            let ex_up = ex.trim().to_ascii_uppercase();
            if matches!(
                ex_up.as_str(),
                "SSE" | "SHH" | "SZSE" | "SHZ" | "BSE" | "SHANGHAI" | "SHENZHEN"
            ) || ex_up.contains("SHANGHAI")
                || ex_up.contains("SHENZHEN")
            {
                return Self::Cn;
            }
            if matches!(ex_up.as_str(), "HKSE" | "HKEX" | "HKG" | "HONG KONG")
                || ex_up.contains("HONG KONG")
            {
                return Self::Hk;
            }
        }

        if let Some(cur) = currency {
            let cur_up = cur.trim().to_ascii_uppercase();
            if matches!(cur_up.as_str(), "CNY" | "RMB" | "CNH") {
                return Self::Cn;
            }
            if cur_up == "HKD" {
                return Self::Hk;
            }
        }

        Self::Us
    }

    /// A 股与港股遵循红涨绿跌；美股遵循绿涨红跌。
    pub fn is_red_up(self) -> bool {
        matches!(self, Self::Cn | Self::Hk)
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Us => "美股",
            Self::Hk => "港股",
            Self::Cn => "A股",
        }
    }

    pub fn short_tag(symbol: &str, exchange: Option<&str>, currency: Option<&str>) -> &'static str {
        let sym = symbol.trim().to_ascii_uppercase();
        if sym.ends_with(".SS") || sym.ends_with(".SH") {
            return "SH";
        }
        if sym.ends_with(".SZ") {
            return "SZ";
        }
        if sym.ends_with(".BJ") {
            return "BJ";
        }
        if sym.ends_with(".HK") {
            return "HK";
        }
        match Self::detect(symbol, exchange, currency) {
            Self::Cn => "CN",
            Self::Hk => "HK",
            Self::Us => "US",
        }
    }

    pub fn default_currency_symbol(self) -> &'static str {
        match self {
            Self::Us => "$",
            Self::Hk => "HK$",
            Self::Cn => "¥",
        }
    }
}

pub fn currency_symbol(currency: &str) -> &'static str {
    match currency.trim().to_ascii_uppercase().as_str() {
        "HKD" => "HK$",
        "CNY" | "RMB" | "CNH" => "¥",
        _ => "$",
    }
}

/// 常见上证、深证及港股代表性标的的中文简称映射。
/// 当外部数据源仅返回英文全称时，用于终端侧栏、顶栏与图表标题的紧凑本地化展示。
pub fn localized_display_name(symbol: &str) -> Option<&'static str> {
    match symbol.trim().to_ascii_uppercase().as_str() {
        // 上证主板 / 科创板
        "600519.SS" => Some("贵州茅台"),
        "601318.SS" => Some("中国平安"),
        "600036.SS" => Some("招商银行"),
        "601398.SS" => Some("工商银行"),
        "601939.SS" => Some("建设银行"),
        "601288.SS" => Some("农业银行"),
        "601988.SS" => Some("中国银行"),
        "601328.SS" => Some("交通银行"),
        "601166.SS" => Some("兴业银行"),
        "601857.SS" => Some("中国石油"),
        "600028.SS" => Some("中国石化"),
        "601088.SS" => Some("中国神华"),
        "600900.SS" => Some("长江电力"),
        "600941.SS" => Some("中国移动"),
        "601899.SS" => Some("紫金矿业"),
        "688981.SS" => Some("中芯国际"),
        "688256.SS" => Some("寒武纪"),
        "600276.SS" => Some("恒瑞医药"),
        "603259.SS" => Some("药明康德"),
        // 深证主板 / 创业板
        "300750.SZ" => Some("宁德时代"),
        "002594.SZ" => Some("比亚迪"),
        "000001.SZ" => Some("平安银行"),
        "000858.SZ" => Some("五粮液"),
        "000333.SZ" => Some("美的集团"),
        "000651.SZ" => Some("格力电器"),
        "002475.SZ" => Some("立讯精密"),
        "300059.SZ" => Some("东方财富"),
        "300760.SZ" => Some("迈瑞医疗"),
        // 港股主板
        "0700.HK" => Some("腾讯控股"),
        "9988.HK" => Some("阿里巴巴-W"),
        "3690.HK" => Some("美团-W"),
        "1810.HK" => Some("小米集团-W"),
        "9618.HK" => Some("京东集团-SW"),
        "9999.HK" => Some("网易-S"),
        "9888.HK" => Some("百度集团-SW"),
        "1024.HK" => Some("快手-W"),
        "0981.HK" => Some("中芯国际"),
        "1211.HK" => Some("比亚迪股份"),
        "0941.HK" => Some("中国移动"),
        "0005.HK" => Some("汇丰控股"),
        "1299.HK" => Some("友邦保险"),
        "0388.HK" => Some("香港交易所"),
        "2015.HK" => Some("理想汽车-W"),
        "9866.HK" => Some("蔚来-SW"),
        "9868.HK" => Some("小鹏汽车-W"),
        _ => None,
    }
}

/// 金融数值与证据链溯源记录，区分真实行情/历史财报/模型估算/用户假设。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataOriginKind {
    LiveQuote,
    HistoricalFiling,
    ModelEstimate,
    UserAssumption,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceRef {
    pub id: String,
    pub symbol: String,
    pub metric: String,
    pub value_text: String,
    pub currency: Option<String>,
    pub period: Option<String>,
    pub fiscal_year: Option<i32>,
    pub formula: Option<String>,
    pub source: String,
    pub endpoint: String,
    pub origin_kind: DataOriginKind,
    pub retrieved_at: DateTime<Utc>,
}

/// FMP 订阅档位识别与限流基线。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FmpTier {
    Mock,
    Basic,
    Starter,
    Premium,
    Ultimate,
    Unknown,
}

impl FmpTier {
    pub fn max_requests_per_minute(&self) -> u32 {
        match self {
            Self::Mock => 10_000,
            Self::Basic => 30, // 日限 250 次，分钟并发做保守平滑保护
            Self::Starter => 300,
            Self::Premium => 750,
            Self::Ultimate => 3_000,
            Self::Unknown => 60,
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Mock => "Mock Demo Dataset",
            Self::Basic => "FMP Basic (250 req/day)",
            Self::Starter => "FMP Starter (300 req/min)",
            Self::Premium => "FMP Premium (750 req/min)",
            Self::Ultimate => "FMP Ultimate (3,000 req/min)",
            Self::Unknown => "FMP (Detecting Tier)",
        }
    }
}

/// 动态能力探测状态，记录已确认可用与 403 不可用的端点。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    pub provider_name: String,
    pub tier: FmpTier,
    pub verified: bool,
    pub available_endpoints: BTreeSet<String>,
    pub unavailable_endpoints: BTreeSet<String>,
    pub last_probed_at: Option<DateTime<Utc>>,
}

impl ProviderCapabilities {
    pub fn mock() -> Self {
        let mut available = BTreeSet::new();
        for ep in crate::fmp::endpoints::ALL_SUPPORTED_ENDPOINTS {
            available.insert(ep.to_string());
        }
        Self {
            provider_name: "MockFinancialProvider".to_string(),
            tier: FmpTier::Mock,
            verified: true,
            available_endpoints: available,
            unavailable_endpoints: BTreeSet::new(),
            last_probed_at: Some(Utc::now()),
        }
    }

    pub fn unknown_fmp() -> Self {
        Self {
            provider_name: "Financial Modeling Prep".to_string(),
            tier: FmpTier::Unknown,
            verified: false,
            available_endpoints: BTreeSet::new(),
            unavailable_endpoints: BTreeSet::new(),
            last_probed_at: None,
        }
    }

    pub fn mark_available(&mut self, endpoint: &str) {
        self.unavailable_endpoints.remove(endpoint);
        self.available_endpoints.insert(endpoint.to_string());
    }

    pub fn mark_unavailable(&mut self, endpoint: &str) {
        self.available_endpoints.remove(endpoint);
        self.unavailable_endpoints.insert(endpoint.to_string());
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolSearchHit {
    pub symbol: String,
    pub name: String,
    pub currency: Option<String>,
    pub exchange: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Quote {
    pub symbol: String,
    pub name: Option<String>,
    pub price: Decimal,
    pub change: Option<Decimal>,
    pub change_percent: Option<f64>,
    pub day_low: Option<Decimal>,
    pub day_high: Option<Decimal>,
    pub year_low: Option<Decimal>,
    pub year_high: Option<Decimal>,
    pub market_cap: Option<Decimal>,
    pub volume: Option<i64>,
    pub avg_volume: Option<i64>,
    pub open: Option<Decimal>,
    pub previous_close: Option<Decimal>,
    pub exchange: Option<String>,
    pub currency: String,
    pub source: String,
    pub endpoint: String,
    pub retrieved_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompanyProfile {
    pub symbol: String,
    pub company_name: String,
    pub currency: String,
    pub exchange: Option<String>,
    pub sector: Option<String>,
    pub industry: Option<String>,
    pub country: Option<String>,
    pub website: Option<String>,
    pub ceo: Option<String>,
    pub full_time_employees: Option<i64>,
    pub market_cap: Option<Decimal>,
    pub price: Option<Decimal>,
    pub beta: Option<f64>,
    pub description: Option<String>,
    pub ipo_date: Option<String>,
    pub source: String,
    pub endpoint: String,
    pub retrieved_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandleInterval {
    Daily,
    FiveMin,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoricalPriceRequest {
    pub symbol: Symbol,
    pub from: Option<String>,
    pub to: Option<String>,
    pub interval: CandleInterval,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candle {
    pub date: String,
    pub open: Decimal,
    pub high: Decimal,
    pub low: Decimal,
    pub close: Decimal,
    pub volume: i64,
    pub change: Option<Decimal>,
    pub change_percent: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatementPeriod {
    Annual,
    Quarter,
}

impl StatementPeriod {
    pub fn as_fmp_query(&self) -> &'static str {
        match self {
            Self::Annual => "annual",
            Self::Quarter => "quarter",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatementRequest {
    pub symbol: Symbol,
    pub period: StatementPeriod,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncomeStatementRow {
    pub date: String,
    pub symbol: String,
    pub reported_currency: String,
    pub fiscal_year: Option<i32>,
    pub period: String,
    pub revenue: Option<Decimal>,
    pub cost_of_revenue: Option<Decimal>,
    pub gross_profit: Option<Decimal>,
    pub research_and_development_expenses: Option<Decimal>,
    pub operating_expenses: Option<Decimal>,
    pub operating_income: Option<Decimal>,
    pub net_income: Option<Decimal>,
    pub ebitda: Option<Decimal>,
    pub eps: Option<Decimal>,
    pub eps_diluted: Option<Decimal>,
    pub weighted_average_shs_out_dil: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BalanceSheetRow {
    pub date: String,
    pub symbol: String,
    pub reported_currency: String,
    pub fiscal_year: Option<i32>,
    pub period: String,
    pub cash_and_cash_equivalents: Option<Decimal>,
    pub short_term_investments: Option<Decimal>,
    pub total_current_assets: Option<Decimal>,
    pub total_assets: Option<Decimal>,
    pub total_current_liabilities: Option<Decimal>,
    pub short_term_debt: Option<Decimal>,
    pub long_term_debt: Option<Decimal>,
    pub total_debt: Option<Decimal>,
    pub total_liabilities: Option<Decimal>,
    pub total_stockholders_equity: Option<Decimal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CashFlowRow {
    pub date: String,
    pub symbol: String,
    pub reported_currency: String,
    pub fiscal_year: Option<i32>,
    pub period: String,
    pub operating_cash_flow: Option<Decimal>,
    pub capital_expenditure: Option<Decimal>,
    pub free_cash_flow: Option<Decimal>,
    pub dividends_paid: Option<Decimal>,
    pub common_stock_repurchased: Option<Decimal>,
    pub depreciation_and_amortization: Option<Decimal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyMetricsRow {
    pub date: String,
    pub symbol: String,
    pub period: String,
    pub fiscal_year: Option<i32>,
    pub market_cap: Option<Decimal>,
    pub enterprise_value: Option<Decimal>,
    pub pe_ratio: Option<f64>,
    pub ev_to_ebitda: Option<f64>,
    pub price_to_sales_ratio: Option<f64>,
    pub pb_ratio: Option<f64>,
    pub free_cash_flow_yield: Option<f64>,
    pub roe: Option<f64>,
    pub roic: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FinancialRatiosRow {
    pub date: String,
    pub symbol: String,
    pub period: String,
    pub fiscal_year: Option<i32>,
    pub gross_profit_margin: Option<f64>,
    pub operating_profit_margin: Option<f64>,
    pub net_profit_margin: Option<f64>,
    pub current_ratio: Option<f64>,
    pub debt_to_equity_ratio: Option<f64>,
    pub asset_turnover: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FinancialStatements {
    pub symbol: String,
    pub period: StatementPeriod,
    pub income_statements: Vec<IncomeStatementRow>,
    pub balance_sheets: Vec<BalanceSheetRow>,
    pub cash_flows: Vec<CashFlowRow>,
    pub key_metrics: Vec<KeyMetricsRow>,
    pub ratios: Vec<FinancialRatiosRow>,
    pub source: String,
    pub retrieved_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScreenerFilter {
    pub sector: Option<String>,
    pub exchange: Option<String>,
    pub market_cap_more_than: Option<i64>,
    pub market_cap_lower_than: Option<i64>,
    pub beta_lower_than: Option<f64>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenerResult {
    pub symbol: String,
    pub company_name: String,
    pub market_cap: Option<Decimal>,
    pub sector: Option<String>,
    pub industry: Option<String>,
    pub price: Option<Decimal>,
    pub beta: Option<f64>,
    pub exchange: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalystEstimateRow {
    pub symbol: String,
    pub date: String,
    pub estimated_revenue_avg: Option<Decimal>,
    pub estimated_revenue_low: Option<Decimal>,
    pub estimated_revenue_high: Option<Decimal>,
    pub estimated_eps_avg: Option<Decimal>,
    pub estimated_eps_low: Option<Decimal>,
    pub estimated_eps_high: Option<Decimal>,
    pub number_analysts_estimated_revenue: Option<i64>,
    pub number_analysts_estimated_eps: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockNewsItem {
    pub symbol: String,
    pub published_date: String,
    pub title: String,
    pub publisher: Option<String>,
    pub url: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RevenueSegmentItem {
    pub fiscal_year: Option<i32>,
    pub date: String,
    pub segment: String,
    pub revenue: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EarningsTranscript {
    pub symbol: String,
    pub quarter: i32,
    pub year: i32,
    pub date: String,
    pub content: String,
}
