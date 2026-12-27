use gpui_kit::{
    App, FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled,
    assets::IconName,
    component::scroll::ScrollableElement,
    component::spinner::Spinner,
    component::{Sizable as _, Size},
    div,
    prelude::FluentBuilder as _,
    px, relative,
};
use rust_decimal::prelude::ToPrimitive;

use folio_finance::{DcfResult, MarketRegion, PeerComparisonRow};

use crate::theme;

#[allow(clippy::too_many_arguments)]
pub fn render_valuation_view(
    symbol: &str,
    currency_symbol: &'static str,
    wacc_pct: f64,
    growth_pct: f64,
    terminal_pct: f64,
    dcf: Option<&DcfResult>,
    is_loading_dcf: bool,
    is_loading_peers: bool,
    dcf_error: Option<&str>,
    peers: &[PeerComparisonRow],
    on_adjust_wacc: impl Fn(f64, &mut App) + Clone + 'static,
    on_adjust_growth: impl Fn(f64, &mut App) + Clone + 'static,
    on_run_peers: impl Fn(&mut App) + Clone + 'static,
    on_retry: impl Fn(&mut App) + 'static,
    on_ask_agent: impl Fn(String, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let mut container = div()
        .id("valuation-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .flex()
        .flex_col()
        .bg(theme::bg_root());

    let w_dec = on_adjust_wacc.clone();
    let w_inc = on_adjust_wacc;
    let g_dec = on_adjust_growth.clone();
    let g_inc = on_adjust_growth;
    let sym_owned = symbol.to_string();

    // 1. 顶部贴边控制条
    container = container.child(
        div()
            .px_3()
            .py_2()
            .pr(px(theme::SCROLLBAR_GUTTER_PX))
            .bg(theme::bg_sidebar())
            .border_b_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .whitespace_nowrap()
                    .child(theme::icon_sm(IconName::Calculator, theme::accent_text()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child(format!("{symbol} · DCF 估值")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .flex_wrap()
                    .child(param_stepper(
                        "WACC",
                        format!("{wacc_pct:.1}%"),
                        move |cx| w_dec(-0.5, cx),
                        move |cx| w_inc(0.5, cx),
                    ))
                    .child(param_stepper(
                        "5Y增速",
                        format!("{growth_pct:.1}%"),
                        move |cx| g_dec(-1.0, cx),
                        move |cx| g_inc(1.0, cx),
                    ))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(theme::bg_surface())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .text_xs()
                            .font_family(theme::mono_font())
                            .text_color(theme::text_secondary())
                            .child(format!("永续g {terminal_pct:.1}%")),
                    )
                    .child({
                        let cb_peers = on_run_peers.clone();
                        div()
                            .id("btn-refresh-peers")
                            .whitespace_nowrap()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .when(is_loading_peers, |el| {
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
                            .when(!is_loading_peers, |el| {
                                el.cursor_pointer()
                                    .bg(theme::button_surface())
                                    .border_color(theme::border_strong())
                                    .text_color(theme::text_primary())
                                    .hover(|s| s.bg(theme::button_surface_hover()))
                                    .active(|s| s.bg(theme::button_surface_active()))
                                    .on_click(move |_, _, cx| cb_peers(cx))
                                    .child(theme::icon_xs(IconName::Layers, theme::text_secondary()))
                            })
                            .child(if is_loading_peers { "对比中..." } else { "同业对比" })
                    })
                    .child(
                        div()
                            .id("btn-dcf-ask-agent")
                            .whitespace_nowrap()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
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
                                on_ask_agent(
                                    format!(
                                        "请审查当前对 {sym_owned} 设置的 DCF 估值假设（WACC={wacc_pct:.1}%、5年FCF增速={growth_pct:.1}%、永续增长={terminal_pct:.1}%）是否合理，并结合行业基本面给出多空情景区间。"
                                    ),
                                    cx,
                                );
                            })
                            .child(theme::icon_xs(IconName::Compass, theme::accent_on_fill()))
                            .child("审查假设"),
                    ),
            ),
    );

    let inner_r = theme::concentric_inner_radius_px(theme::RADIUS_ROW_PX, 1.0);
    let mut body = div()
        .w_full()
        .p_3()
        .pr(px(theme::SCROLLBAR_GUTTER_PX))
        .flex()
        .flex_col()
        .gap_3();

    if let Some(res) = dcf {
        let upside = res.upside_percent;
        let (upside_str, upside_verdict, upside_color, upside_bg) = match upside {
            Some(u) if u >= 0.0 => (
                format!("▲ {u:+.1}%"),
                "具备安全边际",
                theme::gain_color(),
                theme::gain_bg(),
            ),
            Some(u) => (
                format!("▼ {u:+.1}%"),
                "估值偏贵",
                theme::loss_color(),
                theme::loss_bg(),
            ),
            None => (
                theme::EMPTY_VALUE.to_string(),
                "缺少报价",
                theme::text_secondary(),
                theme::bg_elevated(),
            ),
        };

        // 2. 决策优先的扁平 KPI 条（2:1 响应式比例，统一 rounded_lg 卡片）
        body = body.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2p5()
                .child(
                    div()
                        .flex_basis(px(320.0))
                        .flex_grow(2.0)
                        .min_w(px(300.0))
                        .px_3p5()
                        .py_3()
                        .rounded_lg()
                        .bg(theme::bg_surface())
                        .border_1()
                        .border_color(theme::border_strong())
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .child("隐含每股内在价值 (DCF)"),
                                )
                                .child(
                                    div()
                                        .text_2xl()
                                        .font_weight(FontWeight::BOLD)
                                        .font_family(theme::mono_font())
                                        .text_color(theme::text_primary())
                                        .child(format!(
                                            "{currency_symbol}{:.2}",
                                            res.implied_share_price
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .items_end()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::text_muted())
                                                .child("现价"),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .font_family(theme::mono_font())
                                                .text_right()
                                                .whitespace_nowrap()
                                                .text_color(theme::text_primary())
                                                .child(
                                                    res.current_price
                                                        .map(|p| format!("{currency_symbol}{p:.2}"))
                                                        .unwrap_or_else(|| {
                                                            theme::EMPTY_VALUE.to_string()
                                                        }),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(upside_bg)
                                        .flex()
                                        .flex_col()
                                        .items_end()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::BOLD)
                                                .font_family(theme::mono_font())
                                                .text_right()
                                                .whitespace_nowrap()
                                                .text_color(upside_color)
                                                .child(upside_str),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .whitespace_nowrap()
                                                .text_color(upside_color)
                                                .child(upside_verdict),
                                        ),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_basis(px(220.0))
                        .flex_grow(1.0)
                        .min_w(px(220.0))
                        .rounded_lg()
                        .bg(theme::bg_surface())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .child(secondary_metric_row(
                            "企业价值 (EV)",
                            format!(
                                "{currency_symbol}{:.1}B",
                                res.enterprise_value.to_f64().unwrap_or(0.0) / 1e9
                            ),
                            true,
                        ))
                        .child(secondary_metric_row(
                            "股权价值 (Equity)",
                            format!(
                                "{currency_symbol}{:.1}B",
                                res.equity_value.to_f64().unwrap_or(0.0) / 1e9
                            ),
                            false,
                        )),
                ),
        );

        // 3. 5 年预测 FCF 现金流进度网格
        let max_pv = res
            .projected_years
            .iter()
            .filter_map(|yr| yr.present_value_fcf.to_f64())
            .fold(1.0_f64, f64::max)
            .max(1.0);

        let mut proj_card = div()
            .rounded_lg()
            .bg(theme::bg_surface())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .flex_col()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_t(px(inner_r))
                    .bg(theme::bg_elevated())
                    .border_b_1()
                    .border_color(theme::border_strong())
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_secondary())
                    .child("未来 5 年预测自由现金流（FCF）折现分解"),
            );

        let total_years = res.projected_years.len();
        let mut proj_track = div().min_w(px(460.0)).w_full().flex().flex_col();
        for (y_idx, yr) in res.projected_years.iter().enumerate() {
            let fcf_b = yr.projected_fcf.to_f64().unwrap_or(0.0) / 1e9;
            let pv_val = yr.present_value_fcf.to_f64().unwrap_or(0.0);
            let pv_b = pv_val / 1e9;
            let bar_ratio = (pv_val / max_pv).clamp(0.05, 1.0) as f32;
            let is_last = y_idx + 1 == total_years;

            proj_track = proj_track.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_1p5()
                    .when(is_last, |el| el.rounded_b(px(inner_r)))
                    .when(!is_last, |el| {
                        el.border_b_1().border_color(theme::border_subtle())
                    })
                    .text_xs()
                    .child(
                        div()
                            .w(px(56.0))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .child(format!("第 +{} 年", yr.year_index)),
                    )
                    .child(
                        div()
                            .w(px(110.0))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .font_family(theme::mono_font())
                            .text_right()
                            .text_color(theme::text_primary())
                            .child(format!("FCF {currency_symbol}{fcf_b:.2}B")),
                    )
                    .child(
                        div()
                            .w(px(96.0))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .font_family(theme::mono_font())
                            .text_right()
                            .text_color(theme::text_muted())
                            .child(format!("因子 {:.4}", yr.discount_factor)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(40.0))
                            .h(px(6.0))
                            .rounded_sm()
                            .bg(theme::bg_root())
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(bar_ratio))
                                    .rounded_sm()
                                    .bg(theme::accent_primary()),
                            ),
                    )
                    .child(
                        div()
                            .w(px(108.0))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .font_family(theme::mono_font())
                            .text_right()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_primary())
                            .child(format!("现值 {currency_symbol}{pv_b:.2}B")),
                    ),
            );
        }
        proj_card = proj_card.child(
            div()
                .w_full()
                .min_w_0()
                .overflow_x_scrollbar()
                .id("dcf-proj-x-scroll")
                .child(proj_track),
        );
        body = body.child(proj_card);

        // 4. 二维敏感性安全边际紧凑网格（行 WACC × 列 永续增长率 g）
        let cur_p = res.current_price.and_then(|d| d.to_f64()).unwrap_or(0.0);
        let mut waccs: Vec<f64> = Vec::new();
        let mut growths: Vec<f64> = Vec::new();
        for cell in &res.sensitivity_matrix {
            if !waccs.iter().any(|&w| (w - cell.wacc).abs() < 1e-6) {
                waccs.push(cell.wacc);
            }
            if !growths
                .iter()
                .any(|&g| (g - cell.terminal_growth).abs() < 1e-6)
            {
                growths.push(cell.terminal_growth);
            }
        }
        waccs.sort_by(|a, b| a.total_cmp(b));
        growths.sort_by(|a, b| a.total_cmp(b));

        let mut sens_card = div()
            .w_full()
            .min_w_0()
            .rounded_lg()
            .bg(theme::bg_surface())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .flex_col()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_t(px(inner_r))
                    .bg(theme::bg_elevated())
                    .border_b_1()
                    .border_color(theme::border_strong())
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .child("敏感性安全边际矩阵 (WACC × 永续 g)"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("▲ 安全边际 / ▼ 偏贵 · 亮框基准"),
                    ),
            );

        let min_matrix_w = 72.0 + (growths.len().max(1) as f32) * 96.0 + 16.0;
        let mut sens_track = div()
            .min_w(px(min_matrix_w))
            .w_full()
            .flex()
            .flex_col()
            .pb(px(theme::SCROLLBAR_GUTTER_PX));

        let mut matrix_header = div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1p5()
            .bg(theme::bg_elevated())
            .border_b_1()
            .border_color(theme::border_subtle())
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .font_family(theme::mono_font())
            .text_color(theme::text_secondary())
            .child(div().w(px(68.0)).flex_shrink_0().child("WACC \\ g"));

        for &g in &growths {
            matrix_header = matrix_header.child(
                div()
                    .flex_1()
                    .min_w(px(88.0))
                    .px_1p5()
                    .whitespace_nowrap()
                    .text_right()
                    .child(format!("g {:.2}%", g * 100.0)),
            );
        }
        sens_track = sens_track.child(matrix_header);

        let total_waccs = waccs.len();
        for (w_idx, &w) in waccs.iter().enumerate() {
            let mut row_el = div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                .when(w_idx + 1 < total_waccs, |el| {
                    el.border_b_1().border_color(theme::border_subtle())
                })
                .child(
                    div()
                        .w(px(68.0))
                        .flex_shrink_0()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .font_family(theme::mono_font())
                        .text_color(theme::text_secondary())
                        .whitespace_nowrap()
                        .child(format!("W {:.1}%", w * 100.0)),
                );

            for &g in &growths {
                let matched = res
                    .sensitivity_matrix
                    .iter()
                    .find(|c| (c.wacc - w).abs() < 1e-6 && (c.terminal_growth - g).abs() < 1e-6);
                if let Some(cell) = matched {
                    let cell_p = cell.implied_share_price.to_f64().unwrap_or(0.0);
                    let margin_pct = if cur_p > 0.0 {
                        (cell_p - cur_p) / cur_p * 100.0
                    } else {
                        0.0
                    };
                    let (cell_bg, cell_fg, arrow) = if cur_p <= 0.0 {
                        (theme::bg_elevated(), theme::text_primary(), "")
                    } else if margin_pct >= 0.0 {
                        (theme::gain_bg(), theme::gain_color(), "▲")
                    } else {
                        (theme::loss_bg(), theme::loss_color(), "▼")
                    };
                    let is_base = (cell.wacc * 100.0 - wacc_pct).abs() < 0.05
                        && (cell.terminal_growth * 100.0 - terminal_pct).abs() < 0.05;

                    row_el = row_el.child(
                        div()
                            .flex_1()
                            .min_w(px(88.0))
                            .px_1p5()
                            .py_1()
                            .rounded_sm()
                            .bg(cell_bg)
                            .border_1()
                            .border_color(if is_base {
                                theme::border_focus()
                            } else {
                                theme::border_subtle()
                            })
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .text_xs()
                            .font_family(theme::mono_font())
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(if is_base {
                                        div()
                                            .flex_shrink_0()
                                            .text_color(theme::accent_text())
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("基准")
                                            .into_any_element()
                                    } else {
                                        div().into_any_element()
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_right()
                                            .text_color(cell_fg)
                                            .truncate()
                                            .child(format!(
                                                "{currency_symbol}{:.2}",
                                                cell.implied_share_price
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_right()
                                    .text_color(cell_fg)
                                    .truncate()
                                    .child(if cur_p > 0.0 {
                                        format!("{arrow}{margin_pct:+.1}%")
                                    } else {
                                        theme::EMPTY_VALUE.to_string()
                                    }),
                            ),
                    );
                } else {
                    row_el = row_el.child(
                        div()
                            .flex_1()
                            .min_w(px(88.0))
                            .px_1p5()
                            .py_1()
                            .text_xs()
                            .font_family(theme::mono_font())
                            .text_right()
                            .text_color(theme::text_muted())
                            .child(theme::EMPTY_VALUE),
                    );
                }
            }
            sens_track = sens_track.child(row_el);
        }

        let sens_scroll = div()
            .w_full()
            .min_w_0()
            .overflow_x_scrollbar()
            .id("dcf-sens-x-scroll")
            .child(sens_track);

        sens_card = sens_card.child(sens_scroll);
        body = body.child(sens_card);
    } else {
        let dcf_state = if is_loading_dcf {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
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
                        .child(format!("正在计算 {symbol} 两阶段 DCF 估值模型")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("正在拉取自由现金流、资产负债表净债务与股本数据..."),
                )
                .into_any_element()
        } else if let Some(err) = dcf_error {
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
                        .child(format!("{symbol} DCF 模型输入拉取失败")),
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
                        .id("btn-dcf-retry")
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
                        .child("重试拉取模型数据"),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2p5()
                .child(theme::icon_md(IconName::Calculator, theme::text_muted()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(format!("{symbol} 无法生成有效 DCF 估值")),
                )
                .child(
                    div()
                        .max_w(px(420.0))
                        .text_center()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("当前缺少基期自由现金流或 WACC 必须大于永续增长率 g。"),
                )
                .child(
                    div()
                        .id("btn-dcf-reload")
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
                        .child("重新拉取财务数据"),
                )
                .into_any_element()
        };

        body = body.child(
            div()
                .p_6()
                .rounded_lg()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_center()
                .child(dcf_state),
        );
    }

    // 5. 同业横向对比贴边网格（含加载态与空态）
    if !peers.is_empty() {
        let mut peer_card = div()
            .rounded_lg()
            .bg(theme::bg_surface())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .flex_col()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_t(px(inner_r))
                    .bg(theme::bg_elevated())
                    .border_b_1()
                    .border_color(theme::border_strong())
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_secondary())
                    .child("同业可比公司估值与盈利质量矩阵"),
            );
        let mut peer_track = div()
            .min_w(px(668.0))
            .w_full()
            .flex()
            .flex_col()
            .pb(px(theme::SCROLLBAR_GUTTER_PX));
        peer_track = peer_track.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1p5()
                .bg(theme::bg_elevated())
                .border_b_1()
                .border_color(theme::border_subtle())
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_secondary())
                .child(
                    div()
                        .w(px(84.0))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .child("代码"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(84.0))
                        .whitespace_nowrap()
                        .text_right()
                        .child("现价"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(84.0))
                        .whitespace_nowrap()
                        .text_right()
                        .child("营收同比"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(84.0))
                        .whitespace_nowrap()
                        .text_right()
                        .child("毛利率"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(84.0))
                        .whitespace_nowrap()
                        .text_right()
                        .child("营业利润率"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(84.0))
                        .whitespace_nowrap()
                        .text_right()
                        .child("市盈率 P/E"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(84.0))
                        .whitespace_nowrap()
                        .text_right()
                        .child("EV/EBITDA"),
                ),
        );
        let total_peers = peers.len();
        for (idx, r) in peers.iter().enumerate() {
            let is_last_peer = idx + 1 == total_peers;
            let row_region = MarketRegion::detect(&r.symbol, None, None);
            let row_cur = row_region.default_currency_symbol();
            let yoy_color = match r.revenue_yoy_pct {
                Some(v) if v >= 0.0 => theme::market_gain_color(row_region),
                Some(_) => theme::market_loss_color(row_region),
                None => theme::text_muted(),
            };
            let yoy_text = match r.revenue_yoy_pct {
                Some(v) if v >= 0.0 => format!("▲ {v:+.1}%"),
                Some(v) => format!("▼ {v:+.1}%"),
                None => theme::EMPTY_VALUE.into(),
            };
            peer_track = peer_track.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .bg(if idx % 2 == 0 {
                        theme::bg_surface()
                    } else {
                        theme::bg_root()
                    })
                    .when(!is_last_peer, |el| {
                        el.border_b_1().border_color(theme::border_subtle())
                    })
                    .hover(|s| s.bg(theme::bg_elevated()))
                    .text_xs()
                    .font_family(theme::mono_font())
                    .text_color(theme::text_primary())
                    .child(
                        div()
                            .w(px(84.0))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child(r.symbol.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(84.0))
                            .whitespace_nowrap()
                            .text_right()
                            .child(
                                r.price
                                    .map(|v| format!("{row_cur}{v:.2}"))
                                    .unwrap_or_else(|| theme::EMPTY_VALUE.into()),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(84.0))
                            .whitespace_nowrap()
                            .text_right()
                            .text_color(yoy_color)
                            .child(yoy_text),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(84.0))
                            .whitespace_nowrap()
                            .text_right()
                            .child(
                                r.gross_margin_pct
                                    .map(|v| format!("{v:.1}%"))
                                    .unwrap_or_else(|| theme::EMPTY_VALUE.into()),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(84.0))
                            .whitespace_nowrap()
                            .text_right()
                            .child(
                                r.operating_margin_pct
                                    .map(|v| format!("{v:.1}%"))
                                    .unwrap_or_else(|| theme::EMPTY_VALUE.into()),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(84.0))
                            .whitespace_nowrap()
                            .text_right()
                            .child(
                                r.pe_ratio
                                    .map(|v| format!("{v:.1}x"))
                                    .unwrap_or_else(|| theme::EMPTY_VALUE.into()),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(84.0))
                            .whitespace_nowrap()
                            .text_right()
                            .child(
                                r.ev_to_ebitda
                                    .map(|v| format!("{v:.1}x"))
                                    .unwrap_or_else(|| theme::EMPTY_VALUE.into()),
                            ),
                    ),
            );
        }
        peer_card = peer_card.child(
            div()
                .w_full()
                .min_w_0()
                .overflow_x_scrollbar()
                .id("valuation-peers-x-scroll")
                .child(peer_track),
        );
        body = body.child(theme::section_reveal_transition(
            gpui_kit::SharedString::from(format!("valuation-peers-card-{symbol}")),
            peer_card,
        ));
    } else {
        let cb_peers = on_run_peers;
        let peer_empty = div()
            .px_3()
            .py_2p5()
            .rounded_lg()
            .bg(theme::bg_surface())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(if is_loading_peers {
                        Spinner::new()
                            .with_size(Size::Small)
                            .color(theme::accent_text())
                            .into_any_element()
                    } else {
                        theme::icon_sm(IconName::Layers, theme::text_muted()).into_any_element()
                    })
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .child(if is_loading_peers {
                                "正在计算自选股同业财务对比矩阵..."
                            } else {
                                "同业横向估值对标尚未加载"
                            }),
                    ),
            )
            .when(!is_loading_peers, |el| {
                el.child(
                    div()
                        .id("btn-empty-run-peers")
                        .px_2p5()
                        .py_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .bg(theme::button_surface())
                        .border_1()
                        .border_color(theme::border_strong())
                        .hover(|s| s.bg(theme::button_surface_hover()))
                        .active(|s| s.bg(theme::button_surface_active()))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .on_click(move |_, _, cx| cb_peers(cx))
                        .child("对比自选股同业"),
                )
            });
        body = body.child(peer_empty);
    }

    container.child(body)
}

