use std::str::FromStr;

use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// 将 `serde_json::Value`（含 `arbitrary_precision` 数字或字符串、null、空字符串）安全转换为 `Option<Decimal>`。
pub fn deserialize_opt_decimal<'de, D>(deserializer: D) -> Result<Option<Decimal>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<Value>::deserialize(deserializer)?;
    let Some(val) = opt else {
        return Ok(None);
    };
    value_to_decimal(&val).map_err(serde::de::Error::custom)
}

pub fn deserialize_decimal_or_zero<'de, D>(deserializer: D) -> Result<Decimal, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(deserialize_opt_decimal(deserializer)?.unwrap_or(Decimal::ZERO))
}

pub fn deserialize_opt_f64<'de, D>(deserializer: D) -> Result<Option<f64>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<Value>::deserialize(deserializer)?;
    let Some(val) = opt else {
        return Ok(None);
    };
    match val {
        Value::Null => Ok(None),
        Value::Number(num) => Ok(num.as_f64().or_else(|| num.to_string().parse::<f64>().ok())),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("null") {
                Ok(None)
            } else {
                trimmed
                    .parse::<f64>()
                    .map(Some)
                    .map_err(serde::de::Error::custom)
            }
        }
        _ => Ok(None),
    }
}

pub fn deserialize_opt_i64<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<Value>::deserialize(deserializer)?;
    let Some(val) = opt else {
        return Ok(None);
    };
    match val {
        Value::Null => Ok(None),
        Value::Number(num) => {
            if let Some(i) = num.as_i64() {
                Ok(Some(i))
            } else if let Some(u) = num.as_u64() {
                Ok(i64::try_from(u).ok())
            } else if let Some(f) = num.as_f64() {
                Ok(Some(f.round() as i64))
            } else {
                Ok(num.to_string().parse::<i64>().ok())
            }
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("null") {
                Ok(None)
            } else if let Ok(i) = trimmed.parse::<i64>() {
                Ok(Some(i))
            } else if let Ok(d) = Decimal::from_str(trimmed) {
                Ok(d.to_string()
                    .split('.')
                    .next()
                    .and_then(|int| int.parse().ok()))
            } else {
                Ok(None)
            }
        }
        _ => Ok(None),
    }
}

pub fn deserialize_opt_i32<'de, D>(deserializer: D) -> Result<Option<i32>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(deserialize_opt_i64(deserializer)?.and_then(|v| i32::try_from(v).ok()))
}

fn value_to_decimal(val: &Value) -> Result<Option<Decimal>, String> {
    match val {
        Value::Null => Ok(None),
        Value::Number(num) => {
            let raw = num.to_string();
            parse_decimal_str(&raw)
        }
        Value::String(s) => parse_decimal_str(s),
        _ => Ok(None),
    }
}

fn parse_decimal_str(raw: &str) -> Result<Option<Decimal>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("null")
        || trimmed.eq_ignore_ascii_case("n/a")
        || trimmed == "-"
    {
        return Ok(None);
    }
    if let Ok(d) = Decimal::from_str(trimmed) {
        return Ok(Some(d));
    }
    if trimmed.contains('e') || trimmed.contains('E') {
        return Decimal::from_scientific(trimmed)
            .map(Some)
            .map_err(|e| format!("failed to parse scientific decimal `{trimmed}`: {e}"));
    }
    Err(format!("failed to parse decimal `{trimmed}`"))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmpSearchDto {
    pub symbol: Option<String>,
    pub name: Option<String>,
    pub currency: Option<String>,
    pub exchange: Option<String>,
    pub exchange_short_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmpQuoteDto {
    pub symbol: Option<String>,
    pub name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub price: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub change: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub change_percentage: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub changes_percentage: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub day_low: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub day_high: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub year_low: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub year_high: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub market_cap: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    pub volume: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    pub avg_volume: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub open: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub previous_close: Option<Decimal>,
    pub exchange: Option<String>,
    pub currency: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmpProfileDto {
    pub symbol: Option<String>,
    pub company_name: Option<String>,
    pub currency: Option<String>,
    pub exchange: Option<String>,
    pub exchange_short_name: Option<String>,
    pub sector: Option<String>,
    pub industry: Option<String>,
    pub country: Option<String>,
    pub website: Option<String>,
    pub ceo: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    pub full_time_employees: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub market_cap: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub mkt_cap: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub price: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub beta: Option<f64>,
    pub description: Option<String>,
    pub ipo_date: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmpCandleDto {
    pub date: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub open: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub high: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub low: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub close: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    pub volume: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub change: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub change_percent: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmpIncomeDto {
    pub date: Option<String>,
    pub symbol: Option<String>,
    pub reported_currency: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i32")]
    pub fiscal_year: Option<i32>,
    pub period: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub revenue: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub cost_of_revenue: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub gross_profit: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub research_and_development_expenses: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub operating_expenses: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub operating_income: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub net_income: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub ebitda: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub eps: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub eps_diluted: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    pub weighted_average_shs_out_dil: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmpBalanceSheetDto {
    pub date: Option<String>,
    pub symbol: Option<String>,
    pub reported_currency: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i32")]
    pub fiscal_year: Option<i32>,
    pub period: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub cash_and_cash_equivalents: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub short_term_investments: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub total_current_assets: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub total_assets: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub total_current_liabilities: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub short_term_debt: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub long_term_debt: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub total_debt: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub total_liabilities: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub total_stockholders_equity: Option<Decimal>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmpCashFlowDto {
    pub date: Option<String>,
    pub symbol: Option<String>,
    pub reported_currency: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i32")]
    pub fiscal_year: Option<i32>,
    pub period: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub operating_cash_flow: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub capital_expenditure: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub free_cash_flow: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub dividends_paid: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub common_stock_repurchased: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub depreciation_and_amortization: Option<Decimal>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmpKeyMetricsDto {
    pub date: Option<String>,
    pub symbol: Option<String>,
    pub period: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i32")]
    pub fiscal_year: Option<i32>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub market_cap: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub enterprise_value: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub pe_ratio: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub ev_to_ebitda: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub price_to_sales_ratio: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub pb_ratio: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub free_cash_flow_yield: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub return_on_equity: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub roe: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub return_on_invested_capital: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub roic: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmpRatiosDto {
    pub date: Option<String>,
    pub symbol: Option<String>,
    pub period: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i32")]
    pub fiscal_year: Option<i32>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub gross_profit_margin: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub operating_profit_margin: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub net_profit_margin: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub current_ratio: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub debt_to_equity_ratio: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub asset_turnover: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmpScreenerDto {
    pub symbol: Option<String>,
    pub company_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub market_cap: Option<Decimal>,
    pub sector: Option<String>,
    pub industry: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub price: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub beta: Option<f64>,
    pub exchange: Option<String>,
    pub exchange_short_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmpAnalystEstimateDto {
    pub symbol: Option<String>,
    pub date: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub revenue_avg: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub revenue_low: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub revenue_high: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub eps_avg: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub eps_low: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    pub eps_high: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    pub num_analysts_revenue: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    pub num_analysts_eps: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmpNewsDto {
    pub symbol: Option<String>,
    pub published_date: Option<String>,
    pub title: Option<String>,
    pub publisher: Option<String>,
    pub site: Option<String>,
    pub url: Option<String>,
    pub text: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmpTranscriptDto {
    pub symbol: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i32")]
    pub quarter: Option<i32>,
    #[serde(default, deserialize_with = "deserialize_opt_i32")]
    pub year: Option<i32>,
    pub date: Option<String>,
    pub content: Option<String>,
}
