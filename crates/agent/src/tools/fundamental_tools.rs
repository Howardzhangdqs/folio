use std::sync::Arc;

use schemars::JsonSchema;
use serde::Deserialize;

use folio_finance::{DataOriginKind, EvidenceRef, StatementPeriod, StatementRequest, Symbol};

use crate::models::ToolOutput;
use crate::tools::{ToolRuntimeEnv, make_evidence, to_json_val};

/// 财务报表报告期粒度。
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StatementPeriodInput {
    Annual,
    Quarter,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StatementInput {
    /// 上市公司股票代码（例如 `"NVDA"`, `"AAPL"`, `"0700.HK"`, `"600519.SS"`）
    pub symbol: String,
    /// 报告期类型：`annual`（年报，默认）或 `quarter`（季报）
    #[serde(default)]
    pub period: Option<StatementPeriodInput>,
    /// 返回期数，范围 `1..=12`（默认 4）
    #[serde(default)]
    pub limit: Option<usize>,
}

fn parse_req(input: &StatementInput) -> StatementRequest {
    let period = match input.period {
        Some(StatementPeriodInput::Quarter) => StatementPeriod::Quarter,
        _ => StatementPeriod::Annual,
    };
    StatementRequest {
        symbol: Symbol::new(&input.symbol),
        period,
        limit: input.limit.unwrap_or(4).clamp(1, 12),
    }
}

#[allow(clippy::too_many_arguments)]
fn push_opt_decimal_ev(
    out: &mut Vec<EvidenceRef>,
    symbol: &str,
    metric: &str,
    val: Option<rust_decimal::Decimal>,
    currency: Option<String>,
    period: &str,
    fiscal_year: Option<i32>,
    formula: Option<&str>,
    provider_name: &str,
    endpoint: &str,
) {
    if let Some(v) = val {
        out.push(make_evidence(
            symbol,
            metric,
            v.to_string(),
            currency,
            Some(period.to_string()),
            fiscal_year,
            formula.map(ToString::to_string),
            provider_name,
            endpoint,
            DataOriginKind::HistoricalFiling,
        ));
    }
}

pub async fn run_get_income_statement(
    env: Arc<ToolRuntimeEnv>,
    input: StatementInput,
) -> Result<ToolOutput, String> {
    let req = parse_req(&input);
    let rows = env
        .finance
        .income_statements(req.clone(), env.cancel.clone())
        .await
        .map_err(|e| e.to_string())?;

    let provider_name = env.finance.capabilities().provider_name;
    let mut evidence = Vec::new();
    for row in rows.iter().take(4) {
        let cur = Some(row.reported_currency.clone());
        push_opt_decimal_ev(
            &mut evidence,
            &row.symbol,
            "revenue",
            row.revenue,
            cur.clone(),
            &row.period,
            row.fiscal_year,
            None,
            &provider_name,
            "income-statement",
        );
        push_opt_decimal_ev(
            &mut evidence,
            &row.symbol,
            "gross_profit",
            row.gross_profit,
            cur.clone(),
            &row.period,
            row.fiscal_year,
            None,
            &provider_name,
            "income-statement",
        );
        push_opt_decimal_ev(
            &mut evidence,
            &row.symbol,
            "operating_income",
            row.operating_income,
            cur.clone(),
            &row.period,
            row.fiscal_year,
            None,
            &provider_name,
            "income-statement",
        );
        push_opt_decimal_ev(
            &mut evidence,
            &row.symbol,
            "net_income",
            row.net_income,
            cur.clone(),
            &row.period,
            row.fiscal_year,
            None,
            &provider_name,
            "income-statement",
        );
        push_opt_decimal_ev(
            &mut evidence,
            &row.symbol,
            "eps_diluted",
            row.eps_diluted,
            cur,
            &row.period,
            row.fiscal_year,
            None,
            &provider_name,
            "income-statement",
        );
    }

    Ok(ToolOutput {
        summary: format!(
            "Fetched {} income statement periods for {}",
            rows.len(),
            req.symbol.as_str()
        ),
        artifact_ids: Vec::new(),
        evidence,
        structured_data: to_json_val(&rows),
    })
}

pub async fn run_get_balance_sheet(
    env: Arc<ToolRuntimeEnv>,
    input: StatementInput,
) -> Result<ToolOutput, String> {
    let req = parse_req(&input);
    let rows = env
        .finance
        .balance_sheets(req.clone(), env.cancel.clone())
        .await
        .map_err(|e| e.to_string())?;

    let provider_name = env.finance.capabilities().provider_name;
    let mut evidence = Vec::new();
    for row in rows.iter().take(4) {
        let cur = Some(row.reported_currency.clone());
        push_opt_decimal_ev(
            &mut evidence,
            &row.symbol,
            "cash_and_cash_equivalents",
            row.cash_and_cash_equivalents,
            cur.clone(),
            &row.period,
            row.fiscal_year,
            None,
            &provider_name,
            "balance-sheet-statement",
        );
        push_opt_decimal_ev(
            &mut evidence,
            &row.symbol,
            "total_debt",
            row.total_debt,
            cur.clone(),
            &row.period,
            row.fiscal_year,
            None,
            &provider_name,
            "balance-sheet-statement",
        );
        push_opt_decimal_ev(
            &mut evidence,
            &row.symbol,
            "total_assets",
            row.total_assets,
            cur.clone(),
            &row.period,
            row.fiscal_year,
            None,
            &provider_name,
            "balance-sheet-statement",
        );
        push_opt_decimal_ev(
            &mut evidence,
            &row.symbol,
            "total_stockholders_equity",
            row.total_stockholders_equity,
            cur,
            &row.period,
            row.fiscal_year,
            None,
            &provider_name,
            "balance-sheet-statement",
        );
    }

    Ok(ToolOutput {
        summary: format!(
            "Fetched {} balance sheet periods for {}",
            rows.len(),
            req.symbol.as_str()
        ),
        artifact_ids: Vec::new(),
        evidence,
        structured_data: to_json_val(&rows),
    })
}

pub async fn run_get_cash_flow_statement(
    env: Arc<ToolRuntimeEnv>,
    input: StatementInput,
) -> Result<ToolOutput, String> {
    let req = parse_req(&input);
    let rows = env
        .finance
        .cash_flows(req.clone(), env.cancel.clone())
        .await
        .map_err(|e| e.to_string())?;

    let provider_name = env.finance.capabilities().provider_name;
    let mut evidence = Vec::new();
    for row in rows.iter().take(4) {
        let cur = Some(row.reported_currency.clone());
        push_opt_decimal_ev(
            &mut evidence,
            &row.symbol,
            "operating_cash_flow",
            row.operating_cash_flow,
            cur.clone(),
            &row.period,
            row.fiscal_year,
            None,
            &provider_name,
            "cash-flow-statement",
        );
        push_opt_decimal_ev(
            &mut evidence,
            &row.symbol,
            "capital_expenditure",
            row.capital_expenditure,
            cur.clone(),
            &row.period,
            row.fiscal_year,
            None,
            &provider_name,
            "cash-flow-statement",
        );
        push_opt_decimal_ev(
            &mut evidence,
            &row.symbol,
            "free_cash_flow",
            row.free_cash_flow,
            cur,
            &row.period,
            row.fiscal_year,
            Some("operating_cash_flow - |capital_expenditure|"),
            &provider_name,
            "cash-flow-statement",
        );
    }

    Ok(ToolOutput {
        summary: format!(
            "Fetched {} cash flow statement periods for {}",
            rows.len(),
            req.symbol.as_str()
        ),
        artifact_ids: Vec::new(),
        evidence,
        structured_data: to_json_val(&rows),
    })
}

pub async fn run_get_key_metrics(
    env: Arc<ToolRuntimeEnv>,
    input: StatementInput,
) -> Result<ToolOutput, String> {
    let req = parse_req(&input);
    let rows = env
        .finance
        .key_metrics(req.clone(), env.cancel.clone())
        .await
        .map_err(|e| e.to_string())?;

    let provider_name = env.finance.capabilities().provider_name;
    let mut evidence = Vec::new();
    for row in rows.iter().take(3) {
        if let Some(pe) = row.pe_ratio {
            evidence.push(make_evidence(
                &row.symbol,
                "pe_ratio",
                format!("{pe:.2}"),
                None,
                Some(row.period.clone()),
                row.fiscal_year,
                None,
                &provider_name,
                "key-metrics",
                DataOriginKind::HistoricalFiling,
            ));
        }
        if let Some(ev_ebitda) = row.ev_to_ebitda {
            evidence.push(make_evidence(
                &row.symbol,
                "ev_to_ebitda",
                format!("{ev_ebitda:.2}"),
                None,
                Some(row.period.clone()),
                row.fiscal_year,
                None,
                &provider_name,
                "key-metrics",
                DataOriginKind::HistoricalFiling,
            ));
        }
        if let Some(roe) = row.roe {
            evidence.push(make_evidence(
                &row.symbol,
                "roe",
                format!("{:.2}%", roe * 100.0),
                None,
                Some(row.period.clone()),
                row.fiscal_year,
                None,
                &provider_name,
                "key-metrics",
                DataOriginKind::HistoricalFiling,
            ));
        }
        if let Some(roic) = row.roic {
            evidence.push(make_evidence(
                &row.symbol,
                "roic",
                format!("{:.2}%", roic * 100.0),
                None,
                Some(row.period.clone()),
                row.fiscal_year,
                None,
                &provider_name,
                "key-metrics",
                DataOriginKind::HistoricalFiling,
            ));
        }
    }

    Ok(ToolOutput {
        summary: format!(
            "Fetched {} key metrics periods for {}",
            rows.len(),
            req.symbol.as_str()
        ),
        artifact_ids: Vec::new(),
        evidence,
        structured_data: to_json_val(&rows),
    })
}

pub async fn run_get_financial_ratios(
    env: Arc<ToolRuntimeEnv>,
    input: StatementInput,
) -> Result<ToolOutput, String> {
    let req = parse_req(&input);
    let rows = env
        .finance
        .financial_ratios(req.clone(), env.cancel.clone())
        .await
        .map_err(|e| e.to_string())?;

    let provider_name = env.finance.capabilities().provider_name;
    let mut evidence = Vec::new();
    for row in rows.iter().take(3) {
        if let Some(gm) = row.gross_profit_margin {
            evidence.push(make_evidence(
                &row.symbol,
                "gross_profit_margin",
                format!("{:.2}%", gm * 100.0),
                None,
                Some(row.period.clone()),
                row.fiscal_year,
                None,
                &provider_name,
                "ratios",
                DataOriginKind::HistoricalFiling,
            ));
        }
        if let Some(om) = row.operating_profit_margin {
            evidence.push(make_evidence(
                &row.symbol,
                "operating_profit_margin",
                format!("{:.2}%", om * 100.0),
                None,
                Some(row.period.clone()),
                row.fiscal_year,
                None,
                &provider_name,
                "ratios",
                DataOriginKind::HistoricalFiling,
            ));
        }
        if let Some(nm) = row.net_profit_margin {
            evidence.push(make_evidence(
                &row.symbol,
                "net_profit_margin",
                format!("{:.2}%", nm * 100.0),
                None,
                Some(row.period.clone()),
                row.fiscal_year,
                None,
                &provider_name,
                "ratios",
                DataOriginKind::HistoricalFiling,
            ));
        }
        if let Some(de) = row.debt_to_equity_ratio {
            evidence.push(make_evidence(
                &row.symbol,
                "debt_equity_ratio",
                format!("{de:.2}"),
                None,
                Some(row.period.clone()),
                row.fiscal_year,
                None,
                &provider_name,
                "ratios",
                DataOriginKind::HistoricalFiling,
            ));
        }
    }

    Ok(ToolOutput {
        summary: format!(
            "Fetched {} financial ratio periods for {}",
            rows.len(),
            req.symbol.as_str()
        ),
        artifact_ids: Vec::new(),
        evidence,
        structured_data: to_json_val(&rows),
    })
}
