use gpui_kit::{
    App, FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled,
    assets::IconName,
    component::scroll::ScrollableElement,
    component::spinner::Spinner,
    component::{Sizable as _, Size},
    div,
    prelude::FluentBuilder as _,
    px,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use folio_finance::{FinancialStatements, currency_symbol};
use folio_storage::FastInsightRecord;

use crate::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementSubTab {
    Income,
    Balance,
    CashFlow,
    Metrics,
    Ratios,
}

impl StatementSubTab {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Income => "利润表",
            Self::Balance => "资产负债表",
            Self::CashFlow => "现金流量表",
            Self::Metrics => "核心估值指标",
            Self::Ratios => "盈利与偿债比率",
        }
    }

    pub const ALL: [Self; 5] = [
        Self::Income,
        Self::Balance,
        Self::CashFlow,
        Self::Metrics,
        Self::Ratios,
    ];
}

#[derive(Debug, Clone)]
pub struct InspectedCellEvidence {
    pub symbol: String,
    pub metric: String,
    pub period: String,
    pub value: String,
    pub source: String,
    pub endpoint: String,
}

pub type QuickExplainCellCb = Box<dyn Fn(InspectedCellEvidence, &mut App)>;

pub struct FinancialsQuickExplainProps<'a> {
    pub loading: bool,
    pub result: Option<&'a FastInsightRecord>,
    pub on_quick_explain: QuickExplainCellCb,
}

