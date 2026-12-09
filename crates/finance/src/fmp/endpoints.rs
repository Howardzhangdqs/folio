/// Financial Modeling Prep Official Stable API Base URL.
/// 禁用已停止向新订阅支持的旧版 `/api/v3/` 与 `/api/v4/`。
pub const FMP_STABLE_BASE_URL: &str = "https://financialmodelingprep.com/stable";

/// P0 (Phase 1)
pub const SEARCH_SYMBOL: &str = "/search-symbol";
pub const SEARCH_NAME: &str = "/search-name";
pub const PROFILE: &str = "/profile";
pub const QUOTE: &str = "/quote";
pub const HISTORICAL_PRICE_EOD_FULL: &str = "/historical-price-eod/full";
pub const INCOME_STATEMENT: &str = "/income-statement";
pub const BALANCE_SHEET_STATEMENT: &str = "/balance-sheet-statement";
pub const CASH_FLOW_STATEMENT: &str = "/cash-flow-statement";
pub const KEY_METRICS: &str = "/key-metrics";
pub const RATIOS: &str = "/ratios";

/// P1 (Phase 3)
pub const COMPANY_SCREENER: &str = "/company-screener";
pub const ANALYST_ESTIMATES: &str = "/analyst-estimates";
pub const STOCK_NEWS: &str = "/news/stock";

/// P2 (Phase 3 扩展)
pub const EARNING_CALL_TRANSCRIPT: &str = "/earning-call-transcript";
pub const REVENUE_PRODUCT_SEGMENTATION: &str = "/revenue-product-segmentation";
pub const HISTORICAL_CHART_5MIN: &str = "/historical-chart/5min";

pub const ALL_SUPPORTED_ENDPOINTS: [&str; 16] = [
    SEARCH_SYMBOL,
    SEARCH_NAME,
    PROFILE,
    QUOTE,
    HISTORICAL_PRICE_EOD_FULL,
    INCOME_STATEMENT,
    BALANCE_SHEET_STATEMENT,
    CASH_FLOW_STATEMENT,
    KEY_METRICS,
    RATIOS,
    COMPANY_SCREENER,
    ANALYST_ESTIMATES,
    STOCK_NEWS,
    EARNING_CALL_TRANSCRIPT,
    REVENUE_PRODUCT_SEGMENTATION,
    HISTORICAL_CHART_5MIN,
];
