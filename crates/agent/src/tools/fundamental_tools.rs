use std::sync::Arc;

use schemars::JsonSchema;
use serde::Deserialize;

use folio_finance::{DataOriginKind, StatementPeriod, StatementRequest, Symbol};

use crate::models::ToolOutput;
use crate::tools::{ToolRuntimeEnv, make_evidence, to_json_val};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StatementInput {
    pub symbol: String,
    pub period: Option<String>,
    pub limit: Option<usize>,
}

fn parse_req(input: &StatementInput) -> StatementRequest {
    let period = match input.period.as_deref() {
        Some("quarter") => StatementPeriod::Quarter,
        _ => StatementPeriod::Annual,
    };
    StatementRequest {
        symbol: Symbol::new(&input.symbol),
        period,
        limit: input.limit.unwrap_or(4).clamp(1, 12),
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

    let mut evidence = Vec::new();
    if let Some(latest) = rows.first()
        && let Some(rev) = latest.revenue
    {
        evidence.push(make_evidence(
            &latest.symbol,
            "revenue",
            rev.to_string(),
            Some(latest.reported_currency.clone()),
            Some(latest.period.clone()),
            latest.fiscal_year,
            None,
            &env.finance.capabilities().provider_name,
            "income-statement",
            DataOriginKind::HistoricalFiling,
        ));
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

    let mut evidence = Vec::new();
    if let Some(latest) = rows.first()
        && let Some(cash) = latest.cash_and_cash_equivalents
    {
        evidence.push(make_evidence(
            &latest.symbol,
            "cash_and_cash_equivalents",
            cash.to_string(),
            Some(latest.reported_currency.clone()),
            Some(latest.period.clone()),
            latest.fiscal_year,
            None,
            &env.finance.capabilities().provider_name,
            "balance-sheet-statement",
            DataOriginKind::HistoricalFiling,
        ));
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

    let mut evidence = Vec::new();
    if let Some(latest) = rows.first()
        && let Some(fcf) = latest.free_cash_flow
    {
        evidence.push(make_evidence(
            &latest.symbol,
            "free_cash_flow",
            fcf.to_string(),
            Some(latest.reported_currency.clone()),
            Some(latest.period.clone()),
            latest.fiscal_year,
            Some("operating_cash_flow - |capital_expenditure|".to_string()),
            &env.finance.capabilities().provider_name,
            "cash-flow-statement",
            DataOriginKind::HistoricalFiling,
        ));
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

    let mut evidence = Vec::new();
    if let Some(latest) = rows.first()
        && let Some(pe) = latest.pe_ratio
    {
        evidence.push(make_evidence(
            &latest.symbol,
            "pe_ratio",
            format!("{pe:.2}"),
            None,
            Some(latest.period.clone()),
            latest.fiscal_year,
            None,
            &env.finance.capabilities().provider_name,
            "key-metrics",
            DataOriginKind::HistoricalFiling,
        ));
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

    let mut evidence = Vec::new();
    if let Some(latest) = rows.first()
        && let Some(gm) = latest.gross_profit_margin
    {
        evidence.push(make_evidence(
            &latest.symbol,
            "gross_profit_margin",
            format!("{:.2}%", gm * 100.0),
            None,
            Some(latest.period.clone()),
            latest.fiscal_year,
            None,
            &env.finance.capabilities().provider_name,
            "ratios",
            DataOriginKind::HistoricalFiling,
        ));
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