fn secondary_metric_row(label: &str, value: String, with_bottom_border: bool) -> impl IntoElement {
    div()
        .flex_1()
        .px_3()
        .py_2()
        .when(with_bottom_border, |el| {
            el.border_b_1().border_color(theme::border_subtle())
        })
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .whitespace_nowrap()
                .text_xs()
                .text_color(theme::text_muted())
                .child(label.to_string()),
        )
        .child(
            div()
                .whitespace_nowrap()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .font_family(theme::mono_font())
                .text_right()
                .text_color(theme::text_primary())
                .child(value),
        )
}

fn param_stepper(
    label: &str,
    value: String,
    on_dec: impl Fn(&mut App) + 'static,
    on_inc: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_1()
        .pl_2()
        .p(px(2.0))
        .rounded_md()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .text_xs()
        .child(
            div()
                .whitespace_nowrap()
                .text_color(theme::text_muted())
                .child(format!("{label}:")),
        )
        .child(
            div()
                .id(gpui_kit::SharedString::from(format!("dec-{label}")))
                .w(px(20.0))
                .h(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                .active(|s| s.bg(theme::bg_active_tab()))
                .text_color(theme::text_secondary())
                .on_click(move |_, _, cx| on_dec(cx))
                .child("−"),
        )
        .child(
            div()
                .min_w(px(40.0))
                .text_center()
                .whitespace_nowrap()
                .font_family(theme::mono_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_primary())
                .child(value),
        )
        .child(
            div()
                .id(gpui_kit::SharedString::from(format!("inc-{label}")))
                .w(px(20.0))
                .h(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                .active(|s| s.bg(theme::bg_active_tab()))
                .text_color(theme::text_secondary())
                .on_click(move |_, _, cx| on_inc(cx))
                .child("+"),
        )
}
