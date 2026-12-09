use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::{
    App, Bounds, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, ScrollEvent,
    StatefulInteractiveElement, Styled,
    assets::IconName,
    component::scroll::ScrollableElement,
    component::spinner::Spinner,
    component::tooltip::Tooltip,
    component::{Sizable as _, Size},
    div,
    prelude::FluentBuilder as _,
    px, relative,
};
use rust_decimal::prelude::ToPrimitive;

use folio_finance::{
    Candle, CompanyProfile, FinancialStatements, MarketRegion, Quote, TechnicalIndicatorsSnapshot,
    aggregate_candles_monthly, aggregate_candles_weekly, calculate_technical_indicators,
    slice_latest_trading_days,
};

use crate::charts::candlestick::{CandlestickChartProps, ChartPeriod, render_candlestick_canvas};
use crate::charts::intraday::{IntradayChartProps, compute_intraday_vwap, render_intraday_canvas};
use crate::charts::sub_chart::SubChartIndicator;
use crate::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartSideRailTab {
    Tape,
    Overview,
}

impl ChartSideRailTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Tape => "明细",
            Self::Overview => "概况",
        }
    }
}

pub struct ChartViewProps<'a> {
    pub symbol: &'a str,
    pub market_region: MarketRegion,
    pub currency_symbol: &'static str,
    pub is_mock_mode: bool,
    pub last_realtime_sync_at: Option<&'a str>,
    pub quote: Option<&'a Quote>,
    pub profile: Option<&'a CompanyProfile>,
    pub statements: Option<&'a FinancialStatements>,
    pub candles: &'a [Candle],
    pub intraday_candles: &'a [Candle],
    pub indicators: Option<&'a TechnicalIndicatorsSnapshot>,
    pub is_loading_market: bool,
    pub is_loading_intraday: bool,
    pub market_error: Option<&'a str>,
    pub intraday_notice: Option<&'a str>,
    pub chart_period: ChartPeriod,
    pub sub_indicator: SubChartIndicator,
    pub show_sma5: bool,
    pub show_sma10: bool,
    pub show_sma20: bool,
    pub show_sma50: bool,
    pub show_boll: bool,
    pub show_side_rail: bool,
    pub side_rail_tab: ChartSideRailTab,
    pub visible_bars: usize,
    pub pan_offset: usize,
    pub is_panning: bool,
    pub hover_pos: Option<Point<Pixels>>,
    pub hovered_idx: Option<usize>,
    pub plot_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
}

pub type SelectPeriodCb = Rc<dyn Fn(ChartPeriod, &mut App)>;
pub type SelectSubIndicatorCb = Rc<dyn Fn(SubChartIndicator, &mut App)>;
pub type SelectSideRailTabCb = Rc<dyn Fn(ChartSideRailTab, &mut App)>;
pub type RetryMarketCb = Rc<dyn Fn(bool, &mut App)>;
pub type AskChartAgentCb = Box<dyn Fn(String, &mut App)>;
pub type HoverChangeCb = Rc<dyn Fn(usize, Point<Pixels>, &mut App)>;
pub type ZoomChartCb = Rc<dyn Fn(f32, &mut App)>;
pub type PanStartCb = Rc<dyn Fn(f32, &mut App)>;
pub type PanMoveCb = Rc<dyn Fn(f32, f32, &mut App)>;
pub type PanEndCb = Rc<dyn Fn(&mut App)>;
pub type ResetViewportCb = Rc<dyn Fn(&mut App)>;

pub struct ChartViewActions {
    pub on_select_period: SelectPeriodCb,
    pub on_select_sub_indicator: SelectSubIndicatorCb,
    pub on_toggle_sma5: Box<dyn Fn(&mut App)>,
    pub on_toggle_sma10: Box<dyn Fn(&mut App)>,
    pub on_toggle_sma20: Box<dyn Fn(&mut App)>,
    pub on_toggle_sma50: Box<dyn Fn(&mut App)>,
    pub on_toggle_boll: Box<dyn Fn(&mut App)>,
    pub on_toggle_side_rail: Box<dyn Fn(&mut App)>,
    pub on_select_side_rail_tab: SelectSideRailTabCb,
    pub on_retry: RetryMarketCb,
    pub on_ask_agent: AskChartAgentCb,
    pub on_hover_change: HoverChangeCb,
    pub on_zoom: ZoomChartCb,
    pub on_pan_start: PanStartCb,
    pub on_pan_move: PanMoveCb,
    pub on_pan_end: PanEndCb,
    pub on_reset_viewport: ResetViewportCb,
}

fn format_market_amount(region: MarketRegion, cur_sym: &str, amount: f64) -> String {
    if !amount.is_finite() || amount <= 0.0 {
        return "--".to_string();
    }
    match region {
        MarketRegion::Cn | MarketRegion::Hk => {
            if amount >= 1e12 {
                format!("{cur_sym}{:.2}万亿", amount / 1e12)
            } else if amount >= 1e8 {
                format!("{cur_sym}{:.2}亿", amount / 1e8)
            } else if amount >= 1e4 {
                format!("{cur_sym}{:.1}万", amount / 1e4)
            } else {
                format!("{cur_sym}{amount:.0}")
            }
        }
        MarketRegion::Us => {
            if amount >= 1e12 {
                format!("{cur_sym}{:.2}T", amount / 1e12)
            } else if amount >= 1e9 {
                format!("{cur_sym}{:.2}B", amount / 1e9)
            } else if amount >= 1e6 {
                format!("{cur_sym}{:.1}M", amount / 1e6)
            } else {
                format!("{cur_sym}{amount:.0}")
            }
        }
    }
}

fn format_volume(vol: i64) -> String {
    let vf = vol.max(0) as f64;
    if vf >= 1e8 {
        format!("{:.2}亿", vf / 1e8)
    } else if vf >= 1e4 {
        format!("{:.1}万", vf / 1e4)
    } else {
        format!("{vol}")
    }
}

fn color_vs_ref(val: Option<f64>, ref_price: f64) -> Hsla {
    match val {
        Some(v) if ref_price > 0.0 && v > ref_price + 1e-6 => theme::gain_color(),
        Some(v) if ref_price > 0.0 && v < ref_price - 1e-6 => theme::loss_color(),
        _ => theme::text_primary(),
    }
}

