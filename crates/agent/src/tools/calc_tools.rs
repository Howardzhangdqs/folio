use std::sync::Arc;

use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::Deserialize;

use folio_finance::{
    CandleInterval, DcfInput, HistoricalPriceRequest, StatementPeriod, StatementRequest, Symbol,
    build_peer_comparison_row, calculate_dcf, calculate_growth_rates,
    calculate_technical_indicators, default_dcf_input_from_fundamentals,
};
use folio_storage::ArtifactKind;

use crate::models::{ToolOutput, WorkspaceCommand};
use crate::tools::{ToolRuntimeEnv, to_json_val};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompareCompaniesInput {
    pub symbols: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CalculateDcfInput {
    pub symbol: String,
    pub growth_rate_yr1_to_5: Option<f64>,
    pub wacc: Option<f64>,
    pub terminal_growth_rate: Option<f64>,
    pub projection_years: Option<u32>,
    pub base_fcf: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CalculateGrowthInput {
    pub symbol: String,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CalculateIndicatorsInput {
    pub symbol: String,
    pub limit: Option<usize>,
}

pub async fn run_compare_companies(
    env: Arc<ToolRuntimeEnv>,
    input: CompareCompaniesInput,
) -> Result<ToolOutput, String> {
    if input.symbols.is_empty() {
        return Err("symbols list cannot be empty".to_string());
    }
    let mut rows = Vec::new();
    for raw_sym in input.symbols.iter().take(8) {
        let sym = Symbol::new(raw_sym);
        let quote = env.finance.quote(&sym, env.cancel.clone()).await.ok();
        let profile = env
            .finance
            .company_profile(&sym, env.cancel.clone())
            .await
            .ok();
        let stmts = env
            .finance
            .financial_statements(
                StatementRequest {
                    symbol: sym.clone(),
                    period: StatementPeriod::Annual,
                    limit: 2,
                },
                env.cancel.clone(),
            )
            .await
            .ok();

        let (inc, cf, km) = match &stmts {
            Some(s) => (
                s.income_statements.as_slice(),
                s.cash_flows.as_slice(),
                s.key_metrics.as_slice(),
            ),
            None => (&[][..], &[][..], &[][..]),
        };

        rows.push(build_peer_comparison_row(
            profile.as_ref(),
            quote.as_ref(),
            inc,
            cf,
            km,
        ));
    }

    let title = format!(
        "Peer Comparison: {}",
        rows.iter()
            .map(|r| r.symbol.as_str())
            .collect::<Vec<_>>()
            .join(" vs ")
    );
    let md = format_comparison_markdown(&title, &rows);
    let primary_sym = rows.first().map(|r| r.symbol.as_str());
    let artifact_id = env
        .persist_artifact(
            primary_sym,
            ArtifactKind::ComparisonTable,
            &title,
            to_json_val(&rows),
            Some(md),
            &[],
        )
        .await?;

    let _ = env.workspace_tx.send(WorkspaceCommand::OpenArtifact {
        artifact_id: artifact_id.clone(),
        title: title.clone(),
    });

    Ok(ToolOutput {
        summary: format!(
            "Generated peer comparison across {} companies (artifact `{artifact_id}`)",
            rows.len()
        ),
        artifact_ids: vec![artifact_id],
        evidence: Vec::new(),
        structured_data: to_json_val(&rows),
    })
}

pub async fn run_calculate_dcf(
    env: Arc<ToolRuntimeEnv>,
    input: CalculateDcfInput,
) -> Result<ToolOutput, String> {
    let sym = Symbol::new(&input.symbol);
    let quote = env.finance.quote(&sym, env.cancel.clone()).await.ok();
    let stmts = env
        .finance
        .financial_statements(
            StatementRequest {
                symbol: sym.clone(),
                period: StatementPeriod::Annual,
                limit: 2,
            },
            env.cancel.clone(),
        )
        .await
        .map_err(|e| e.to_string())?;

    let mut dcf_in: DcfInput = default_dcf_input_from_fundamentals(
        sym.as_str(),
        quote.as_ref(),
        stmts.income_statements.first(),
        stmts.balance_sheets.first(),
        stmts.cash_flows.first(),
    );
    if let Some(g) = input.growth_rate_yr1_to_5 {
        dcf_in.growth_rate_yr1_to_5 = g;
    }
    if let Some(w) = input.wacc {
        dcf_in.wacc = w;
    }
    if let Some(tg) = input.terminal_growth_rate {
        dcf_in.terminal_growth_rate = tg;
    }
    if let Some(yrs) = input.projection_years {
        dcf_in.projection_years = yrs;
    }
    if let Some(fcf) = input.base_fcf {
        dcf_in.base_fcf = Decimal::from_f64_retain(fcf).unwrap_or(dcf_in.base_fcf);
    }

    let result = calculate_dcf(&dcf_in)?;
    let title = format!("{} DCF Valuation Model", sym.as_str());
    let artifact_id = env
        .persist_artifact(
            Some(sym.as_str()),
            ArtifactKind::ValuationModel,
            &title,
            to_json_val(&result),
            None,
            &result.evidence,
        )
        .await?;

    let _ = env.workspace_tx.send(WorkspaceCommand::OpenArtifact {
        artifact_id: artifact_id.clone(),
        title,
    });

    Ok(ToolOutput {
        summary: format!(
            "{} DCF implied share price: {} {} (current: {}, upside: {:.1}%, artifact `{artifact_id}`)",
            result.symbol,
            result.implied_share_price,
            result.currency,
            result
                .current_price
                .map(|p| p.to_string())
                .unwrap_or_else(|| "N/A".to_string()),
            result.upside_percent.unwrap_or(0.0)
        ),
        artifact_ids: vec![artifact_id],
        evidence: result.evidence.clone(),
        structured_data: to_json_val(&result),
    })
}

pub async fn run_calculate_growth_rates(
    env: Arc<ToolRuntimeEnv>,
    input: CalculateGrowthInput,
) -> Result<ToolOutput, String> {
    let sym = Symbol::new(&input.symbol);
    let stmts = env
        .finance
        .financial_statements(
            StatementRequest {
                symbol: sym.clone(),
                period: StatementPeriod::Annual,
                limit: input.limit.unwrap_or(4).clamp(2, 10),
            },
            env.cancel.clone(),
        )
        .await
        .map_err(|e| e.to_string())?;

    let growth = calculate_growth_rates(sym.as_str(), &stmts.income_statements, &stmts.cash_flows);
    Ok(ToolOutput {
        summary: format!(
            "{} growth: Rev YoY={:.1}%, Rev CAGR={:.1}%, NetInc YoY={:.1}%",
            growth.symbol,
            growth.revenue_yoy_pct.unwrap_or(0.0),
            growth.revenue_cagr_pct.unwrap_or(0.0),
            growth.net_income_yoy_pct.unwrap_or(0.0)
        ),
        artifact_ids: Vec::new(),
        evidence: growth.evidence.clone(),
        structured_data: to_json_val(&growth),
    })
}

pub async fn run_calculate_technical_indicators(
    env: Arc<ToolRuntimeEnv>,
    input: CalculateIndicatorsInput,
) -> Result<ToolOutput, String> {
    let sym = Symbol::new(&input.symbol);
    let candles = env
        .finance
        .historical_prices(
            HistoricalPriceRequest {
                symbol: sym.clone(),
                from: None,
                to: None,
                interval: CandleInterval::Daily,
                limit: Some(input.limit.unwrap_or(120).clamp(30, 365)),
            },
            env.cancel.clone(),
        )
        .await
        .map_err(|e| e.to_string())?;

    let snap = calculate_technical_indicators(sym.as_str(), &candles);
    Ok(ToolOutput {
        summary: format!(
            "{} technicals (latest {:.2}): SMA20={:.2}, SMA50={:.2}, RSI14={:.1}, MACD={:.2}",
            snap.symbol,
            snap.latest_close.unwrap_or(0.0),
            snap.latest_summary.sma_20.unwrap_or(0.0),
            snap.latest_summary.sma_50.unwrap_or(0.0),
            snap.latest_summary.rsi_14.unwrap_or(0.0),
            snap.latest_summary.macd_line.unwrap_or(0.0)
        ),
        artifact_ids: Vec::new(),
        evidence: Vec::new(),
        structured_data: to_json_val(&snap.latest_summary),
    })
}

fn format_comparison_markdown(title: &str, rows: &[folio_finance::PeerComparisonRow]) -> String {
    let mut md = format!(
        "# {title}\n\n| Symbol | Price | Rev YoY | Gross Margin | Op Margin | P/E | EV/EBITDA | ROE |\n|---|---:|---:|---:|---:|---:|---:|---:|\n"
    );
    for r in rows {
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} |\n",
            r.symbol,
            r.price
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "-".into()),
            r.revenue_yoy_pct
                .map(|v| format!("{v:.1}%"))
                .unwrap_or_else(|| "-".into()),
            r.gross_margin_pct
                .map(|v| format!("{v:.1}%"))
                .unwrap_or_else(|| "-".into()),
            r.operating_margin_pct
                .map(|v| format!("{v:.1}%"))
                .unwrap_or_else(|| "-".into()),
            r.pe_ratio
                .map(|v| format!("{v:.1}x"))
                .unwrap_or_else(|| "-".into()),
            r.ev_to_ebitda
                .map(|v| format!("{v:.1}x"))
                .unwrap_or_else(|| "-".into()),
            r.roe_pct
                .map(|v| format!("{v:.1}%"))
                .unwrap_or_else(|| "-".into()),
        ));
    }
    md
}