#[allow(clippy::too_many_arguments)]
pub fn render_financials_view(
    symbol: &str,
    statements: Option<&FinancialStatements>,
    is_loading: bool,
    error_msg: Option<&str>,
    active_sub_tab: StatementSubTab,
    inspected: Option<&InspectedCellEvidence>,
    quick_explain: FinancialsQuickExplainProps<'_>,
    on_select_sub_tab: impl Fn(StatementSubTab, &mut App) + Clone + 'static,
    on_inspect: impl Fn(InspectedCellEvidence, &mut App) + Clone + 'static,
    on_clear_inspect: impl Fn(&mut App) + 'static,
    on_retry: impl Fn(&mut App) + 'static,
    on_ask_agent: impl Fn(String, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let mut root = div()
        .size_full()
        .flex()
        .flex_col()
        .gap_3()
        .p_3()
        .bg(theme::bg_root());

    let mut tabs_row = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .flex_wrap()
        .border_b_1()
        .border_color(theme::border_subtle())
        .pb_2();

    let mut sub_pills = div().flex().items_center().gap_1().flex_wrap();
    for tab in StatementSubTab::ALL {
        let is_active = tab == active_sub_tab;
        let cb = on_select_sub_tab.clone();
        sub_pills = sub_pills.child(
            div()
                .id(("fin-subtab", tab as usize))
                .px_2p5()
                .py_1()
                .rounded_md()
                .whitespace_nowrap()
                .text_xs()
                .font_weight(if is_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .cursor_pointer()
                .bg(if is_active {
                    theme::accent_bg()
                } else {
                    theme::bg_surface()
                })
                .border_1()
                .border_color(if is_active {
                    theme::border_focus()
                } else {
                    theme::border_subtle()
                })
                .hover(|s| s.bg(theme::bg_hover()))
                .active(|s| s.bg(theme::bg_active_tab()))
                .text_color(if is_active {
                    theme::accent_text()
                } else {
                    theme::text_secondary()
                })
                .on_click(move |_, _, cx| cb(tab, cx))
                .child(tab.label()),
        );
    }
    tabs_row = tabs_row.child(sub_pills);

    if let Some(stmts) = statements {
        let sym = stmts.symbol.clone();
        let tab_label = active_sub_tab.label();
        let ask_cb = on_ask_agent.clone();
        tabs_row = tabs_row.child(
            div()
                .id("btn-fin-ask-agent")
                .whitespace_nowrap()
                .px_3()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .bg(theme::button_surface())
                .border_1()
                .border_color(theme::border_strong())
                .hover(|s| s.bg(theme::button_surface_hover()))
                .active(|s| s.bg(theme::button_surface_active()))
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_primary())
                .on_click(move |_, _, cx| {
                    ask_cb(
                        format!(
                            "请围绕 {sym} 的「{tab_label}」展开深度解读，分析近几期趋势变化、财务质量与潜在风险。"
                        ),
                        cx,
                    );
                })
                .child(theme::icon_xs(IconName::BookOpen, theme::accent_text()))
                .child("解读当前报表"),
        );
    }

    root = root.child(tabs_row);

    let Some(stmts) = statements else {
        let state_card = if is_loading {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2p5()
                .child(
                    Spinner::new()
                        .with_size(Size::Medium)
                        .color(theme::accent_text()),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .child(format!("正在加载 {symbol} 财务报表")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("正在读取利润表、资产负债表、现金流量表与估值比率..."),
                )
                .into_any_element()
        } else if let Some(err) = error_msg {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2p5()
                .child(theme::icon_md(IconName::CircleAlert, theme::status_err()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(format!("{symbol} 财务报表加载失败")),
                )
                .child(
                    div()
                        .max_w(px(460.0))
                        .text_center()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child(err.to_string()),
                )
                .child(
                    div()
                        .id("btn-fin-retry")
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(theme::accent_primary())
                        .hover(|s| s.bg(theme::accent_hover()))
                        .active(|s| s.bg(theme::accent_active()))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::accent_on_fill())
                        .on_click(move |_, _, cx| on_retry(cx))
                        .child("重试加载报表"),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2p5()
                .child(theme::icon_md(IconName::Table, theme::text_muted()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(format!("{symbol} 暂无财务报表数据")),
                )
                .child(
                    div()
                        .max_w(px(420.0))
                        .text_center()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("当前数据源未返回历史财报记录，可点击下方按钮重新拉取。"),
                )
                .child(
                    div()
                        .id("btn-fin-reload-empty")
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(theme::button_surface())
                        .border_1()
                        .border_color(theme::border_strong())
                        .hover(|s| s.bg(theme::button_surface_hover()))
                        .active(|s| s.bg(theme::button_surface_active()))
                        .text_xs()
                        .text_color(theme::text_primary())
                        .on_click(move |_, _, cx| on_retry(cx))
                        .child("重新拉取财报"),
                )
                .into_any_element()
        };

        return root.child(
            div()
                .flex_1()
                .min_h_0()
                .p_6()
                .rounded_lg()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_center()
                .child(state_card),
        );
    };

    let rep_cur = stmts
        .income_statements
        .first()
        .map(|r| r.reported_currency.as_str())
        .or_else(|| {
            stmts
                .balance_sheets
                .first()
                .map(|r| r.reported_currency.as_str())
        })
        .or_else(|| {
            stmts
                .cash_flows
                .first()
                .map(|r| r.reported_currency.as_str())
        })
        .unwrap_or("USD");
    let cur_sym = currency_symbol(rep_cur);

    type TableMatrix = (Vec<String>, Vec<(String, Vec<String>, &'static str)>);
    let (headers, rows): TableMatrix = match active_sub_tab {
        StatementSubTab::Income => {
            let hdrs = stmts
                .income_statements
                .iter()
                .map(|r| r.date.clone())
                .collect();
            let r = vec![
                (
                    "营业收入 (Revenue)".to_string(),
                    stmts
                        .income_statements
                        .iter()
                        .map(|x| fmt_money(x.revenue, cur_sym))
                        .collect(),
                    "income-statement",
                ),
                (
                    "毛利润 (Gross Profit)".to_string(),
                    stmts
                        .income_statements
                        .iter()
                        .map(|x| fmt_money(x.gross_profit, cur_sym))
                        .collect(),
                    "income-statement",
                ),
                (
                    "研发费用 (R&D)".to_string(),
                    stmts
                        .income_statements
                        .iter()
                        .map(|x| fmt_money(x.research_and_development_expenses, cur_sym))
                        .collect(),
                    "income-statement",
                ),
                (
                    "营业利润 (Operating Income)".to_string(),
                    stmts
                        .income_statements
                        .iter()
                        .map(|x| fmt_money(x.operating_income, cur_sym))
                        .collect(),
                    "income-statement",
                ),
                (
                    "息税折旧摊销前利润 (EBITDA)".to_string(),
                    stmts
                        .income_statements
                        .iter()
                        .map(|x| fmt_money(x.ebitda, cur_sym))
                        .collect(),
                    "income-statement",
                ),
                (
                    "净利润 (Net Income)".to_string(),
                    stmts
                        .income_statements
                        .iter()
                        .map(|x| fmt_money(x.net_income, cur_sym))
                        .collect(),
                    "income-statement",
                ),
                (
                    "摊薄每股收益 (EPS Diluted)".to_string(),
                    stmts
                        .income_statements
                        .iter()
                        .map(|x| {
                            x.eps_diluted
                                .map(|v| format!("{cur_sym}{v:.2}"))
                                .unwrap_or_else(|| "-".into())
                        })
                        .collect(),
                    "income-statement",
                ),
            ];
            (hdrs, r)
        }
        StatementSubTab::Balance => {
            let hdrs = stmts
                .balance_sheets
                .iter()
                .map(|r| r.date.clone())
                .collect();
            let r = vec![
                (
                    "现金及现金等价物".to_string(),
                    stmts
                        .balance_sheets
                        .iter()
                        .map(|x| fmt_money(x.cash_and_cash_equivalents, cur_sym))
                        .collect(),
                    "balance-sheet-statement",
                ),
                (
                    "短期投资".to_string(),
                    stmts
                        .balance_sheets
                        .iter()
                        .map(|x| fmt_money(x.short_term_investments, cur_sym))
                        .collect(),
                    "balance-sheet-statement",
                ),
                (
                    "流动资产合计".to_string(),
                    stmts
                        .balance_sheets
                        .iter()
                        .map(|x| fmt_money(x.total_current_assets, cur_sym))
                        .collect(),
                    "balance-sheet-statement",
                ),
                (
                    "总资产 (Total Assets)".to_string(),
                    stmts
                        .balance_sheets
                        .iter()
                        .map(|x| fmt_money(x.total_assets, cur_sym))
                        .collect(),
                    "balance-sheet-statement",
                ),
                (
                    "总债务 (Total Debt)".to_string(),
                    stmts
                        .balance_sheets
                        .iter()
                        .map(|x| fmt_money(x.total_debt, cur_sym))
                        .collect(),
                    "balance-sheet-statement",
                ),
                (
                    "总负债 (Total Liabilities)".to_string(),
                    stmts
                        .balance_sheets
                        .iter()
                        .map(|x| fmt_money(x.total_liabilities, cur_sym))
                        .collect(),
                    "balance-sheet-statement",
                ),
                (
                    "股东权益合计".to_string(),
                    stmts
                        .balance_sheets
                        .iter()
                        .map(|x| fmt_money(x.total_stockholders_equity, cur_sym))
                        .collect(),
                    "balance-sheet-statement",
                ),
            ];
            (hdrs, r)
        }
        StatementSubTab::CashFlow => {
            let hdrs = stmts.cash_flows.iter().map(|r| r.date.clone()).collect();
            let r = vec![
                (
                    "经营活动现金流 (OCF)".to_string(),
                    stmts
                        .cash_flows
                        .iter()
                        .map(|x| fmt_money(x.operating_cash_flow, cur_sym))
                        .collect(),
                    "cash-flow-statement",
                ),
                (
                    "资本开支 (CapEx)".to_string(),
                    stmts
                        .cash_flows
                        .iter()
                        .map(|x| fmt_money(x.capital_expenditure, cur_sym))
                        .collect(),
                    "cash-flow-statement",
                ),
                (
                    "自由现金流 (FCF)".to_string(),
                    stmts
                        .cash_flows
                        .iter()
                        .map(|x| fmt_money(x.free_cash_flow, cur_sym))
                        .collect(),
                    "cash-flow-statement",
                ),
                (
                    "股份回购支出".to_string(),
                    stmts
                        .cash_flows
                        .iter()
                        .map(|x| fmt_money(x.common_stock_repurchased, cur_sym))
                        .collect(),
                    "cash-flow-statement",
                ),
                (
                    "现金分红支出".to_string(),
                    stmts
                        .cash_flows
                        .iter()
                        .map(|x| fmt_money(x.dividends_paid, cur_sym))
                        .collect(),
                    "cash-flow-statement",
                ),
            ];
            (hdrs, r)
        }
        StatementSubTab::Metrics => {
            let hdrs = stmts.key_metrics.iter().map(|r| r.date.clone()).collect();
            let r = vec![
                (
                    "总市值 (Market Cap)".to_string(),
                    stmts
                        .key_metrics
                        .iter()
                        .map(|x| fmt_money(x.market_cap, cur_sym))
                        .collect(),
                    "key-metrics",
                ),
                (
                    "企业价值 (EV)".to_string(),
                    stmts
                        .key_metrics
                        .iter()
                        .map(|x| fmt_money(x.enterprise_value, cur_sym))
                        .collect(),
                    "key-metrics",
                ),
                (
                    "市盈率 (P/E)".to_string(),
                    stmts
                        .key_metrics
                        .iter()
                        .map(|x| fmt_mult(x.pe_ratio))
                        .collect(),
                    "key-metrics",
                ),
                (
                    "EV / EBITDA".to_string(),
                    stmts
                        .key_metrics
                        .iter()
                        .map(|x| fmt_mult(x.ev_to_ebitda))
                        .collect(),
                    "key-metrics",
                ),
                (
                    "市销率 (P/S)".to_string(),
                    stmts
                        .key_metrics
                        .iter()
                        .map(|x| fmt_mult(x.price_to_sales_ratio))
                        .collect(),
                    "key-metrics",
                ),
                (
                    "净资产收益率 (ROE)".to_string(),
                    stmts.key_metrics.iter().map(|x| fmt_pct(x.roe)).collect(),
                    "key-metrics",
                ),
                (
                    "投入资本回报率 (ROIC)".to_string(),
                    stmts.key_metrics.iter().map(|x| fmt_pct(x.roic)).collect(),
                    "key-metrics",
                ),
            ];
            (hdrs, r)
        }
        StatementSubTab::Ratios => {
            let hdrs = stmts.ratios.iter().map(|r| r.date.clone()).collect();
            let r = vec![
                (
                    "毛利率 (Gross Margin)".to_string(),
                    stmts
                        .ratios
                        .iter()
                        .map(|x| fmt_pct(x.gross_profit_margin))
                        .collect(),
                    "ratios",
                ),
                (
                    "营业利润率 (Operating Margin)".to_string(),
                    stmts
                        .ratios
                        .iter()
                        .map(|x| fmt_pct(x.operating_profit_margin))
                        .collect(),
                    "ratios",
                ),
                (
                    "净利率 (Net Margin)".to_string(),
                    stmts
                        .ratios
                        .iter()
                        .map(|x| fmt_pct(x.net_profit_margin))
                        .collect(),
                    "ratios",
                ),
                (
                    "流动比率 (Current Ratio)".to_string(),
                    stmts
                        .ratios
                        .iter()
                        .map(|x| fmt_mult(x.current_ratio))
                        .collect(),
                    "ratios",
                ),
                (
                    "产权比率 (Debt / Equity)".to_string(),
                    stmts
                        .ratios
                        .iter()
                        .map(|x| fmt_mult(x.debt_to_equity_ratio))
                        .collect(),
                    "ratios",
                ),
                (
                    "资产周转率 (Asset Turnover)".to_string(),
                    stmts
                        .ratios
                        .iter()
                        .map(|x| fmt_mult(x.asset_turnover))
                        .collect(),
                    "ratios",
                ),
            ];
            (hdrs, r)
        }
    };

    if headers.is_empty() {
        return root.child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(theme::tab_switch_transition(
                    ("fin-subtab-empty", active_sub_tab as usize),
                    div()
                        .size_full()
                        .p_6()
                        .rounded_lg()
                        .bg(theme::bg_surface())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(theme::icon_md(IconName::Table, theme::text_muted()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(format!(
                                    "{} 的「{}」暂无报告期数据",
                                    stmts.symbol,
                                    active_sub_tab.label()
                                )),
                        )
                        .child(
                            div()
                                .max_w(px(420.0))
                                .text_center()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child("请切换至其他报表标签，或检查数据源接口权限配置。"),
                        ),
                )),
        );
    }

    let min_table_w =
        230.0 + (headers.len().max(1) as f32) * 116.0 + theme::SCROLLBAR_GUTTER_PX + 20.0;

    let mut table_track = div()
        .min_w(px(min_table_w))
        .w_full()
        .flex()
        .flex_col()
        .pb(px(theme::SCROLLBAR_GUTTER_PX));

    let inner_r = theme::concentric_inner_radius_px(theme::RADIUS_ROW_PX, 1.0);
    let mut header_row = div()
        .flex()
        .items_center()
        .pl_3()
        .pr(px(theme::SCROLLBAR_GUTTER_PX + 4.0))
        .py_2p5()
        .rounded_t(px(inner_r))
        .bg(theme::bg_elevated())
        .border_b_1()
        .border_color(theme::border_strong())
        .child(
            div()
                .w(px(230.0))
                .flex_shrink_0()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_secondary())
                .child("财务指标"),
        );
    for h in &headers {
        header_row = header_row.child(
            div()
                .flex_1()
                .min_w(px(116.0))
                .px_1p5()
                .whitespace_nowrap()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .font_family(theme::mono_font())
                .text_right()
                .text_color(theme::text_secondary())
                .child(h.clone()),
        );
    }
    table_track = table_track.child(header_row);

    let total_rows = rows.len();
    for (row_idx, (metric, vals, endpoint)) in rows.into_iter().enumerate() {
        let is_last_row = row_idx + 1 == total_rows;
        let row_bg = if row_idx % 2 == 0 {
            theme::bg_surface()
        } else {
            theme::bg_root()
        };
        let mut row_el = theme::apply_grouped_row_radius(
            div()
                .flex()
                .items_center()
                .pl_3()
                .pr(px(theme::SCROLLBAR_GUTTER_PX + 4.0))
                .py_2()
                .bg(row_bg),
            false,
            is_last_row,
            inner_r,
        )
        .when(!is_last_row, |el| {
            el.border_b_1().border_color(theme::border_subtle())
        })
        .hover(|s| s.bg(theme::bg_elevated()))
            .child(
                div()
                    .w(px(230.0))
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_primary())
                    .child(metric.clone()),
            );

        for (col_idx, val) in vals.into_iter().enumerate() {
            let period = headers.get(col_idx).cloned().unwrap_or_default();
            let is_selected = inspected.is_some_and(|ins| {
                ins.metric == metric && ins.period == period && ins.symbol == stmts.symbol
            });
            let ev = InspectedCellEvidence {
                symbol: stmts.symbol.clone(),
                metric: metric.clone(),
                period,
                value: val.clone(),
                source: stmts.source.clone(),
                endpoint: endpoint.to_string(),
            };
            let cb = on_inspect.clone();
            row_el = row_el.child(
                div()
                    .id(("fin-cell", row_idx * 16 + col_idx))
                    .flex_1()
                    .min_w(px(116.0))
                    .whitespace_nowrap()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .text_xs()
                    .font_family(theme::mono_font())
                    .text_right()
                    .font_weight(if is_selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .cursor_pointer()
                    .bg(if is_selected {
                        theme::accent_bg()
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .border_1()
                    .border_color(if is_selected {
                        theme::border_focus()
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .text_color(if is_selected {
                        theme::accent_text()
                    } else {
                        theme::text_secondary()
                    })
                    .hover(|s| s.text_color(theme::text_primary()).bg(theme::bg_hover()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .on_click(move |_, _, cx| cb(ev.clone(), cx))
                    .child(val),
            );
        }

        table_track = table_track.child(row_el);
    }

    let table = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .rounded_lg()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_scrollbar()
                .id("financials-table-scroll")
                .child(table_track),
        );

    root = root.child(
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(theme::tab_switch_transition(
                ("fin-subtab-body", active_sub_tab as usize),
                table,
            )),
    );

    if let Some(ev) = inspected {
        let sym = ev.symbol.clone();
        let metric = ev.metric.clone();
        let period = ev.period.clone();
        let val = ev.value.clone();
        let ev_for_quick = ev.clone();
        let ask_cell_cb = on_ask_agent;
        let on_quick_explain = quick_explain.on_quick_explain;

        let is_quick_loading = quick_explain.loading;
        let audit_card = div()
            .w_full()
            .min_w_0()
            .rounded_lg()
            .p_3()
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::border_strong())
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.0))
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(theme::icon_xs(
                                        IconName::ShieldCheck,
                                        theme::accent_text(),
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .truncate()
                                            .child(format!(
                                                "{} · {} ({})",
                                                ev.symbol, ev.metric, ev.period
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .text_color(theme::text_secondary())
                                    .truncate()
                                    .child(format!(
                                        "{} · {} (/stable/{})",
                                        ev.value, ev.source, ev.endpoint
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("btn-audit-quick-explain")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .border_1()
                                    .when(is_quick_loading, |el| {
                                        el.cursor_not_allowed()
                                            .bg(theme::bg_surface())
                                            .border_color(theme::border_subtle())
                                            .text_color(theme::text_muted())
                                            .child(
                                                Spinner::new()
                                                    .with_size(Size::XSmall)
                                                    .color(theme::accent_text()),
                                            )
                                    })
                                    .when(!is_quick_loading, |el| {
                                        el.cursor_pointer()
                                            .bg(theme::button_surface())
                                            .border_color(theme::border_strong())
                                            .text_color(theme::text_primary())
                                            .hover(|s| s.bg(theme::button_surface_hover()))
                                            .active(|s| s.bg(theme::button_surface_active()))
                                            .on_click(move |_, _, cx| {
                                                on_quick_explain(ev_for_quick.clone(), cx);
                                            })
                                            .child(theme::icon_xs(
                                                IconName::Activity,
                                                theme::accent_text(),
                                            ))
                                    })
                                    .child(if is_quick_loading {
                                        "解读中..."
                                    } else {
                                        "快速解读"
                                    }),
                            )
                            .child(
                                div()
                                    .id("btn-audit-ask-agent")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .bg(theme::accent_primary())
                                    .hover(|s| s.bg(theme::accent_hover()))
                                    .active(|s| s.bg(theme::accent_active()))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::accent_on_fill())
                                    .on_click(move |_, _, cx| {
                                        ask_cell_cb(
                                            format!(
                                                "请结合 {sym} 在 {period} 报告期的「{metric}」（数值 {val}），分析其变动原因、行业对比分位及投资含义。"
                                            ),
                                            cx,
                                        );
                                    })
                                    .child(theme::icon_xs(
                                        IconName::BookOpen,
                                        theme::accent_on_fill(),
                                    ))
                                    .child("深度分析"),
                            )
                            .child(
                                div()
                                    .id("btn-audit-close")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .bg(theme::bg_surface())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .active(|s| s.bg(theme::bg_active_tab()))
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .on_click(move |_, _, cx| on_clear_inspect(cx))
                                    .child("关闭"),
                            ),
                    ),
            )
            .when(quick_explain.loading, |el| {
                el.child(
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(Spinner::new().with_size(Size::XSmall))
                        .child("正在生成指标快解..."),
                )
            })
            .when_some(quick_explain.result, |el, res| {
                let is_err = res.model_id == "error";
                let reveal_id = gpui_kit::SharedString::from(format!(
                    "fin-quick-explain-{}-{}-{}-{}",
                    ev.symbol, ev.metric, ev.period, res.model_id
                ));
                el.child(theme::section_reveal_transition(
                    reveal_id,
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .text_xs()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if is_err {
                                            theme::status_err()
                                        } else {
                                            theme::accent_text()
                                        })
                                        .when(is_err, |h| {
                                            h.child(theme::icon_xs(
                                                IconName::CircleAlert,
                                                theme::status_err(),
                                            ))
                                        })
                                        .child(if is_err { "快解失败" } else { "指标快解" }),
                                )
                                .child(
                                    div()
                                        .font_family(theme::mono_font())
                                        .text_color(theme::text_muted())
                                        .child(res.model_id.clone()),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .line_height(px(18.0))
                                .text_color(if is_err {
                                    theme::status_err()
                                } else {
                                    theme::text_primary()
                                })
                                .child(res.summary_text.clone()),
                        ),
                ))
            });

        // 以固定 ID 作为 key：仅在抽屉初次展开时执行过渡，避免快速点选相邻单元格时抽屉反复抖动。
        root = root.child(theme::panel_reveal_transition(
            "fin-audit-drawer",
            10.0,
            theme::MOTION_DURATION_SECTION_MS,
            audit_card,
        ));
    }

    root
}

fn fmt_money(val: Option<Decimal>, sym: &str) -> String {
    let Some(d) = val else {
        return theme::EMPTY_VALUE.to_string();
    };
    let f = d.to_f64().unwrap_or(0.0);
    let abs = f.abs();
    if abs >= 1e9 {
        format!("{sym}{:.2}B", f / 1e9)
    } else if abs >= 1e6 {
        format!("{sym}{:.2}M", f / 1e6)
    } else {
        format!("{sym}{f:.2}")
    }
}

fn fmt_mult(val: Option<f64>) -> String {
    val.map(|v| format!("{v:.2}x"))
        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string())
}

fn fmt_pct(val: Option<f64>) -> String {
    val.map(|v| format!("{:.1}%", v * 100.0))
        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string())
}