pub fn render_chart_view(props: ChartViewProps<'_>, actions: ChartViewActions) -> impl IntoElement {
    let cur_sym = props.currency_symbol;
    let quote = props.quote;
    let region = props.market_region;

    // 1. 构造周期切片与技术指标
    let mut intraday_prev_close = 0.0_f64;
    let mut slice_offset = 0usize;
    let (sliced_candles, active_indicators, total_bars_in_period): (
        Vec<Candle>,
        Option<TechnicalIndicatorsSnapshot>,
        usize,
    ) = match props.chart_period {
        ChartPeriod::Intraday => {
            let pts = slice_latest_trading_days(props.intraday_candles, 1);
            let first_day = pts.first().and_then(|c| c.date.get(..10)).unwrap_or("");
            intraday_prev_close = quote
                .and_then(|q| q.previous_close)
                .and_then(|p| p.to_f64())
                .filter(|&v| v > 0.0)
                .or_else(|| {
                    props
                        .candles
                        .iter()
                        .rev()
                        .find(|c| c.date.get(..10).unwrap_or("") < first_day)
                        .and_then(|c| c.close.to_f64())
                        .filter(|&v| v > 0.0)
                })
                .or_else(|| {
                    pts.first()
                        .and_then(|c| c.open.to_f64().or_else(|| c.close.to_f64()))
                })
                .unwrap_or(0.0);
            let len = pts.len();
            (pts, None, len)
        }
        ChartPeriod::FiveDay => {
            let pts = slice_latest_trading_days(props.intraday_candles, 5);
            let first_day = pts.first().and_then(|c| c.date.get(..10)).unwrap_or("");
            intraday_prev_close = props
                .candles
                .iter()
                .rev()
                .find(|c| c.date.get(..10).unwrap_or("") < first_day)
                .and_then(|c| c.close.to_f64())
                .filter(|&v| v > 0.0)
                .or_else(|| {
                    pts.first()
                        .and_then(|c| c.open.to_f64().or_else(|| c.close.to_f64()))
                })
                .unwrap_or(0.0);
            let len = pts.len();
            (pts, None, len)
        }
        ChartPeriod::Daily => {
            let total = props.candles.len();
            let take_n = props.visible_bars.clamp(20, 240).min(total.max(1));
            let max_pan = total.saturating_sub(take_n);
            let pan = props.pan_offset.min(max_pan);
            let end = total.saturating_sub(pan);
            let start = end.saturating_sub(take_n);
            slice_offset = start;
            let sliced = props.candles[start..end].to_vec();
            (sliced, props.indicators.cloned(), total)
        }
        ChartPeriod::Weekly => {
            let weekly_all = aggregate_candles_weekly(props.candles);
            let ind = (!weekly_all.is_empty())
                .then(|| calculate_technical_indicators(props.symbol, &weekly_all));
            let total = weekly_all.len();
            let take_n = props.visible_bars.clamp(20, 240).min(total.max(1));
            let max_pan = total.saturating_sub(take_n);
            let pan = props.pan_offset.min(max_pan);
            let end = total.saturating_sub(pan);
            let start = end.saturating_sub(take_n);
            slice_offset = start;
            let sliced = weekly_all[start..end].to_vec();
            (sliced, ind, total)
        }
        ChartPeriod::Monthly => {
            let monthly_all = aggregate_candles_monthly(props.candles);
            let ind = (!monthly_all.is_empty())
                .then(|| calculate_technical_indicators(props.symbol, &monthly_all));
            let total = monthly_all.len();
            let take_n = props.visible_bars.clamp(20, 240).min(total.max(1));
            let max_pan = total.saturating_sub(take_n);
            let pan = props.pan_offset.min(max_pan);
            let end = total.saturating_sub(pan);
            let start = end.saturating_sub(take_n);
            slice_offset = start;
            let sliced = monthly_all[start..end].to_vec();
            (sliced, ind, total)
        }
    };

    let point_count = sliced_candles.len();
    let focus_idx = props
        .hovered_idx
        .filter(|&idx| idx < point_count)
        .or_else(|| point_count.checked_sub(1));
    let focus_candle = focus_idx.and_then(|idx| sliced_candles.get(idx));

    // 2. 顶部 3×3 专业盘口头部数据计算
    let last_daily = props.candles.last();
    let prev_daily = if props.candles.len() >= 2 {
        props.candles.get(props.candles.len() - 2)
    } else {
        None
    };

    let latest_price = quote
        .and_then(|q| q.price.to_f64())
        .or_else(|| last_daily.and_then(|c| c.close.to_f64()));
    let prev_close_val = quote
        .and_then(|q| q.previous_close.and_then(|v| v.to_f64()))
        .or_else(|| prev_daily.and_then(|c| c.close.to_f64()))
        .or_else(|| last_daily.and_then(|c| c.open.to_f64()))
        .unwrap_or(0.0);

    let price_str = latest_price
        .map(|p| format!("{cur_sym}{p:.2}"))
        .unwrap_or_else(|| "--".to_string());
    let chg_val_opt = quote
        .and_then(|q| q.change.and_then(|v| v.to_f64()))
        .or_else(|| last_daily.and_then(|c| c.change.and_then(|v| v.to_f64())));
    let chg_pct = quote
        .and_then(|q| q.change_percent)
        .or_else(|| last_daily.and_then(|c| c.change_percent))
        .unwrap_or(0.0);
    let is_up = chg_pct >= 0.0;
    let chg_prefix = if is_up { "▲" } else { "▼" };
    let chg_color = if is_up {
        theme::gain_color()
    } else {
        theme::loss_color()
    };
    let chg_amt_str = chg_val_opt
        .map(|v| format!("{v:+.2}"))
        .unwrap_or_else(|| "--".to_string());

    let high_val = quote
        .and_then(|q| q.day_high.and_then(|v| v.to_f64()))
        .or_else(|| last_daily.and_then(|c| c.high.to_f64()));
    let low_val = quote
        .and_then(|q| q.day_low.and_then(|v| v.to_f64()))
        .or_else(|| last_daily.and_then(|c| c.low.to_f64()));
    let open_val = quote
        .and_then(|q| q.open.and_then(|v| v.to_f64()))
        .or_else(|| last_daily.and_then(|c| c.open.to_f64()));

    let mcap_val = quote
        .and_then(|q| q.market_cap.and_then(|v| v.to_f64()))
        .or_else(|| {
            props
                .profile
                .and_then(|p| p.market_cap.and_then(|v| v.to_f64()))
        });
    let pe_ttm = props
        .statements
        .and_then(|s| s.key_metrics.first())
        .and_then(|m| m.pe_ratio)
        .filter(|v| v.is_finite() && *v > 0.0);

    let vol_val = quote
        .and_then(|q| q.volume)
        .or_else(|| last_daily.map(|c| c.volume));
    let avg_vol = quote.and_then(|q| q.avg_volume).filter(|&v| v > 0);
    let vol_ratio = match (vol_val, avg_vol) {
        (Some(v), Some(avg)) if avg > 0 => Some(v as f64 / avg as f64),
        _ => None,
    };
    let amplitude_pct = match (high_val, low_val) {
        (Some(h), Some(l)) if prev_close_val > 0.0 => Some((h - l) / prev_close_val * 100.0),
        _ => None,
    };
    let turnover_val = match (vol_val, latest_price) {
        (Some(v), Some(p)) if v > 0 && p > 0.0 => Some(v as f64 * p),
        _ => None,
    };

    let quote_cell = |lbl: &'static str, val: String, val_color: Hsla| {
        div()
            .flex()
            .items_baseline()
            .justify_between()
            .gap_2()
            .child(div().text_xs().text_color(theme::text_muted()).child(lbl))
            .child(
                div()
                    .text_xs()
                    .font_family(theme::mono_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(val_color)
                    .whitespace_nowrap()
                    .child(val),
            )
    };

    let fmt_opt_price = |v: Option<f64>| -> String {
        v.map(|p| format!("{p:.2}"))
            .unwrap_or_else(|| "--".to_string())
    };

    let header = div()
        .px_3()
        .py_2()
        .bg(theme::bg_sidebar())
        .border_b_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_4()
        .child(
            div().flex().items_center().gap_3().child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .font_family(theme::mono_font())
                            .text_color(chg_color)
                            .child(price_str),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .font_family(theme::mono_font())
                                    .bg(if is_up {
                                        theme::gain_bg()
                                    } else {
                                        theme::loss_bg()
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(chg_color)
                                    .child(format!("{chg_prefix} {chg_amt_str} ({chg_pct:+.2}%)")),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .bg(theme::bg_elevated())
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child(region.label_zh()),
                            ),
                    ),
            ),
        )
        .child(
            // 3 列 × 3 行紧凑盘口矩阵（高/低/开相对昨收独立着色）
            div()
                .flex()
                .items_center()
                .gap_5()
                .flex_wrap()
                .child(
                    div()
                        .w(px(98.0))
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(quote_cell(
                            "高",
                            fmt_opt_price(high_val),
                            color_vs_ref(high_val, prev_close_val),
                        ))
                        .child(quote_cell(
                            "低",
                            fmt_opt_price(low_val),
                            color_vs_ref(low_val, prev_close_val),
                        ))
                        .child(quote_cell(
                            "开",
                            fmt_opt_price(open_val),
                            color_vs_ref(open_val, prev_close_val),
                        )),
                )
                .child(
                    div()
                        .w(px(126.0))
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(quote_cell(
                            "昨收",
                            if prev_close_val > 0.0 {
                                format!("{prev_close_val:.2}")
                            } else {
                                "--".to_string()
                            },
                            theme::text_secondary(),
                        ))
                        .child(quote_cell(
                            "市值",
                            mcap_val
                                .map(|m| format_market_amount(region, cur_sym, m))
                                .unwrap_or_else(|| "--".to_string()),
                            theme::text_primary(),
                        ))
                        .child(quote_cell(
                            "市盈TTM",
                            pe_ttm
                                .map(|pe| format!("{pe:.2}"))
                                .unwrap_or_else(|| "--".to_string()),
                            theme::text_primary(),
                        )),
                )
                .child(
                    div()
                        .w(px(126.0))
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(quote_cell(
                            "量比",
                            vol_ratio
                                .map(|r| format!("{r:.2}"))
                                .unwrap_or_else(|| "--".to_string()),
                            match vol_ratio {
                                Some(r) if r >= 1.0 => theme::gain_color(),
                                Some(_) => theme::loss_color(),
                                None => theme::text_muted(),
                            },
                        ))
                        .child(quote_cell(
                            "振幅",
                            amplitude_pct
                                .map(|a| format!("{a:.2}%"))
                                .unwrap_or_else(|| "--".to_string()),
                            theme::text_primary(),
                        ))
                        .child(quote_cell(
                            "额",
                            turnover_val
                                .map(|a| format_market_amount(region, cur_sym, a))
                                .unwrap_or_else(|| "--".to_string()),
                            theme::text_primary(),
                        )),
                ),
        );

    // 3. 周期与均线/操作控制栏
    let mut period_nav = div()
        .h(px(34.0))
        .px_3()
        .bg(theme::bg_sidebar())
        .border_b_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .gap_2();

    let mut left_controls = div().flex().items_center().gap_1();
    for (idx, p) in ChartPeriod::ALL.into_iter().enumerate() {
        let active = props.chart_period == p;
        let cb = Rc::clone(&actions.on_select_period);
        left_controls = left_controls.child(
            div()
                .id(("period-btn", idx))
                .px_2p5()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .whitespace_nowrap()
                .text_xs()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .bg(if active {
                    theme::accent_bg()
                } else {
                    theme::bg_sidebar()
                })
                .border_b_2()
                .border_color(if active {
                    theme::accent_primary()
                } else {
                    theme::bg_sidebar()
                })
                .hover(|s| s.bg(theme::bg_hover()))
                .active(|s| s.bg(theme::bg_active_tab()))
                .text_color(if active {
                    theme::accent_text()
                } else {
                    theme::text_secondary()
                })
                .on_click(move |_, _, cx| cb(p, cx))
                .child(p.label()),
        );
    }

    left_controls = left_controls.child(
        div()
            .mx_1p5()
            .w(px(1.0))
            .h(px(14.0))
            .bg(theme::border_subtle()),
    );

    if props.chart_period.is_intraday() {
        left_controls = left_controls
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .px_1p5()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .child(div().w(px(10.0)).h(px(2.0)).bg(theme::text_primary()))
                    .child("分时线"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .px_1p5()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .child(div().w(px(10.0)).h(px(2.0)).bg(theme::ma_sma5()))
                    .child("均价线"),
            );
    } else {
        let overlay_items = [
            (
                "MA5",
                props.show_sma5,
                theme::ma_sma5(),
                actions.on_toggle_sma5,
            ),
            (
                "MA10",
                props.show_sma10,
                theme::ma_sma10(),
                actions.on_toggle_sma10,
            ),
            (
                "MA20",
                props.show_sma20,
                theme::ma_sma20(),
                actions.on_toggle_sma20,
            ),
            (
                "MA50",
                props.show_sma50,
                theme::ma_sma50(),
                actions.on_toggle_sma50,
            ),
            (
                "BOLL",
                props.show_boll,
                theme::ma_sma20(),
                actions.on_toggle_boll,
            ),
        ];
        for (idx, (label, active, color, toggle_cb)) in overlay_items.into_iter().enumerate() {
            left_controls = left_controls.child(
                div()
                    .id(("ma-toggle", idx))
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_xs()
                    .font_family(theme::mono_font())
                    .bg(if active {
                        theme::bg_active_tab()
                    } else {
                        theme::bg_sidebar()
                    })
                    .hover(|s| s.bg(theme::bg_hover()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_color(if active {
                        theme::text_primary()
                    } else {
                        theme::text_muted()
                    })
                    .on_click(move |_, _, cx| toggle_cb(cx))
                    .child(div().w(px(8.0)).h(px(2.0)).rounded_sm().bg(if active {
                        color
                    } else {
                        theme::border_strong()
                    }))
                    .child(label),
            );
        }
    }

    let viewport_modified =
        !props.chart_period.is_intraday() && (props.pan_offset > 0 || props.visible_bars != 90);
    let sym_tech = props.symbol.to_string();
    let period_lbl = props.chart_period.label();
    let on_ask_agent = actions.on_ask_agent;
    let on_toggle_side_rail = actions.on_toggle_side_rail;
    let reset_vp = Rc::clone(&actions.on_reset_viewport);

    let mut right_controls = div().flex().items_center().gap_1p5();
    if viewport_modified {
        right_controls = right_controls.child(
            div()
                .id("btn-chart-reset-vp")
                .px_2()
                .py(px(3.0))
                .rounded_sm()
                .cursor_pointer()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .hover(|s| s.bg(theme::bg_hover()))
                .active(|s| s.bg(theme::bg_active_tab()))
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(theme::text_secondary())
                .tooltip(|window, cx| Tooltip::new("恢复默认 K 线视野与最新时间").build(window, cx))
                .on_click(move |_, _, cx| reset_vp(cx))
                .child(theme::icon_xs(IconName::RotateCcw, theme::text_secondary()))
                .child("重置视野"),
        );
    }
    if !props.is_mock_mode
        && let Some(ts) = props.last_realtime_sync_at
    {
        right_controls = right_controls.child(
            div()
                .whitespace_nowrap()
                .text_xs()
                .font_family(theme::mono_font())
                .text_color(theme::text_muted())
                .child(format!("增量 {ts}")),
        );
    }
    right_controls = right_controls
        .child(
            div()
                .id("btn-chart-side-rail")
                .whitespace_nowrap()
                .px_2()
                .py(px(3.0))
                .rounded_sm()
                .cursor_pointer()
                .bg(if props.show_side_rail {
                    theme::bg_active_tab()
                } else {
                    theme::bg_surface()
                })
                .border_1()
                .border_color(if props.show_side_rail {
                    theme::border_focus()
                } else {
                    theme::border_subtle()
                })
                .hover(|s| s.bg(theme::bg_hover()))
                .active(|s| s.bg(theme::bg_active_tab()))
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(if props.show_side_rail {
                    theme::text_primary()
                } else {
                    theme::text_secondary()
                })
                .tooltip(|window, cx| Tooltip::new("展开或收起右侧盘口明细与概况栏").build(window, cx))
                .on_click(move |_, _, cx| on_toggle_side_rail(cx))
                .child(theme::icon_xs(
                    IconName::PanelRight,
                    if props.show_side_rail {
                        theme::accent_text()
                    } else {
                        theme::text_secondary()
                    },
                ))
                .child("盘口"),
        )
        .child(
            div()
                .id("btn-chart-ask-agent")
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
                    on_ask_agent(
                        format!(
                            "请结合 {sym_tech} 当前「{period_lbl}」走势、均线与量价结构给出技术形态诊断与关键支撑阻力位。"
                        ),
                        cx,
                    );
                })
                .child(theme::icon_xs(IconName::Activity, theme::accent_on_fill()))
                .child("解读量价形态"),
        );
    period_nav = period_nav.child(left_controls).child(right_controls);

    // 4. 彩色内联 OHLCV / 均线读数条
    let vwap_series = if props.chart_period.is_intraday() {
        compute_intraday_vwap(&sliced_candles)
    } else {
        Vec::new()
    };

    let readout_bar = if props.chart_period.is_intraday() {
        let mut bar = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap_3()
            .text_xs()
            .font_family(theme::mono_font());
        if let Some(c) = focus_candle {
            let idx = focus_idx.unwrap_or(0);
            let vw = vwap_series
                .get(idx)
                .copied()
                .unwrap_or_else(|| c.close.to_f64().unwrap_or(0.0));
            let p = c.close.to_f64().unwrap_or(0.0);
            let ref_p = if intraday_prev_close > 0.0 {
                intraday_prev_close
            } else {
                p
            };
            let diff = p - ref_p;
            let diff_pct = if ref_p > 0.0 {
                diff / ref_p * 100.0
            } else {
                0.0
            };
            let p_color = if diff >= 0.0 {
                theme::gain_color()
            } else {
                theme::loss_color()
            };
            let time_disp = if c.date.len() >= 16 {
                &c.date[5..16]
            } else {
                c.date.as_str()
            };
            bar = bar
                .child(div().text_color(theme::text_muted()).child(format!(
                    "[{}] {}",
                    props.chart_period.label(),
                    time_disp
                )))
                .child(
                    div()
                        .text_color(theme::ma_sma5())
                        .child(format!("均价:{cur_sym}{vw:.2}")),
                )
                .child(
                    div()
                        .text_color(theme::text_primary())
                        .child(format!("最新:{cur_sym}{p:.2}")),
                )
                .child(
                    div()
                        .text_color(p_color)
                        .child(format!("{diff:+.2} ({diff_pct:+.2}%)")),
                )
                .child(
                    div()
                        .text_color(theme::text_secondary())
                        .child(format!("量:{}", format_volume(c.volume))),
                );
        } else {
            let msg = if props.is_loading_intraday || props.is_loading_market {
                format!(
                    "正在加载 {} {}数据...",
                    props.symbol,
                    props.chart_period.label()
                )
            } else {
                format!("暂无 {} 数据", props.chart_period.label())
            };
            bar = bar.child(div().text_color(theme::text_muted()).child(msg));
        }
        bar
    } else {
        let mut bar = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap_3()
            .text_xs()
            .font_family(theme::mono_font());
        if let Some(c) = focus_candle {
            let idx = focus_idx.unwrap_or(0);
            let src_idx = slice_offset + idx;
            let prefix = if props.hovered_idx.is_some() {
                "光标"
            } else {
                props.chart_period.label()
            };
            let date_disp = if matches!(props.chart_period, ChartPeriod::Monthly) {
                c.date.get(..7).unwrap_or(c.date.as_str())
            } else {
                c.date.get(..10).unwrap_or(c.date.as_str())
            };
            let c_up = c.close >= c.open;
            let c_color = if c_up {
                theme::gain_color()
            } else {
                theme::loss_color()
            };
            let pct_part = c
                .change_percent
                .map(|p| format!("({p:+.2}%)"))
                .unwrap_or_default();

            bar = bar
                .child(
                    div()
                        .text_color(theme::text_muted())
                        .child(format!("[{prefix}] {date_disp}")),
                )
                .child(
                    div()
                        .text_color(theme::text_secondary())
                        .child(format!("开:{cur_sym}{}", c.open)),
                )
                .child(
                    div()
                        .text_color(theme::gain_color())
                        .child(format!("高:{cur_sym}{}", c.high)),
                )
                .child(
                    div()
                        .text_color(theme::loss_color())
                        .child(format!("低:{cur_sym}{}", c.low)),
                )
                .child(
                    div()
                        .text_color(c_color)
                        .child(format!("收:{cur_sym}{} {pct_part}", c.close)),
                );

            if let Some(ind) = active_indicators.as_ref() {
                let fmt_ma = |s: &[Option<f64>]| -> String {
                    s.get(src_idx)
                        .copied()
                        .flatten()
                        .map(|v| format!("{v:.2}"))
                        .unwrap_or_else(|| "--".to_string())
                };
                if props.show_sma5 {
                    bar = bar.child(
                        div()
                            .text_color(theme::ma_sma5())
                            .child(format!("MA5:{}", fmt_ma(&ind.sma_5))),
                    );
                }
                if props.show_sma10 {
                    bar = bar.child(
                        div()
                            .text_color(theme::ma_sma10())
                            .child(format!("MA10:{}", fmt_ma(&ind.sma_10))),
                    );
                }
                if props.show_sma20 {
                    bar = bar.child(
                        div()
                            .text_color(theme::ma_sma20())
                            .child(format!("MA20:{}", fmt_ma(&ind.sma_20))),
                    );
                }
                if props.show_sma50 {
                    bar = bar.child(
                        div()
                            .text_color(theme::ma_sma50())
                            .child(format!("MA50:{}", fmt_ma(&ind.sma_50))),
                    );
                }
            }
        } else {
            let msg = if props.is_loading_market {
                format!(
                    "正在加载 {} {}行情与技术指标...",
                    props.symbol,
                    props.chart_period.label()
                )
            } else if props.market_error.is_some() {
                "K 线数据获取异常".to_string()
            } else {
                "暂无历史 K 线序列".to_string()
            };
            bar = bar.child(div().text_color(theme::text_muted()).child(msg));
        }
        bar
    };

    let right_hint_line = if props.chart_period.is_intraday() {
        props.intraday_notice.unwrap_or("").to_string()
    } else if total_bars_in_period > point_count {
        format!("显示 {point_count}/{total_bars_in_period} 根 · 滚轮缩放 · 拖拽平移")
    } else {
        "滚轮缩放 · 拖拽平移 · 双击重置".to_string()
    };

    // 5. 主画布区（含缩放、平移、十字光标联动）
    let is_intraday_mode = props.chart_period.is_intraday();
    let chart_body = if sliced_candles.is_empty() {
        let is_loading_now = if is_intraday_mode {
            props.is_loading_intraday || props.is_loading_market
        } else {
            props.is_loading_market
        };
        let state_box = if is_loading_now {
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
                        .child(format!(
                            "正在加载 {} {}行情数据",
                            props.symbol,
                            props.chart_period.label()
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("正在拉取并聚合价格序列与均线指标..."),
                )
                .into_any_element()
        } else if let Some(err) = props.market_error {
            let on_retry = Rc::clone(&actions.on_retry);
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
                        .child(format!("{} 行情加载失败", props.symbol)),
                )
                .child(
                    div()
                        .max_w(px(420.0))
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child(err.to_string()),
                )
                .child(
                    div()
                        .id("btn-chart-retry")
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
                        .on_click(move |_, _, cx| on_retry(is_intraday_mode, cx))
                        .child("重新加载行情"),
                )
                .into_any_element()
        } else {
            let on_retry = Rc::clone(&actions.on_retry);
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2p5()
                .child(theme::icon_md(
                    IconName::ChartCandlestick,
                    theme::text_muted(),
                ))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(format!(
                            "{} 暂无可用{}数据",
                            props.symbol,
                            props.chart_period.label()
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("请确认代码是否有效，或点击下方按钮重新拉取历史序列。"),
                )
                .child(
                    div()
                        .id("btn-chart-reload-empty")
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
                        .on_click(move |_, _, cx| on_retry(is_intraday_mode, cx))
                        .child("重新拉取行情"),
                )
                .into_any_element()
        };

        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(theme::bg_root())
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .child(state_box)
            .into_any_element()
    } else {
        let bounds_move = Arc::clone(&props.plot_bounds);
        let bounds_pan = Arc::clone(&props.plot_bounds);
        let on_hover_change = Rc::clone(&actions.on_hover_change);
        let on_zoom = Rc::clone(&actions.on_zoom);
        let on_pan_start = Rc::clone(&actions.on_pan_start);
        let on_pan_move = Rc::clone(&actions.on_pan_move);
        let on_pan_end_up = Rc::clone(&actions.on_pan_end);
        let on_pan_end_move = Rc::clone(&actions.on_pan_end);
        let on_reset_vp = Rc::clone(&actions.on_reset_viewport);
        let is_panning = props.is_panning;

        let canvas_el = if is_intraday_mode {
            render_intraday_canvas(IntradayChartProps {
                currency_symbol: cur_sym,
                points: sliced_candles.clone(),
                prev_close: intraday_prev_close,
                is_five_day: matches!(props.chart_period, ChartPeriod::FiveDay),
                hover_pos: props.hover_pos,
                hovered_idx: props.hovered_idx,
                plot_bounds_out: Arc::clone(&props.plot_bounds),
                sub_indicator: props.sub_indicator,
                on_select_sub_indicator: Rc::clone(&actions.on_select_sub_indicator),
            })
            .into_any_element()
        } else {
            render_candlestick_canvas(CandlestickChartProps {
                currency_symbol: cur_sym,
                is_monthly: matches!(props.chart_period, ChartPeriod::Monthly),
                candles: sliced_candles.clone(),
                indicators: active_indicators.clone(),
                slice_offset,
                show_sma5: props.show_sma5,
                show_sma10: props.show_sma10,
                show_sma20: props.show_sma20,
                show_sma50: props.show_sma50,
                show_boll: props.show_boll,
                hover_pos: props.hover_pos,
                hovered_idx: props.hovered_idx,
                plot_bounds_out: Arc::clone(&props.plot_bounds),
                sub_indicator: props.sub_indicator,
                on_select_sub_indicator: Rc::clone(&actions.on_select_sub_indicator),
            })
            .into_any_element()
        };

        div()
            .id("chart-plot-hover-area")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(!is_intraday_mode, |el| {
                el.on_scroll(move |ev: &ScrollEvent, window, cx| {
                    let dy = f32::from(ev.delta.pixel_delta(window.line_height()).y);
                    if dy.abs() > 0.1 {
                        on_zoom(dy, cx);
                    }
                })
                .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                    if ev.click_count >= 2 {
                        on_reset_vp(cx);
                    } else {
                        on_pan_start(f32::from(ev.position.x), cx);
                    }
                })
                .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                    on_pan_end_up(cx);
                })
            })
            .on_mouse_move(move |ev: &MouseMoveEvent, _, cx| {
                if !is_intraday_mode && is_panning {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        let plot_w = bounds_pan
                            .lock()
                            .ok()
                            .and_then(|g| *g)
                            .map(|b| f32::from(b.size.width))
                            .unwrap_or(600.0);
                        on_pan_move(f32::from(ev.position.x), plot_w, cx);
                        return;
                    } else {
                        on_pan_end_move(cx);
                    }
                }
                if point_count == 0 {
                    return;
                }
                let maybe_bounds = bounds_move.lock().ok().and_then(|g| *g);
                if let Some(b) = maybe_bounds
                    && b.size.width > px(10.0)
                    && ev.position.x >= b.origin.x
                    && ev.position.x <= b.origin.x + b.size.width
                {
                    let rel_x = ((ev.position.x - b.origin.x) / b.size.width).clamp(0.0, 0.9999);
                    let idx = ((rel_x * point_count as f32).floor() as usize)
                        .min(point_count.saturating_sub(1));
                    on_hover_change(idx, ev.position, cx);
                }
            })
            .child(canvas_el)
            .into_any_element()
    };

    // 6. 右侧专业盘口「明细 / 概况」侧栏
    let side_rail = if props.show_side_rail {
        let on_tab = Rc::clone(&actions.on_select_side_rail_tab);
        let tab_bar = div()
            .p_1()
            .bg(theme::bg_root())
            .border_b_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .gap_1()
            .children(
                [ChartSideRailTab::Tape, ChartSideRailTab::Overview]
                    .into_iter()
                    .map(|tab| {
                        let active = props.side_rail_tab == tab;
                        let cb = Rc::clone(&on_tab);
                        div()
                            .id(("side-rail-tab", tab as usize))
                            .flex_1()
                            .py_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .text_center()
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .bg(if active {
                                theme::bg_active_tab()
                            } else {
                                theme::bg_root()
                            })
                            .border_b_2()
                            .border_color(if active {
                                theme::accent_primary()
                            } else {
                                theme::bg_root()
                            })
                            .hover(|s| s.bg(theme::bg_hover()))
                            .text_color(if active {
                                theme::text_primary()
                            } else {
                                theme::text_muted()
                            })
                            .on_click(move |_, _, cx| cb(tab, cx))
                            .child(tab.label())
                    }),
            );

        let rail_body = match props.side_rail_tab {
            ChartSideRailTab::Tape => render_side_rail_tape(
                cur_sym,
                is_intraday_mode,
                prev_close_val,
                latest_price,
                quote,
                &sliced_candles,
            )
            .into_any_element(),
            ChartSideRailTab::Overview => render_side_rail_overview(
                cur_sym,
                latest_price,
                props.profile,
                props.statements,
                active_indicators.as_ref(),
            )
            .into_any_element(),
        };

        Some(
            div()
                .w(px(232.0))
                .flex_shrink_0()
                .h_full()
                .bg(theme::bg_sidebar())
                .border_l_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .child(tab_bar)
                .child(div().flex_1().min_h_0().overflow_hidden().child(rail_body)),
        )
    } else {
        None
    };

    div()
        .size_full()
        .bg(theme::bg_root())
        .flex()
        .flex_col()
        .child(header)
        .child(period_nav)
        .child(
            div()
                .px_3()
                .py_1()
                .bg(theme::bg_root())
                .border_b_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(readout_bar)
                .when(!right_hint_line.is_empty(), |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_family(theme::mono_font())
                            .text_color(theme::text_muted())
                            .child(right_hint_line),
                    )
                }),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .child(chart_body)
                .when_some(side_rail, |row, rail| row.child(rail)),
        )
}

