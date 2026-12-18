use chrono::Utc;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::models::{
    BalanceSheetRow, CashFlowRow, CompanyProfile, DataOriginKind, EvidenceRef, IncomeStatementRow,
    KeyMetricsRow, Quote,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DcfInput {
    pub symbol: String,
    pub base_fcf: Decimal,
    pub growth_rate_yr1_to_5: f64,
    pub wacc: f64,
    pub terminal_growth_rate: f64,
    pub projection_years: u32,
    pub total_cash: Decimal,
    pub total_debt: Decimal,
    pub diluted_shares: i64,
    pub current_price: Option<Decimal>,
    pub currency: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DcfProjectedYear {
    pub year_index: u32,
    pub projected_fcf: Decimal,
    pub discount_factor: f64,
    pub present_value_fcf: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DcfSensitivityCell {
    pub wacc: f64,
    pub terminal_growth: f64,
    pub implied_share_price: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DcfResult {
    pub symbol: String,
    pub currency: String,
    pub projected_years: Vec<DcfProjectedYear>,
    pub pv_of_fcfs: Decimal,
    pub terminal_value: Decimal,
    pub pv_of_terminal_value: Decimal,
    pub enterprise_value: Decimal,
    pub equity_value: Decimal,
    pub implied_share_price: Decimal,
    pub current_price: Option<Decimal>,
    pub upside_percent: Option<f64>,
    pub sensitivity_matrix: Vec<DcfSensitivityCell>,
    pub evidence: Vec<EvidenceRef>,
}

/// 纯 Rust 确定性两阶段 DCF 估值模型（含 WACC × 永续增长率敏感性矩阵）。
pub fn calculate_dcf(input: &DcfInput) -> Result<DcfResult, String> {
    if input.diluted_shares <= 0 {
        return Err("diluted_shares must be positive".to_string());
    }
    if !input.wacc.is_finite()
        || !input.growth_rate_yr1_to_5.is_finite()
        || !input.terminal_growth_rate.is_finite()
    {
        return Err("DCF rate inputs must be finite numbers".to_string());
    }
    if input.wacc <= 0.0 || input.wacc > 0.50 {
        return Err(format!(
            "wacc must be a decimal rate in (0, 0.50] (e.g. 0.095 for 9.5%), got {}",
            input.wacc
        ));
    }
    if input.growth_rate_yr1_to_5 < -0.95 || input.growth_rate_yr1_to_5 > 2.0 {
        return Err(format!(
            "growth_rate_yr1_to_5 must be a decimal rate in [-0.95, 2.0] (e.g. 0.14 for 14%), got {}",
            input.growth_rate_yr1_to_5
        ));
    }
    if input.terminal_growth_rate < -0.05 || input.terminal_growth_rate > 0.15 {
        return Err(format!(
            "terminal_growth_rate must be a decimal rate in [-0.05, 0.15] (e.g. 0.03 for 3%), got {}",
            input.terminal_growth_rate
        ));
    }
    if input.wacc <= input.terminal_growth_rate {
        return Err(format!(
            "WACC ({:.2}%) must exceed terminal growth rate ({:.2}%)",
            input.wacc * 100.0,
            input.terminal_growth_rate * 100.0
        ));
    }
    let years = input.projection_years.clamp(1, 15);
    let base_fcf_f64 = input.base_fcf.to_f64().unwrap_or(0.0);
    let cash_f64 = input.total_cash.to_f64().unwrap_or(0.0);
    let debt_f64 = input.total_debt.to_f64().unwrap_or(0.0);
    let shares_f64 = input.diluted_shares as f64;

    let (projected, pv_fcfs, terminal_value, pv_tv, ev, eq_val, implied_price) = compute_dcf_core(
        base_fcf_f64,
        input.growth_rate_yr1_to_5,
        input.wacc,
        input.terminal_growth_rate,
        years,
        cash_f64,
        debt_f64,
        shares_f64,
    );

    let upside_percent = input.current_price.and_then(|cp| {
        let cp_f = cp.to_f64()?;
        if cp_f > 0.0 {
            Some(((implied_price - cp_f) / cp_f) * 100.0)
        } else {
            None
        }
    });

    // 5x5 WACC (±1.0%, step 0.5%) × Terminal Growth (±0.5%, step 0.25%) 敏感性矩阵
    let mut sensitivity_matrix = Vec::new();
    for dw in [-0.010, -0.005, 0.0, 0.005, 0.010] {
        for dg in [-0.005, -0.0025, 0.0, 0.0025, 0.005] {
            let w = (input.wacc + dw).max(0.03);
            let g = (input.terminal_growth_rate + dg).max(0.0);
            if w <= g + 0.005 {
                continue;
            }
            let (_, _, _, _, _, _, price) = compute_dcf_core(
                base_fcf_f64,
                input.growth_rate_yr1_to_5,
                w,
                g,
                years,
                cash_f64,
                debt_f64,
                shares_f64,
            );
            sensitivity_matrix.push(DcfSensitivityCell {
                wacc: w,
                terminal_growth: g,
                implied_share_price: dec_from_f64(price, 2),
            });
        }
    }

    let now = Utc::now();
    let implied_dec = dec_from_f64(implied_price, 2);
    let ev_dec = dec_from_f64(ev, 0);
    let eq_dec = dec_from_f64(eq_val, 0);

    let evidence = vec![
        EvidenceRef {
            id: Uuid::new_v4().to_string(),
            symbol: input.symbol.clone(),
            metric: "dcf_implied_share_price".to_string(),
            value_text: implied_dec.to_string(),
            currency: Some(input.currency.clone()),
            period: Some(format!("{years}Y")),
            fiscal_year: None,
            formula: Some(format!(
                "(PV_FCFs + PV_TV + Cash - Debt) / Shares; WACC={:.2}%, g_1_5={:.2}%, g_term={:.2}%",
                input.wacc * 100.0,
                input.growth_rate_yr1_to_5 * 100.0,
                input.terminal_growth_rate * 100.0
            )),
            source: "Folio Rust DCF Engine".to_string(),
            endpoint: "deterministic_calc/dcf".to_string(),
            origin_kind: DataOriginKind::ModelEstimate,
            retrieved_at: now,
        },
        EvidenceRef {
            id: Uuid::new_v4().to_string(),
            symbol: input.symbol.clone(),
            metric: "dcf_base_fcf_assumption".to_string(),
            value_text: input.base_fcf.to_string(),
            currency: Some(input.currency.clone()),
            period: Some("TTM/FY".to_string()),
            fiscal_year: None,
            formula: Some("User/Model base free cash flow input".to_string()),
            source: "Folio DCF Input".to_string(),
            endpoint: "deterministic_calc/dcf".to_string(),
            origin_kind: DataOriginKind::UserAssumption,
            retrieved_at: now,
        },
    ];

    Ok(DcfResult {
        symbol: input.symbol.clone(),
        currency: input.currency.clone(),
        projected_years: projected,
        pv_of_fcfs: dec_from_f64(pv_fcfs, 0),
        terminal_value: dec_from_f64(terminal_value, 0),
        pv_of_terminal_value: dec_from_f64(pv_tv, 0),
        enterprise_value: ev_dec,
        equity_value: eq_dec,
        implied_share_price: implied_dec,
        current_price: input.current_price,
        upside_percent,
        sensitivity_matrix,
        evidence,
    })
}

#[allow(clippy::too_many_arguments)]
fn compute_dcf_core(
    base_fcf: f64,
    growth: f64,
    wacc: f64,
    terminal_growth: f64,
    years: u32,
    cash: f64,
    debt: f64,
    shares: f64,
) -> (Vec<DcfProjectedYear>, f64, f64, f64, f64, f64, f64) {
    let mut projected = Vec::with_capacity(years as usize);
    let mut pv_fcfs = 0.0;
    let mut fcf_t = base_fcf;

    for yr in 1..=years {
        fcf_t *= 1.0 + growth;
        let discount_factor = 1.0 / (1.0 + wacc).powi(yr as i32);
        let pv = fcf_t * discount_factor;
        pv_fcfs += pv;
        projected.push(DcfProjectedYear {
            year_index: yr,
            projected_fcf: dec_from_f64(fcf_t, 0),
            discount_factor,
            present_value_fcf: dec_from_f64(pv, 0),
        });
    }

    let terminal_value = (fcf_t * (1.0 + terminal_growth)) / (wacc - terminal_growth);
    let pv_tv = terminal_value / (1.0 + wacc).powi(years as i32);
    let enterprise_value = pv_fcfs + pv_tv;
    let equity_value = enterprise_value + cash - debt;
    let implied_price = (equity_value / shares).max(0.0);

    (
        projected,
        pv_fcfs,
        terminal_value,
        pv_tv,
        enterprise_value,
        equity_value,
        implied_price,
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrowthMetricsResult {
    pub symbol: String,
    pub latest_period: Option<String>,
    pub revenue_yoy_pct: Option<f64>,
    pub revenue_cagr_pct: Option<f64>,
    pub operating_income_yoy_pct: Option<f64>,
    pub net_income_yoy_pct: Option<f64>,
    pub fcf_yoy_pct: Option<f64>,
    pub years_covered: usize,
    pub evidence: Vec<EvidenceRef>,
}

/// 确定性计算收入、营业利润、净利润 YoY 与多期 CAGR（输入假定按时间降序或自动排序）。
pub fn calculate_growth_rates(
    symbol: &str,
    income_rows: &[IncomeStatementRow],
    cash_flows: &[CashFlowRow],
) -> GrowthMetricsResult {
    let mut sorted_inc = income_rows.to_vec();
    sorted_inc.sort_by(|a, b| b.date.cmp(&a.date));

    let mut sorted_cf = cash_flows.to_vec();
    sorted_cf.sort_by(|a, b| b.date.cmp(&a.date));

    let latest_period = sorted_inc.first().map(|r| r.date.clone());
    let revenue_yoy_pct = pct_change_opt(
        sorted_inc.first().and_then(|r| r.revenue),
        sorted_inc.get(1).and_then(|r| r.revenue),
    );
    let operating_income_yoy_pct = pct_change_opt(
        sorted_inc.first().and_then(|r| r.operating_income),
        sorted_inc.get(1).and_then(|r| r.operating_income),
    );
    let net_income_yoy_pct = pct_change_opt(
        sorted_inc.first().and_then(|r| r.net_income),
        sorted_inc.get(1).and_then(|r| r.net_income),
    );
    let fcf_yoy_pct = pct_change_opt(
        sorted_cf.first().and_then(|r| r.free_cash_flow),
        sorted_cf.get(1).and_then(|r| r.free_cash_flow),
    );

    let revenue_cagr_pct = if sorted_inc.len() >= 2 {
        let newest = sorted_inc
            .first()
            .and_then(|r| r.revenue)
            .and_then(|d| d.to_f64());
        let oldest = sorted_inc
            .last()
            .and_then(|r| r.revenue)
            .and_then(|d| d.to_f64());
        let n = (sorted_inc.len() - 1) as f64;
        match (newest, oldest) {
            (Some(new_v), Some(old_v)) if new_v > 0.0 && old_v > 0.0 && n > 0.0 => {
                Some(((new_v / old_v).powf(1.0 / n) - 1.0) * 100.0)
            }
            _ => None,
        }
    } else {
        None
    };

    let mut evidence = Vec::new();
    let now = Utc::now();
    if let Some(yoy) = revenue_yoy_pct {
        evidence.push(EvidenceRef {
            id: Uuid::new_v4().to_string(),
            symbol: symbol.to_string(),
            metric: "revenue_yoy_pct".to_string(),
            value_text: format!("{yoy:.2}%"),
            currency: None,
            period: latest_period.clone(),
            fiscal_year: sorted_inc.first().and_then(|r| r.fiscal_year),
            formula: Some("(Rev_t - Rev_{t-1}) / |Rev_{t-1}| * 100".to_string()),
            source: "Folio Rust Growth Engine".to_string(),
            endpoint: "deterministic_calc/growth_rates".to_string(),
            origin_kind: DataOriginKind::ModelEstimate,
            retrieved_at: now,
        });
    }

    GrowthMetricsResult {
        symbol: symbol.to_string(),
        latest_period,
        revenue_yoy_pct,
        revenue_cagr_pct,
        operating_income_yoy_pct,
        net_income_yoy_pct,
        fcf_yoy_pct,
        years_covered: sorted_inc.len(),
        evidence,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerComparisonRow {
    pub symbol: String,
    pub company_name: String,
    pub sector: Option<String>,
    pub price: Option<Decimal>,
    pub market_cap: Option<Decimal>,
    pub latest_revenue: Option<Decimal>,
    pub revenue_yoy_pct: Option<f64>,
    pub gross_margin_pct: Option<f64>,
    pub operating_margin_pct: Option<f64>,
    pub free_cash_flow: Option<Decimal>,
    pub pe_ratio: Option<f64>,
    pub ev_to_ebitda: Option<f64>,
    pub roe_pct: Option<f64>,
}

/// 组装同业横向对比行，所有字段严格来自 FMP/Mock 结构化模型与确定性比率计算。
pub fn build_peer_comparison_row(
    profile: Option<&CompanyProfile>,
    quote: Option<&Quote>,
    incomes: &[IncomeStatementRow],
    cash_flows: &[CashFlowRow],
    metrics: &[KeyMetricsRow],
) -> PeerComparisonRow {
    let symbol = quote
        .map(|q| q.symbol.clone())
        .or_else(|| profile.map(|p| p.symbol.clone()))
        .unwrap_or_default();

    let mut sorted_inc = incomes.to_vec();
    sorted_inc.sort_by(|a, b| b.date.cmp(&a.date));

    let mut sorted_cf = cash_flows.to_vec();
    sorted_cf.sort_by(|a, b| b.date.cmp(&a.date));

    let mut sorted_m = metrics.to_vec();
    sorted_m.sort_by(|a, b| b.date.cmp(&a.date));

    let latest_inc = sorted_inc.first();
    let prev_inc = sorted_inc.get(1);
    let latest_cf = sorted_cf.first();
    let latest_m = sorted_m.first();

    let latest_rev = latest_inc.and_then(|r| r.revenue);
    let gross_margin_pct = match (
        latest_inc
            .and_then(|r| r.gross_profit)
            .and_then(|d| d.to_f64()),
        latest_rev.and_then(|d| d.to_f64()),
    ) {
        (Some(gp), Some(rev)) if rev > 0.0 => Some((gp / rev) * 100.0),
        _ => None,
    };

    let operating_margin_pct = match (
        latest_inc
            .and_then(|r| r.operating_income)
            .and_then(|d| d.to_f64()),
        latest_rev.and_then(|d| d.to_f64()),
    ) {
        (Some(op), Some(rev)) if rev > 0.0 => Some((op / rev) * 100.0),
        _ => None,
    };

    PeerComparisonRow {
        symbol,
        company_name: profile
            .map(|p| p.company_name.clone())
            .or_else(|| quote.and_then(|q| q.name.clone()))
            .unwrap_or_default(),
        sector: profile.and_then(|p| p.sector.clone()),
        price: quote
            .map(|q| q.price)
            .or_else(|| profile.and_then(|p| p.price)),
        market_cap: quote
            .and_then(|q| q.market_cap)
            .or_else(|| profile.and_then(|p| p.market_cap)),
        latest_revenue: latest_rev,
        revenue_yoy_pct: pct_change_opt(latest_rev, prev_inc.and_then(|r| r.revenue)),
        gross_margin_pct,
        operating_margin_pct,
        free_cash_flow: latest_cf.and_then(|r| r.free_cash_flow),
        pe_ratio: latest_m.and_then(|m| m.pe_ratio),
        ev_to_ebitda: latest_m.and_then(|m| m.ev_to_ebitda),
        roe_pct: latest_m.and_then(|m| m.roe).map(|v| v * 100.0),
    }
}

/// 从最新财报和行情自动构造默认 DCF 初始参数（用于 UI 一键载入与 Agent 估值工具）。
pub fn default_dcf_input_from_fundamentals(
    symbol: &str,
    quote: Option<&Quote>,
    income: Option<&IncomeStatementRow>,
    balance: Option<&BalanceSheetRow>,
    cash_flow: Option<&CashFlowRow>,
) -> DcfInput {
    let base_fcf = cash_flow
        .and_then(|c| c.free_cash_flow)
        .unwrap_or_else(|| Decimal::from(10_000_000_000i64));
    let total_cash = balance
        .and_then(|b| b.cash_and_cash_equivalents)
        .unwrap_or(Decimal::ZERO)
        + balance
            .and_then(|b| b.short_term_investments)
            .unwrap_or(Decimal::ZERO);
    let total_debt = balance.and_then(|b| b.total_debt).unwrap_or(Decimal::ZERO);
    let diluted_shares = income
        .and_then(|i| i.weighted_average_shs_out_dil)
        .filter(|&s| s > 0)
        .unwrap_or(1_000_000_000);

    DcfInput {
        symbol: symbol.to_uppercase(),
        base_fcf,
        growth_rate_yr1_to_5: 0.14,
        wacc: 0.095,
        terminal_growth_rate: 0.03,
        projection_years: 5,
        total_cash,
        total_debt,
        diluted_shares,
        current_price: quote.map(|q| q.price),
        currency: quote
            .map(|q| q.currency.clone())
            .unwrap_or_else(|| "USD".to_string()),
    }
}

fn pct_change_opt(curr: Option<Decimal>, prev: Option<Decimal>) -> Option<f64> {
    let c = curr?.to_f64()?;
    let p = prev?.to_f64()?;
    if p.abs() < 1e-9 {
        None
    } else {
        Some(((c - p) / p.abs()) * 100.0)
    }
}

fn dec_from_f64(value: f64, scale: u32) -> Decimal {
    if !value.is_finite() {
        return Decimal::ZERO;
    }
    Decimal::from_f64_retain(value)
        .unwrap_or(Decimal::ZERO)
        .round_dp(scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculate_dcf_rejects_percentage_mistakes_and_invalid_bounds() {
        let base = DcfInput {
            symbol: "NVDA".to_string(),
            base_fcf: Decimal::from(10_000_000_000i64),
            growth_rate_yr1_to_5: 0.15,
            wacc: 9.5, // 误传百分比 9.5 而非 0.095
            terminal_growth_rate: 0.03,
            projection_years: 5,
            total_cash: Decimal::ZERO,
            total_debt: Decimal::ZERO,
            diluted_shares: 1_000_000_000,
            current_price: Some(Decimal::from(100)),
            currency: "USD".to_string(),
        };
        let err_wacc = calculate_dcf(&base).unwrap_err();
        assert!(err_wacc.contains("decimal rate"), "got: {err_wacc}");

        let bad_growth = DcfInput {
            wacc: 0.095,
            growth_rate_yr1_to_5: 15.0,
            ..base.clone()
        };
        let err_g = calculate_dcf(&bad_growth).unwrap_err();
        assert!(err_g.contains("decimal rate"), "got: {err_g}");

        let bad_tg = DcfInput {
            wacc: 0.095,
            terminal_growth_rate: 3.0,
            ..base
        };
        let err_tg = calculate_dcf(&bad_tg).unwrap_err();
        assert!(err_tg.contains("decimal rate"), "got: {err_tg}");
    }
}
