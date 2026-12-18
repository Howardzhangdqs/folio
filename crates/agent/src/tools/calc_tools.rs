use std::str::FromStr;
use std::sync::Arc;

use futures_util::stream::{self, StreamExt};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::Deserialize;

use folio_finance::{
    CandleInterval, DataError, DataOriginKind, DcfInput, HistoricalPriceRequest, StatementPeriod,
    StatementRequest, Symbol, build_peer_comparison_row, calculate_dcf, calculate_growth_rates,
    calculate_technical_indicators, default_dcf_input_from_fundamentals,
};
use folio_storage::ArtifactKind;

use crate::models::{ToolOutput, WorkspaceCommand};
use crate::tools::{ToolRuntimeEnv, make_evidence, to_json_val};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompareCompaniesInput {
    /// 待横向对标的 1..=8 个股票代码列表（例如 `["NVDA", "AMD", "TSM"]`）
    pub symbols: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CalculateDcfInput {
    /// 待估值的标准股票代码（例如 `"NVDA"`）
    pub symbol: String,
    /// 第 1~5 年自由现金流年化增长率，**必须传小数**（如 `0.15` 代表 15%，勿传 `15`）
    #[serde(default)]
    pub growth_rate_yr1_to_5: Option<f64>,
    /// 加权平均资本成本 WACC，**必须传小数**（如 `0.095` 代表 9.5%，范围 `(0, 0.50]`）
    #[serde(default)]
    pub wacc: Option<f64>,
    /// 永续增长率，**必须传小数**（如 `0.03` 代表 3.0%，必须小于 `wacc`）
    #[serde(default)]
    pub terminal_growth_rate: Option<f64>,
    /// 显式预测期年数（默认 5 年，范围 `1..=15`）
    #[serde(default)]
    pub projection_years: Option<u32>,
    /// 可选覆盖基准自由现金流（原始货币绝对数值，正数）
    #[serde(default)]
    pub base_fcf: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CalculateGrowthInput {
    /// 标准股票代码
    pub symbol: String,
    /// 统计历史年报期数（范围 `2..=10`，默认 4）
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CalculateIndicatorsInput {
    /// 标准股票代码
    pub symbol: String,
    /// 参与计算的历史日线根数（范围 `30..=365`，默认 120）
    #[serde(default)]
    pub limit: Option<usize>,
}

pub async fn run_compare_companies(
    env: Arc<ToolRuntimeEnv>,
    input: CompareCompaniesInput,
) -> Result<ToolOutput, String> {
    if input.symbols.is_empty() {
        return Err("symbols list cannot be empty".to_string());
    }

    let targets: Vec<Symbol> = input
        .symbols
        .iter()
        .take(8)
        .map(|s| Symbol::new(s))
        .collect();
    let provider_name = env.finance.capabilities().provider_name;

    let fetched: Vec<_> = stream::iter(targets)
        .map(|sym| {
            let env = Arc::clone(&env);
            async move {
                let (quote_res, profile_res, stmts_res) = tokio::join!(
                    env.finance.quote(&sym, env.cancel.clone()),
                    env.finance.company_profile(&sym, env.cancel.clone()),
                    env.finance.financial_statements(
                        StatementRequest {
                            symbol: sym.clone(),
                            period: StatementPeriod::Annual,
                            limit: 2,
                        },
                        env.cancel.clone(),
                    )
                );
                (sym, quote_res, profile_res, stmts_res)
            }
        })
        .buffered(4)
        .collect()
        .await;

    let mut rows = Vec::new();
    let mut errors = Vec::new();
    let mut evidence = Vec::new();

    for (sym, quote_res, profile_res, stmts_res) in fetched {
        for err in [
            quote_res.as_ref().err(),
            profile_res.as_ref().err(),
            stmts_res.as_ref().err(),
        ]
        .into_iter()
        .flatten()
        {
            if matches!(err, DataError::Cancelled) {
                return Err("compare_companies cancelled".to_string());
            }
            if err.requires_user_action() {
                return Err(format!(
                    "unauthorized market data request for {}: {err}",
                    sym.as_str()
                ));
            }
        }

        if quote_res.is_err() && profile_res.is_err() && stmts_res.is_err() {
            let detail = quote_res
                .err()
                .map(|e| e.to_string())
                .unwrap_or_else(|| "all endpoints failed".to_string());
            errors.push(format!("{}: {detail}", sym.as_str()));
            continue;
        }

        let quote = quote_res.ok();
        let profile = profile_res.ok();
        let stmts = stmts_res.ok();

        let (inc, cf, km) = match &stmts {
            Some(s) => (
                s.income_statements.as_slice(),
                s.cash_flows.as_slice(),
                s.key_metrics.as_slice(),
            ),
            None => (&[][..], &[][..], &[][..]),
        };

        let row = build_peer_comparison_row(profile.as_ref(), quote.as_ref(), inc, cf, km);
        if let Some(price) = row.price {
            evidence.push(make_evidence(
                &row.symbol,
                "spot_price",
                price.to_string(),
                quote.as_ref().map(|q| q.currency.clone()),
                Some("SPOT".to_string()),
                None,
                None,
                &provider_name,
                "compare_companies/quote",
                DataOriginKind::LiveQuote,
            ));
        }
        if let Some(pe) = row.pe_ratio {
            evidence.push(make_evidence(
                &row.symbol,
                "pe_ratio",
                format!("{pe:.2}"),
                None,
                Some("TTM/FY".to_string()),
                None,
                None,
                &provider_name,
                "compare_companies/key-metrics",
                DataOriginKind::HistoricalFiling,
            ));
        }
        if let Some(gm) = row.gross_margin_pct {
            evidence.push(make_evidence(
                &row.symbol,
                "gross_margin_pct",
                format!("{gm:.2}%"),
                None,
                Some("FY".to_string()),
                None,
                Some("gross_profit / revenue * 100".to_string()),
                &provider_name,
                "compare_companies/calc",
                DataOriginKind::ModelEstimate,
            ));
        }
        rows.push(row);
    }

    if rows.is_empty() {
        return Err(format!(
            "compare_companies failed for all requested symbols: {}",
            errors.join("; ")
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
            &evidence,
        )
        .await?;

    let _ = env.workspace_tx.send(WorkspaceCommand::OpenArtifact {
        artifact_id: artifact_id.clone(),
        title: title.clone(),
    });

    let err_note = if errors.is_empty() {
        String::new()
    } else {
        format!("; partial failures: {}", errors.join("; "))
    };

    Ok(ToolOutput {
        summary: format!(
            "Generated peer comparison across {} companies (artifact `{artifact_id}`){err_note}",
            rows.len()
        ),
        artifact_ids: vec![artifact_id],
        evidence,
        structured_data: to_json_val(&rows),
    })
}

pub async fn run_calculate_dcf(
    env: Arc<ToolRuntimeEnv>,
    input: CalculateDcfInput,
) -> Result<ToolOutput, String> {
    let sym = Symbol::new(&input.symbol);
    let quote = match env.finance.quote(&sym, env.cancel.clone()).await {
        Ok(q) => Some(q),
        Err(DataError::Cancelled) => return Err("calculate_dcf cancelled".to_string()),
        Err(err) if err.requires_user_action() => {
            return Err(format!(
                "unauthorized market data request during calculate_dcf: {err}"
            ));
        }
        Err(_) => None,
    };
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
        if !fcf.is_finite() || fcf <= 0.0 {
            return Err(format!(
                "base_fcf must be a positive finite number for two-stage DCF (got {fcf})"
            ));
        }
        dcf_in.base_fcf = Decimal::from_str(&format!("{fcf:.4}"))
            .or_else(|_| Decimal::try_from(fcf))
            .unwrap_or(dcf_in.base_fcf);
    }

    if dcf_in.base_fcf <= Decimal::ZERO {
        return Err(format!(
            "{} latest base_fcf is non-positive ({}); standard two-stage FCF DCF requires positive base FCF or explicit normalized `base_fcf`",
            sym.as_str(),
            dcf_in.base_fcf
        ));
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
    let period_label = snap
        .latest_date
        .clone()
        .unwrap_or_else(|| "LATEST".to_string());
    let mut evidence = Vec::new();
    if let Some(close) = snap.latest_close {
        evidence.push(make_evidence(
            &snap.symbol,
            "latest_close",
            format!("{close:.2}"),
            Some("USD".to_string()),
            Some(period_label.clone()),
            None,
            None,
            "Folio Technical Engine",
            "deterministic_calc/technicals",
            DataOriginKind::HistoricalFiling,
        ));
    }
    if let Some(sma20) = snap.latest_summary.sma_20 {
        evidence.push(make_evidence(
            &snap.symbol,
            "sma_20",
            format!("{sma20:.2}"),
            None,
            Some(period_label.clone()),
            None,
            Some("20-day Simple Moving Average".to_string()),
            "Folio Technical Engine",
            "deterministic_calc/technicals",
            DataOriginKind::ModelEstimate,
        ));
    }
    if let Some(sma50) = snap.latest_summary.sma_50 {
        evidence.push(make_evidence(
            &snap.symbol,
            "sma_50",
            format!("{sma50:.2}"),
            None,
            Some(period_label.clone()),
            None,
            Some("50-day Simple Moving Average".to_string()),
            "Folio Technical Engine",
            "deterministic_calc/technicals",
            DataOriginKind::ModelEstimate,
        ));
    }
    if let Some(rsi14) = snap.latest_summary.rsi_14 {
        evidence.push(make_evidence(
            &snap.symbol,
            "rsi_14",
            format!("{rsi14:.2}"),
            None,
            Some(period_label.clone()),
            None,
            Some("14-day Wilder RSI".to_string()),
            "Folio Technical Engine",
            "deterministic_calc/technicals",
            DataOriginKind::ModelEstimate,
        ));
    }
    if let Some(macd) = snap.latest_summary.macd_line {
        evidence.push(make_evidence(
            &snap.symbol,
            "macd_line",
            format!("{macd:.3}"),
            None,
            Some(period_label),
            None,
            Some("EMA(12) - EMA(26)".to_string()),
            "Folio Technical Engine",
            "deterministic_calc/technicals",
            DataOriginKind::ModelEstimate,
        ));
    }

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
        evidence,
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