fn render_range_bar(
    title: &'static str,
    cur_sym: &str,
    low: Option<f64>,
    high: Option<f64>,
    current: Option<f64>,
) -> impl IntoElement {
    let pct = match (low, high, current) {
        (Some(l), Some(h), Some(c)) if h > l => ((c - l) / (h - l)).clamp(0.0, 1.0) as f32,
        _ => 0.5,
    };
    let fmt = |v: Option<f64>| {
        v.map(|p| format!("{cur_sym}{p:.2}"))
            .unwrap_or_else(|| "--".to_string())
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .child(div().text_color(theme::text_muted()).child(title))
                .child(
                    div()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_secondary())
                        .child(format!("{} ~ {}", fmt(low), fmt(high))),
                ),
        )
        .child(
            div()
                .relative()
                .h(px(6.0))
                .w_full()
                .rounded_sm()
                .bg(theme::bg_elevated())
                .child(
                    div()
                        .h_full()
                        .w(relative(pct))
                        .rounded_sm()
                        .bg(theme::accent_primary()),
                ),
        )
}

fn render_side_rail_tape(
    cur_sym: &str,
    is_intraday: bool,
    prev_close: f64,
    latest_price: Option<f64>,
    quote: Option<&Quote>,
    candles: &[Candle],
) -> impl IntoElement {
    let day_low = quote
        .and_then(|q| q.day_low.and_then(|v| v.to_f64()))
        .or_else(|| candles.last().and_then(|c| c.low.to_f64()));
    let day_high = quote
        .and_then(|q| q.day_high.and_then(|v| v.to_f64()))
        .or_else(|| candles.last().and_then(|c| c.high.to_f64()));
    let yr_low = quote.and_then(|q| q.year_low.and_then(|v| v.to_f64()));
    let yr_high = quote.and_then(|q| q.year_high.and_then(|v| v.to_f64()));

    // 真实可见周期涨跌量能分布
    let mut up_vol: f64 = 0.0;
    let mut down_vol: f64 = 0.0;
    let mut prev_p = prev_close;
    for c in candles {
        let close_v = c.close.to_f64().unwrap_or(prev_p);
        let open_v = c.open.to_f64().unwrap_or(prev_p);
        let is_up = if is_intraday {
            close_v >= prev_p
        } else {
            close_v >= open_v
        };
        prev_p = close_v;
        let v = c.volume.max(0) as f64;
        if is_up {
            up_vol += v;
        } else {
            down_vol += v;
        }
    }
    let total_v = (up_vol + down_vol).max(1.0);
    let up_pct = (up_vol / total_v * 100.0).clamp(0.0, 100.0);
    let down_pct = (100.0 - up_pct).clamp(0.0, 100.0);

    let recent_slice_start = candles.len().saturating_sub(36);
    let recent_bars = &candles[recent_slice_start..];
    let max_row_vol = recent_bars
        .iter()
        .map(|c| c.volume.max(0) as f64)
        .fold(1.0_f64, f64::max);

    let mut list = div()
        .id("side-rail-tape-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .flex()
        .flex_col();

    for (idx, c) in recent_bars.iter().enumerate().rev() {
        let p = c.close.to_f64().unwrap_or(0.0);
        let is_up = if prev_close > 0.0 && is_intraday {
            p >= prev_close
        } else {
            c.close >= c.open
        };
        let p_color = if is_up {
            theme::gain_color()
        } else {
            theme::loss_color()
        };
        let time_txt = if is_intraday {
            if c.date.len() >= 16 {
                c.date[11..16].to_string()
            } else {
                c.date.clone()
            }
        } else if c.date.len() >= 10 {
            c.date[5..10].to_string()
        } else {
            c.date.clone()
        };
        let vol_ratio = ((c.volume.max(0) as f64) / max_row_vol).clamp(0.04, 1.0) as f32;
        let bar_bg = if is_up {
            theme::gain_bg()
        } else {
            theme::loss_bg()
        };

        list = list.child(
            div()
                .id(("tape-row", idx))
                .relative()
                .px_2p5()
                .py_1()
                .border_b_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .font_family(theme::mono_font())
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(relative(vol_ratio * 0.45))
                        .bg(bar_bg),
                )
                .child(
                    div()
                        .w(px(48.0))
                        .text_color(theme::text_muted())
                        .child(time_txt),
                )
                .child(
                    div()
                        .flex_1()
                        .text_right()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p_color)
                        .child(format!("{cur_sym}{p:.2}")),
                )
                .child(
                    div()
                        .w(px(66.0))
                        .text_right()
                        .text_color(theme::text_primary())
                        .child(format_volume(c.volume)),
                ),
        );
    }

    div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .p_2p5()
                .border_b_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap_2()
                .child(render_range_bar(
                    "今日区间",
                    cur_sym,
                    day_low,
                    day_high,
                    latest_price,
                ))
                .child(render_range_bar(
                    "52周区间",
                    cur_sym,
                    yr_low,
                    yr_high,
                    latest_price,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_xs()
                                .child(
                                    div()
                                        .font_family(theme::mono_font())
                                        .text_color(theme::gain_color())
                                        .child(format!("买量 {up_pct:.0}%")),
                                )
                                .child(div().text_color(theme::text_muted()).child("周期量能"))
                                .child(
                                    div()
                                        .font_family(theme::mono_font())
                                        .text_color(theme::loss_color())
                                        .child(format!("卖量 {down_pct:.0}%")),
                                ),
                        )
                        .child(
                            div()
                                .h(px(6.0))
                                .w_full()
                                .rounded_sm()
                                .overflow_hidden()
                                .flex()
                                .flex_row()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative((up_pct / 100.0) as f32))
                                        .bg(theme::gain_fill()),
                                )
                                .child(div().flex_1().h_full().bg(theme::loss_fill())),
                        ),
                ),
        )
        .child(
            div()
                .px_2p5()
                .py_1()
                .bg(theme::bg_root())
                .border_b_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .text_color(theme::text_muted())
                .child(if is_intraday { "时间" } else { "日期" })
                .child("成交价")
                .child("成交量"),
        )
        .child(list)
}

