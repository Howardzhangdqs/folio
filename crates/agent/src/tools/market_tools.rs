use std::sync::Arc;

use rust_decimal::prelude::ToPrimitive;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use folio_finance::{
    CandleInterval, DataOriginKind, HistoricalPriceRequest, ScreenerFilter, Symbol,
};
use folio_storage::ArtifactKind;

use crate::models::ToolOutput;
use crate::tools::{ToolRuntimeEnv, make_evidence, to_json_val};

/// K 线采样周期。
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
pub enum CandleIntervalInput {
    #[serde(rename = "daily", alias = "1day", alias = "1D")]
    Daily,
    #[serde(rename = "5min")]
    FiveMin,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchStockInput {
    /// 公司名称或股票代码检索词（例如 `"NVIDIA"` 或 `"NVDA"`）
    pub query: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SymbolOnlyInput {
    /// 标准股票代码（例如 `"NVDA"`, `"AAPL"`, `"0700.HK"`, `"600519.SS"`）
    pub symbol: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HistoricalPricesInput {
    /// 标准股票代码
    pub symbol: String,
    /// 拉取 K 线根数（默认 120，建议 `30..=365`）
    #[serde(default)]
    pub limit: Option<usize>,
    /// 采样周期：`daily`（日线，默认）或 `5min`（5 分钟线）
    #[serde(default)]
    pub interval: Option<CandleIntervalInput>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScreenStocksInput {
    /// 行业板块过滤（如 `"Technology"`）
    #[serde(default)]
    pub sector: Option<String>,
    /// 交易所过滤（如 `"NASDAQ"`, `"NYSE"`, `"HKSE"`）
    #[serde(default)]
    pub exchange: Option<String>,
    /// 最低市值过滤（美元整数）
    #[serde(default)]
    pub market_cap_more_than: Option<i64>,
    /// 最大返回数量（默认 20）
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StockNewsInput {
    /// 标准股票代码
    pub symbol: String,
    /// 返回新闻条数（默认 5）
    #[serde(default)]
    pub limit: Option<usize>,
}

pub async fn run_search_stock(
    env: Arc<ToolRuntimeEnv>,
    input: SearchStockInput,
) -> Result<ToolOutput, String> {
    let hits = env
        .finance
        .search(&input.query, env.cancel.clone())
        .await
        .map_err(|e| e.to_string())?;
    let summary = format!(
        "Found {} matching symbols for `{}`",
        hits.len(),
        input.query
    );
    Ok(ToolOutput {
        summary,
        artifact_ids: Vec::new(),
        evidence: Vec::new(),
        structured_data: to_json_val(&hits),
    })
}

pub async fn run_get_company_profile(
    env: Arc<ToolRuntimeEnv>,
    input: SymbolOnlyInput,
) -> Result<ToolOutput, String> {
    let sym = Symbol::new(&input.symbol);
    let profile = env
        .finance
        .company_profile(&sym, env.cancel.clone())
        .await
        .map_err(|e| e.to_string())?;
    let ev = make_evidence(
        &profile.symbol,
        "company_profile",
        format!(
            "{} ({})",
            profile.company_name,
            profile.industry.as_deref().unwrap_or("N/A")
        ),
        Some(profile.currency.clone()),
        None,
        None,
        None,
        &profile.source,
        &profile.endpoint,
        DataOriginKind::HistoricalFiling,
    );
    Ok(ToolOutput {
        summary: format!(
            "{} — {} | Sector: {} | Market Cap: {}",
            profile.symbol,
            profile.company_name,
            profile.sector.as_deref().unwrap_or("N/A"),
            profile
                .market_cap
                .map(|v| v.to_string())
                .unwrap_or_else(|| "N/A".to_string())
        ),
        artifact_ids: Vec::new(),
        evidence: vec![ev],
        structured_data: to_json_val(&profile),
    })
}

pub async fn run_get_quote(
    env: Arc<ToolRuntimeEnv>,
    input: SymbolOnlyInput,
) -> Result<ToolOutput, String> {
    let sym = Symbol::new(&input.symbol);
    let quote = env
        .finance
        .quote(&sym, env.cancel.clone())
        .await
        .map_err(|e| e.to_string())?;
    let ev = make_evidence(
        &quote.symbol,
        "spot_price",
        quote.price.to_string(),
        Some(quote.currency.clone()),
        Some("SPOT".to_string()),
        None,
        None,
        &quote.source,
        &quote.endpoint,
        DataOriginKind::LiveQuote,
    );
    Ok(ToolOutput {
        summary: format!(
            "{} quote: {} {} ({:+.2}%)",
            quote.symbol,
            quote.price,
            quote.currency,
            quote.change_percent.unwrap_or(0.0)
        ),
        artifact_ids: Vec::new(),
        evidence: vec![ev],
        structured_data: to_json_val(&quote),
    })
}

/// 严格遵守架构铁律 4（数据引用而非全量塞入上下文）：
/// 历史 K 线落库保存为 `dataset_ref` Artifact，仅向模型返回 `dataset_id` 与统计摘要。
pub async fn run_get_historical_prices(
    env: Arc<ToolRuntimeEnv>,
    input: HistoricalPricesInput,
) -> Result<ToolOutput, String> {
    let sym = Symbol::new(&input.symbol);
    let interval = match input.interval {
        Some(CandleIntervalInput::FiveMin) => CandleInterval::FiveMin,
        _ => CandleInterval::Daily,
    };
    let candles = env
        .finance
        .historical_prices(
            HistoricalPriceRequest {
                symbol: sym.clone(),
                from: None,
                to: None,
                interval,
                limit: Some(input.limit.unwrap_or(120)),
            },
            env.cancel.clone(),
        )
        .await
        .map_err(|e| e.to_string())?;

    let count = candles.len();
    let first_date = candles.first().map(|c| c.date.clone()).unwrap_or_default();
    let last_date = candles.last().map(|c| c.date.clone()).unwrap_or_default();
    let latest_close = candles.last().and_then(|c| c.close.to_f64()).unwrap_or(0.0);
    let period_high = candles
        .iter()
        .filter_map(|c| c.high.to_f64())
        .fold(f64::MIN, f64::max);
    let period_low = candles
        .iter()
        .filter_map(|c| c.low.to_f64())
        .fold(f64::MAX, f64::min);

    let ev = make_evidence(
        sym.as_str(),
        "historical_ohlcv_close",
        format!("{latest_close:.2}"),
        Some("USD".to_string()),
        Some(format!("{first_date}..{last_date}")),
        None,
        None,
        &env.finance.capabilities().provider_name,
        "historical-price-eod/full",
        DataOriginKind::HistoricalFiling,
    );

    let dataset_id = env
        .persist_artifact(
            Some(sym.as_str()),
            ArtifactKind::DatasetRef,
            &format!("{} Historical Candles ({count} bars)", sym.as_str()),
            json!({
                "symbol": sym.as_str(),
                "row_count": count,
                "columns": ["date", "open", "high", "low", "close", "volume"],
                "candles": candles,
            }),
            None,
            std::slice::from_ref(&ev),
        )
        .await?;

    Ok(ToolOutput {
        summary: format!(
            "Stored {count} candles for {} ({first_date} to {last_date}) as dataset `{dataset_id}`; latest close={latest_close:.2}, range=[{period_low:.2}, {period_high:.2}]",
            sym.as_str()
        ),
        artifact_ids: vec![dataset_id.clone()],
        evidence: vec![ev],
        structured_data: json!({
            "dataset_id": dataset_id,
            "symbol": sym.as_str(),
            "row_count": count,
            "columns": ["date", "open", "high", "low", "close", "volume"],
            "first_date": first_date,
            "last_date": last_date,
            "latest_close": latest_close,
            "period_high": period_high,
            "period_low": period_low,
        }),
    })
}

pub async fn run_screen_stocks(
    env: Arc<ToolRuntimeEnv>,
    input: ScreenStocksInput,
) -> Result<ToolOutput, String> {
    let rows = env
        .finance
        .screen_stocks(
            ScreenerFilter {
                sector: input.sector,
                exchange: input.exchange,
                market_cap_more_than: input.market_cap_more_than,
                market_cap_lower_than: None,
                beta_lower_than: None,
                limit: input.limit,
            },
            env.cancel.clone(),
        )
        .await
        .map_err(|e| e.to_string())?;

    Ok(ToolOutput {
        summary: format!("Screener returned {} matching stocks", rows.len()),
        artifact_ids: Vec::new(),
        evidence: Vec::new(),
        structured_data: to_json_val(&rows),
    })
}

pub async fn run_get_stock_news(
    env: Arc<ToolRuntimeEnv>,
    input: StockNewsInput,
) -> Result<ToolOutput, String> {
    let sym = Symbol::new(&input.symbol);
    let items = env
        .finance
        .stock_news(&sym, input.limit.unwrap_or(5), env.cancel.clone())
        .await
        .map_err(|e| e.to_string())?;
    Ok(ToolOutput {
        summary: format!("Retrieved {} news items for {}", items.len(), sym.as_str()),
        artifact_ids: Vec::new(),
        evidence: Vec::new(),
        structured_data: to_json_val(&items),
    })
}