fn render_side_rail_overview(
    cur_sym: &str,
    latest_price: Option<f64>,
    profile: Option<&CompanyProfile>,
    statements: Option<&FinancialStatements>,
    indicators: Option<&TechnicalIndicatorsSnapshot>,
) -> impl IntoElement {
    let km = statements.and_then(|s| s.key_metrics.first());
    let ratios = statements.and_then(|s| s.ratios.first());

    let fmt_x = |v: Option<f64>| {
        v.filter(|x| x.is_finite())
            .map(|x| format!("{x:.2}x"))
            .unwrap_or_else(|| "--".to_string())
    };
    let fmt_pct = |v: Option<f64>| {
        v.filter(|x| x.is_finite())
            .map(|x| format!("{:.2}%", x * 100.0))
            .unwrap_or_else(|| "--".to_string())
    };

    let kv_row = |k: &'static str, v: String, c: Hsla| {
        div()
            .py_1()
            .border_b_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .justify_between()
            .text_xs()
            .child(div().text_color(theme::text_muted()).child(k))
            .child(div().font_family(theme::mono_font()).text_color(c).child(v))
    };

    // 技术信号诊断
    let sum = indicators.map(|i| &i.latest_summary);
    let ma_signal = match (
        sum.and_then(|s| s.sma_5),
        sum.and_then(|s| s.sma_20),
        sum.and_then(|s| s.sma_50),
    ) {
        (Some(m5), Some(m20), Some(m50)) if m5 > m20 && m20 > m50 => {
            ("多头排列", theme::gain_color())
        }
        (Some(m5), Some(m20), Some(m50)) if m5 < m20 && m20 < m50 => {
            ("空头排列", theme::loss_color())
        }
        (Some(_), Some(_), _) => ("均线交织", theme::text_secondary()),
        _ => ("数据不足", theme::text_muted()),
    };

    let rsi_signal = match sum.and_then(|s| s.rsi_14) {
        Some(r) if r >= 70.0 => (format!("{r:.1} 超买"), theme::gain_color()),
        Some(r) if r <= 30.0 => (format!("{r:.1} 超卖"), theme::loss_color()),
        Some(r) => (format!("{r:.1} 中性"), theme::text_primary()),
        None => ("--".to_string(), theme::text_muted()),
    };

    let macd_signal = match sum.and_then(|s| s.macd_histogram) {
        Some(h) if h > 0.0 => (format!("+{h:.3} 红柱"), theme::gain_color()),
        Some(h) if h < 0.0 => (format!("{h:.3} 绿柱"), theme::loss_color()),
        Some(h) => (format!("{h:.3} 平轴"), theme::text_secondary()),
        None => ("--".to_string(), theme::text_muted()),
    };

    let kdj_signal = match (sum.and_then(|s| s.kdj_k), sum.and_then(|s| s.kdj_d)) {
        (Some(k), Some(d)) if k > d => (format!("金叉 {k:.0}/{d:.0}"), theme::gain_color()),
        (Some(k), Some(d)) => (format!("死叉 {k:.0}/{d:.0}"), theme::loss_color()),
        _ => ("--".to_string(), theme::text_muted()),
    };

    let boll_signal = match (
        latest_price,
        sum.and_then(|s| s.bollinger_upper),
        sum.and_then(|s| s.bollinger_lower),
    ) {
        (Some(p), Some(u), Some(_)) if p >= u => ("触及上轨".to_string(), theme::gain_color()),
        (Some(p), Some(_), Some(l)) if p <= l => ("触及下轨".to_string(), theme::loss_color()),
        (Some(_), Some(u), Some(l)) => (format!("{cur_sym}{l:.1}~{u:.1}"), theme::text_secondary()),
        _ => ("--".to_string(), theme::text_muted()),
    };

    div()
        .id("side-rail-overview-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .p_2p5()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .pb_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child("估值与财务快照"),
                )
                .child(kv_row(
                    "市盈率 PE",
                    fmt_x(km.and_then(|m| m.pe_ratio)),
                    theme::text_primary(),
                ))
                .child(kv_row(
                    "市净率 PB",
                    fmt_x(km.and_then(|m| m.pb_ratio)),
                    theme::text_primary(),
                ))
                .child(kv_row(
                    "市销率 PS",
                    fmt_x(km.and_then(|m| m.price_to_sales_ratio)),
                    theme::text_primary(),
                ))
                .child(kv_row(
                    "EV/EBITDA",
                    fmt_x(km.and_then(|m| m.ev_to_ebitda)),
                    theme::text_primary(),
                ))
                .child(kv_row(
                    "净资产收益 ROE",
                    fmt_pct(km.and_then(|m| m.roe)),
                    theme::text_primary(),
                ))
                .child(kv_row(
                    "毛利率",
                    fmt_pct(ratios.and_then(|r| r.gross_profit_margin)),
                    theme::text_primary(),
                ))
                .child(kv_row(
                    "净利率",
                    fmt_pct(ratios.and_then(|r| r.net_profit_margin)),
                    theme::text_primary(),
                ))
                .child(kv_row(
                    "Beta 系数",
                    profile
                        .and_then(|p| p.beta)
                        .map(|b| format!("{b:.2}"))
                        .unwrap_or_else(|| "--".to_string()),
                    theme::text_secondary(),
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .pb_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child("技术信号诊断"),
                )
                .child(kv_row("均线趋势", ma_signal.0.to_string(), ma_signal.1))
                .child(kv_row("RSI(14)", rsi_signal.0, rsi_signal.1))
                .child(kv_row("MACD 动量", macd_signal.0, macd_signal.1))
                .child(kv_row("KDJ(9,3,3)", kdj_signal.0, kdj_signal.1))
                .child(kv_row("BOLL 通道", boll_signal.0, boll_signal.1)),
        )
}
