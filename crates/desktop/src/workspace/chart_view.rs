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
    localized_display_name,
};

use crate::charts::candlestick::{CandlestickChartProps, ChartPeriod, render_candlestick_canvas};
use crate::charts::intraday::{IntradayChartProps, render_intraday_canvas};
use crate::charts::scale::{
    CandleF64, CandleStyle, MAX_VISIBLE_BARS, MIN_VISIBLE_BARS, PriceScaleMode, RangePreset,
    TimeScale, compute_right_offset,
};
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
    pub all_bars: Arc<Vec<Candle>>,
    pub bars_f64: Arc<Vec<CandleF64>>,
    pub indicators: Option<Arc<TechnicalIndicatorsSnapshot>>,
    pub intraday_vwap: Arc<Vec<f64>>,
    pub is_loading_market: bool,
    pub is_loading_intraday: bool,
    pub market_error: Option<&'a str>,
    pub intraday_notice: Option<&'a str>,
    pub chart_period: ChartPeriod,
    pub candle_style: CandleStyle,
    pub price_scale_mode: PriceScaleMode,
    pub sub_indicator: SubChartIndicator,
    pub show_sma5: bool,
    pub show_sma10: bool,
    pub show_sma20: bool,
    pub show_sma50: bool,
    pub show_boll: bool,
    pub show_extended_hours: bool,
    pub show_side_rail: bool,
    pub side_rail_tab: ChartSideRailTab,
    pub visible_bars: usize,
    pub pan_offset: usize,
    pub is_panning: bool,
    pub is_zooming: bool,
    pub hover_pos: Option<Point<Pixels>>,
    pub hovered_idx: Option<usize>,
    pub plot_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
}

pub type SelectPeriodCb = Rc<dyn Fn(ChartPeriod, &mut App)>;
pub type SelectCandleStyleCb = Rc<dyn Fn(CandleStyle, &mut App)>;
pub type SelectPriceScaleModeCb = Rc<dyn Fn(PriceScaleMode, &mut App)>;
pub type ApplyRangePresetCb = Rc<dyn Fn(RangePreset, &mut App)>;
pub type SelectSubIndicatorCb = Rc<dyn Fn(SubChartIndicator, &mut App)>;
pub type SelectSideRailTabCb = Rc<dyn Fn(ChartSideRailTab, &mut App)>;
pub type RetryMarketCb = Rc<dyn Fn(bool, &mut App)>;
pub type AskChartAgentCb = Box<dyn Fn(String, &mut App)>;
pub type HoverChangeCb = Rc<dyn Fn(usize, Point<Pixels>, &mut App)>;
pub type HoverLeaveCb = Rc<dyn Fn(&mut App)>;
pub type ZoomChartCb = Rc<dyn Fn(f32, f32, &mut App)>;
pub type StepZoomCb = Rc<dyn Fn(bool, &mut App)>;
pub type PanStartCb = Rc<dyn Fn(f32, &mut App)>;
pub type PanMoveCb = Rc<dyn Fn(f32, f32, &mut App)>;
pub type PanEndCb = Rc<dyn Fn(&mut App)>;
pub type ResetViewportCb = Rc<dyn Fn(&mut App)>;

pub struct ChartViewActions {
    pub on_select_period: SelectPeriodCb,
    pub on_select_candle_style: SelectCandleStyleCb,
    pub on_select_price_scale_mode: SelectPriceScaleModeCb,
    pub on_apply_range_preset: ApplyRangePresetCb,
    pub on_select_sub_indicator: SelectSubIndicatorCb,
    pub on_toggle_sma5: Box<dyn Fn(&mut App)>,
    pub on_toggle_sma10: Box<dyn Fn(&mut App)>,
    pub on_toggle_sma20: Box<dyn Fn(&mut App)>,
    pub on_toggle_sma50: Box<dyn Fn(&mut App)>,
    pub on_toggle_boll: Box<dyn Fn(&mut App)>,
    pub on_toggle_extended_hours: Box<dyn Fn(&mut App)>,
    pub on_toggle_side_rail: Box<dyn Fn(&mut App)>,
    pub on_select_side_rail_tab: SelectSideRailTabCb,
    pub on_retry: RetryMarketCb,
    pub on_ask_agent: AskChartAgentCb,
    pub on_hover_change: HoverChangeCb,
    pub on_hover_leave: HoverLeaveCb,
    pub on_zoom: ZoomChartCb,
    pub on_step_zoom: StepZoomCb,
    pub on_pan_start: PanStartCb,
    pub on_pan_move: PanMoveCb,
    pub on_pan_end: PanEndCb,
    pub on_reset_viewport: ResetViewportCb,
}

fn format_market_amount(region: MarketRegion, cur_sym: &str, amount: f64) -> String {
    if !amount.is_finite() || amount <= 0.0 {
        return theme::EMPTY_VALUE.to_string();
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
    let is_intraday_mode = props.chart_period.is_intraday();

    // 1. 零克隆切片计算（周期聚合与指标已在 ChartSeriesCache 中按 market_rev 预计算）
    let total_bars_in_period = props.all_bars.len();
    let slice_range = if is_intraday_mode {
        0..total_bars_in_period
    } else {
        let take_n = props
            .visible_bars
            .clamp(MIN_VISIBLE_BARS, MAX_VISIBLE_BARS)
            .min(total_bars_in_period.max(1));
        let max_pan = total_bars_in_period.saturating_sub(take_n);
        let pan = props.pan_offset.min(max_pan);
        let end = total_bars_in_period.saturating_sub(pan);
        let start = end.saturating_sub(take_n);
        start..end
    };
    let sliced_candles: &[Candle] = &props.all_bars[slice_range.clone()];
    let intraday_prev_close = if is_intraday_mode {
        let first_day = sliced_candles
            .first()
            .and_then(|c| c.date.get(..10))
            .unwrap_or("");
        let quote_prev = if matches!(props.chart_period, ChartPeriod::Intraday) {
            quote
                .and_then(|q| q.previous_close)
                .and_then(|p| p.to_f64())
                .filter(|&v| v > 0.0)
        } else {
            None
        };
        quote_prev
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
                props
                    .bars_f64
                    .first()
                    .map(|c| if c.open > 0.0 { c.open } else { c.close })
            })
            .unwrap_or(0.0)
    } else {
        0.0
    };

    let point_count = sliced_candles.len();
    let right_offset_bars = compute_right_offset(props.pan_offset, is_intraday_mode, point_count);

    // 2. 第 1 层：紧凑盘口标题条（Quote Bar）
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
        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string());
    let chg_val_opt = quote
        .and_then(|q| q.change.and_then(|v| v.to_f64()))
        .or_else(|| last_daily.and_then(|c| c.change.and_then(|v| v.to_f64())));
    let chg_pct_opt = quote
        .and_then(|q| q.change_percent)
        .or_else(|| last_daily.and_then(|c| c.change_percent));
    let has_change_data = chg_val_opt.is_some() || chg_pct_opt.is_some();
    let chg_pct = chg_pct_opt.unwrap_or(0.0);
    let (chg_prefix, chg_color, chg_badge_bg) = if !has_change_data {
        ("", theme::text_muted(), theme::bg_elevated())
    } else if chg_pct > 1e-6 {
        ("▲", theme::gain_color(), theme::gain_bg())
    } else if chg_pct < -1e-6 {
        ("▼", theme::loss_color(), theme::loss_bg())
    } else {
        ("", theme::text_secondary(), theme::bg_elevated())
    };
    let price_color = if latest_price.is_none() {
        theme::text_muted()
    } else if !has_change_data || chg_pct.abs() <= 1e-6 {
        theme::text_primary()
    } else {
        chg_color
    };
    let chg_amt_str = chg_val_opt
        .map(|v| format!("{v:+.2}"))
        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string());
    let chg_badge_text = if !has_change_data {
        theme::EMPTY_VALUE.to_string()
    } else if chg_prefix.is_empty() {
        format!("{chg_amt_str} ({chg_pct:+.2}%)")
    } else {
        format!("{chg_prefix} {chg_amt_str} ({chg_pct:+.2}%)")
    };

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
    let vol_val = quote
        .and_then(|q| q.volume)
        .or_else(|| last_daily.map(|c| c.volume));
    let amplitude_pct = match (high_val, low_val) {
        (Some(h), Some(l)) if prev_close_val > 0.0 => Some((h - l) / prev_close_val * 100.0),
        _ => None,
    };
    let turnover_val = match (vol_val, latest_price) {
        (Some(v), Some(p)) if v > 0 && p > 0.0 => Some(v as f64 * p),
        _ => None,
    };

    let market_tag = MarketRegion::short_tag(
        props.symbol,
        quote.and_then(|q| q.exchange.as_deref()),
        props.profile.map(|p| p.currency.as_str()),
    );
    let company_name = localized_display_name(props.symbol)
        .map(str::to_string)
        .or_else(|| quote.and_then(|q| q.name.clone()))
        .or_else(|| props.profile.map(|p| p.company_name.clone()))
        .unwrap_or_default();

    let quote_chip = |lbl: &'static str, val: String, val_color: Hsla| {
        div()
            .flex()
            .items_baseline()
            .gap_1()
            .whitespace_nowrap()
            .child(div().text_xs().text_color(theme::text_muted()).child(lbl))
            .child(
                div()
                    .text_xs()
                    .font_family(theme::mono_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_right()
                    .text_color(val_color)
                    .child(val),
            )
    };
    let fmt_opt_price = |v: Option<f64>| -> String {
        v.map(|p| format!("{p:.2}"))
            .unwrap_or_else(|| theme::EMPTY_VALUE.to_string())
    };

    let header = div()
        .px_3()
        .py_1p5()
        .bg(theme::bg_sidebar())
        .border_b_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .px_1p5()
                        .py(px(1.0))
                        .rounded_sm()
                        .bg(theme::accent_bg())
                        .border_1()
                        .border_color(theme::border_focus())
                        .text_xs()
                        .font_family(theme::mono_font())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::accent_text())
                        .child(market_tag),
                )
                .child(
                    div()
                        .text_sm()
                        .font_family(theme::mono_font())
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_primary())
                        .child(props.symbol.to_string()),
                )
                .when(!company_name.is_empty(), |row| {
                    row.child(
                        div()
                            .max_w(px(160.0))
                            .truncate()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(company_name),
                    )
                })
                .child(
                    div()
                        .ml_1()
                        .text_xl()
                        .font_weight(FontWeight::BOLD)
                        .font_family(theme::mono_font())
                        .text_color(price_color)
                        .child(price_str),
                )
                .child(
                    div()
                        .px_1p5()
                        .py(px(1.0))
                        .rounded_sm()
                        .font_family(theme::mono_font())
                        .bg(chg_badge_bg)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(chg_color)
                        .whitespace_nowrap()
                        .child(chg_badge_text),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .flex_wrap()
                .child(quote_chip(
                    "高",
                    fmt_opt_price(high_val),
                    color_vs_ref(high_val, prev_close_val),
                ))
                .child(quote_chip(
                    "低",
                    fmt_opt_price(low_val),
                    color_vs_ref(low_val, prev_close_val),
                ))
                .child(quote_chip(
                    "开",
                    fmt_opt_price(open_val),
                    color_vs_ref(open_val, prev_close_val),
                ))
                .child(quote_chip(
                    "昨收",
                    if prev_close_val > 0.0 {
                        format!("{prev_close_val:.2}")
                    } else {
                        theme::EMPTY_VALUE.to_string()
                    },
                    theme::text_secondary(),
                ))
                .child(quote_chip(
                    "量",
                    vol_val
                        .map(format_volume)
                        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string()),
                    theme::text_primary(),
                ))
                .child(quote_chip(
                    "额",
                    turnover_val
                        .map(|a| format_market_amount(region, cur_sym, a))
                        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string()),
                    theme::text_primary(),
                ))
                .child(quote_chip(
                    "市值",
                    mcap_val
                        .map(|m| format_market_amount(region, cur_sym, m))
                        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string()),
                    theme::text_primary(),
                ))
                .child(quote_chip(
                    "振幅",
                    amplitude_pct
                        .map(|a| format!("{a:.2}%"))
                        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string()),
                    theme::text_primary(),
                )),
        );

    // 3. 第 2 层：专业图表工具栏（Chart Toolbar，统一同心圆角与等宽无位移分段胶囊样式）
    let mut left_controls = div().flex_1().min_w_0().flex().items_center().gap_2().flex_wrap();
    let mut period_group = div()
        .p(px(2.0))
        .rounded_md()
        .bg(theme::bg_root())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .gap(px(2.0));
    for (idx, p) in ChartPeriod::ALL.into_iter().enumerate() {
        let active = props.chart_period == p;
        let cb = Rc::clone(&actions.on_select_period);
        period_group = period_group.child(
            div()
                .id(("period-btn", idx))
                .px_2()
                .py(px(2.0))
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
                    gpui_kit::transparent_black()
                })
                .border_1()
                .border_color(if active {
                    theme::border_focus()
                } else {
                    gpui_kit::transparent_black()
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
    left_controls = left_controls.child(period_group);

    if is_intraday_mode {
        let ext_label = match region {
            MarketRegion::Cn => "集合竞价",
            MarketRegion::Hk => "竞价时段",
            MarketRegion::Us => "盘前盘后",
        };
        let on_toggle_ext = actions.on_toggle_extended_hours;
        let ext_active = props.show_extended_hours;
        left_controls = left_controls
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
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
                    .gap_1()
                    .px_1p5()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .child(div().w(px(10.0)).h(px(2.0)).bg(theme::ma_sma5()))
                    .child("VWAP 均价"),
            )
            .child(
                div()
                    .id("btn-toggle-extended-hours")
                    .px_2()
                    .py(px(2.0))
                    .rounded_sm()
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .text_xs()
                    .bg(if ext_active {
                        theme::bg_active_tab()
                    } else {
                        theme::bg_root()
                    })
                    .border_1()
                    .border_color(if ext_active {
                        theme::border_strong()
                    } else {
                        theme::border_subtle()
                    })
                    .hover(|s| s.bg(theme::bg_hover()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_color(if ext_active {
                        theme::text_primary()
                    } else {
                        theme::text_muted()
                    })
                    .tooltip(|window, cx| {
                        Tooltip::new("显示或隐藏开盘前/收盘后的集合竞价或盘前盘后时段")
                            .build(window, cx)
                    })
                    .on_click(move |_, _, cx| on_toggle_ext(cx))
                    .child(div().w(px(8.0)).h(px(2.0)).rounded_sm().bg(if ext_active {
                        theme::chart_extended_line()
                    } else {
                        theme::border_strong()
                    }))
                    .child(ext_label),
            );
    } else {
        // K 线样式切换（分段胶囊容器，外 6px / 内 4px 同心圆角）
        let mut style_group = div()
            .p(px(2.0))
            .rounded_md()
            .bg(theme::bg_root())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .gap(px(2.0));
        for (idx, st) in CandleStyle::ALL.into_iter().enumerate() {
            let active = props.candle_style == st;
            let cb = Rc::clone(&actions.on_select_candle_style);
            style_group = style_group.child(
                div()
                    .id(("candle-style-btn", idx))
                    .px_1p5()
                    .py(px(2.0))
                    .rounded_sm()
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .text_xs()
                    .bg(if active {
                        theme::bg_active_tab()
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .border_1()
                    .border_color(if active {
                        theme::border_focus()
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| s.bg(theme::bg_hover()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .text_color(if active {
                        theme::text_primary()
                    } else {
                        theme::text_muted()
                    })
                    .on_click(move |_, _, cx| cb(st, cx))
                    .child(st.label()),
            );
        }
        left_controls = left_controls.child(style_group);

        // 坐标模式切换（分段胶囊容器，外 6px / 内 4px 同心圆角）
        let mut scale_group = div()
            .p(px(2.0))
            .rounded_md()
            .bg(theme::bg_root())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .gap(px(2.0));
        for (idx, mode) in PriceScaleMode::ALL.into_iter().enumerate() {
            let active = props.price_scale_mode == mode;
            let cb = Rc::clone(&actions.on_select_price_scale_mode);
            scale_group = scale_group.child(
                div()
                    .id(("scale-mode-btn", idx))
                    .px_1p5()
                    .py(px(2.0))
                    .rounded_sm()
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .text_xs()
                    .font_family(theme::mono_font())
                    .bg(if active {
                        theme::bg_active_tab()
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .border_1()
                    .border_color(if active {
                        theme::border_focus()
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| s.bg(theme::bg_hover()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .text_color(if active {
                        theme::text_primary()
                    } else {
                        theme::text_muted()
                    })
                    .on_click(move |_, _, cx| cb(mode, cx))
                    .child(mode.label()),
            );
        }
        left_controls = left_controls.child(scale_group);

        // 均线与布林带叠加开关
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
                    .px_1p5()
                    .py(px(2.0))
                    .rounded_sm()
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .text_xs()
                    .font_family(theme::mono_font())
                    .bg(if active {
                        theme::bg_active_tab()
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .border_1()
                    .border_color(if active {
                        theme::border_strong()
                    } else {
                        gpui_kit::transparent_black()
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
                    .child(div().w(px(7.0)).h(px(2.0)).rounded_sm().bg(if active {
                        color
                    } else {
                        theme::border_strong()
                    }))
                    .child(label),
            );
        }
    }

    let viewport_modified = !is_intraday_mode && (props.pan_offset > 0 || props.visible_bars != 90);
    let sym_tech = props.symbol.to_string();
    let period_lbl = props.chart_period.label();
    let on_ask_agent = actions.on_ask_agent;
    let on_toggle_side_rail = actions.on_toggle_side_rail;
    let reset_vp = Rc::clone(&actions.on_reset_viewport);
    let step_zoom_out = Rc::clone(&actions.on_step_zoom);
    let step_zoom_in = Rc::clone(&actions.on_step_zoom);

    let mut right_controls = div().flex().items_center().gap_1p5().flex_shrink_0();
    if !is_intraday_mode {
        right_controls = right_controls.child(
            div()
                .flex()
                .items_center()
                .rounded_md()
                .border_1()
                .border_color(theme::border_subtle())
                .bg(theme::bg_surface())
                .child(
                    div()
                        .id("btn-chart-zoom-out")
                        .px_1p5()
                        .py(px(2.0))
                        .rounded_l(px(5.0))
                        .cursor_pointer()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_secondary())
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .tooltip(|window, cx| {
                            Tooltip::new("缩小 K 线视野（显示更多周期）").build(window, cx)
                        })
                        .on_click(move |_, _, cx| step_zoom_out(false, cx))
                        .child("-"),
                )
                .child(div().w(px(1.0)).h(px(12.0)).bg(theme::border_subtle()))
                .child(
                    div()
                        .id("btn-chart-zoom-in")
                        .px_1p5()
                        .py(px(2.0))
                        .rounded_r(px(5.0))
                        .cursor_pointer()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_secondary())
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .tooltip(|window, cx| {
                            Tooltip::new("放大 K 线细节（减少可见根数）").build(window, cx)
                        })
                        .on_click(move |_, _, cx| step_zoom_in(true, cx))
                        .child("+"),
                ),
        );
    }
    if viewport_modified {
        right_controls = right_controls.child(
            div()
                .id("btn-chart-reset-vp")
                .whitespace_nowrap()
                .px_2()
                .py(px(2.5))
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
                .child("重置"),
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
                .child(format!("同步 {ts}")),
        );
    }
    right_controls = right_controls
        .child(
            div()
                .id("btn-chart-side-rail")
                .whitespace_nowrap()
                .px_2()
                .py(px(2.5))
                .rounded_sm()
                .cursor_pointer()
                .bg(if props.show_side_rail {
                    theme::accent_bg()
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
                .child(theme::panel_right_icon(
                    props.show_side_rail,
                    12.0,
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
                .py(px(3.0))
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
                .child("解读量价"),
        );

    let toolbar = div()
        .min_h(px(32.0))
        .px_3()
        .py_1()
        .bg(theme::bg_sidebar())
        .border_b_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(left_controls)
        .child(right_controls);

    // 4. 主画布区（读数图例已内嵌画布左上角，释放垂直空间）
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
                        .text_center()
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
                        .max_w(px(420.0))
                        .text_center()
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
        let bounds_zoom = Arc::clone(&props.plot_bounds);
        let on_hover_change = Rc::clone(&actions.on_hover_change);
        let on_hover_leave = Rc::clone(&actions.on_hover_leave);
        let on_zoom = Rc::clone(&actions.on_zoom);
        let on_pan_start = Rc::clone(&actions.on_pan_start);
        let on_pan_move = Rc::clone(&actions.on_pan_move);
        let on_pan_end_up = Rc::clone(&actions.on_pan_end);
        let on_pan_end_move = Rc::clone(&actions.on_pan_end);
        let on_reset_vp = Rc::clone(&actions.on_reset_viewport);
        let is_panning = props.is_panning;
        let ts_hover = TimeScale {
            count: point_count,
            right_offset: right_offset_bars,
        };

        let canvas_el = if is_intraday_mode {
            render_intraday_canvas(IntradayChartProps {
                symbol: props.symbol.to_string(),
                market_region: region,
                period_label: props.chart_period.label(),
                currency_symbol: cur_sym,
                show_vwap: true,
                points: Arc::clone(&props.all_bars),
                points_f64: Arc::clone(&props.bars_f64),
                vwap: Arc::clone(&props.intraday_vwap),
                indicators: props.indicators.clone(),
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
                symbol: props.symbol.to_string(),
                period_label: props.chart_period.label(),
                currency_symbol: cur_sym,
                is_monthly: matches!(props.chart_period, ChartPeriod::Monthly),
                candle_style: props.candle_style,
                price_scale_mode: props.price_scale_mode,
                right_offset_bars,
                is_panning,
                is_zooming: props.is_zooming,
                all_bars: Arc::clone(&props.all_bars),
                bars_f64: Arc::clone(&props.bars_f64),
                slice_range: slice_range.clone(),
                indicators: props.indicators.clone(),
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
            .on_hover(move |hovered, _, cx| {
                if !*hovered {
                    on_hover_leave(cx);
                }
            })
            .when(!is_intraday_mode, |el| {
                el.on_scroll(move |ev: &ScrollEvent, window, cx| {
                    let dy = f32::from(ev.delta.pixel_delta(window.line_height()).y);
                    if dy.abs() > 0.1 {
                        let cursor_frac_x = bounds_zoom
                            .lock()
                            .ok()
                            .and_then(|g| *g)
                            .filter(|b| b.size.width > px(10.0))
                            .map(|b| {
                                ((ev.position.x - b.origin.x) / b.size.width).clamp(0.05, 0.95)
                            })
                            .unwrap_or(0.5);
                        on_zoom(dy, cursor_frac_x, cx);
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
                    && let Some(idx) =
                        ts_hover.x_to_bar_index(ev.position.x, b.origin.x, b.size.width)
                {
                    on_hover_change(idx, ev.position, cx);
                }
            })
            .child(canvas_el)
            .into_any_element()
    };

    // 5. 底部快捷范围与状态脚条（仅 K 线周期显示）
    let footer_bar = if !is_intraday_mode && !sliced_candles.is_empty() {
        let mut preset_btns = div().flex().items_center().gap_1();
        for (idx, preset) in RangePreset::ALL.into_iter().enumerate() {
            let target_bars = preset.bars().min(total_bars_in_period.max(1));
            let active = props.pan_offset == 0
                && (point_count == target_bars
                    || (preset == RangePreset::All && point_count == total_bars_in_period));
            let cb = Rc::clone(&actions.on_apply_range_preset);
            preset_btns = preset_btns.child(
                div()
                    .id(("range-preset-btn", idx))
                    .px_1p5()
                    .py(px(1.5))
                    .rounded_sm()
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .bg(if active {
                        theme::accent_bg()
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .border_1()
                    .border_color(if active {
                        theme::border_focus()
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .whitespace_nowrap()
                    .hover(|s| s.bg(theme::bg_hover()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .text_color(if active {
                        theme::accent_text()
                    } else {
                        theme::text_secondary()
                    })
                    .on_click(move |_, _, cx| cb(preset, cx))
                    .child(preset.label()),
            );
        }

        let start_d = sliced_candles
            .first()
            .and_then(|c| c.date.get(..10))
            .unwrap_or("");
        let end_d = sliced_candles
            .last()
            .and_then(|c| c.date.get(..10))
            .unwrap_or("");
        let range_summary = if !start_d.is_empty() && !end_d.is_empty() {
            format!("{start_d} ~ {end_d} · {point_count}/{total_bars_in_period} 根")
        } else {
            format!("{point_count}/{total_bars_in_period} 根")
        };

        Some(
            div()
                .h(px(26.0))
                .px_3()
                .bg(theme::bg_sidebar())
                .border_t_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(preset_btns)
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(
                            div()
                                .whitespace_nowrap()
                                .font_family(theme::mono_font())
                                .child(range_summary),
                        )
                        .child(div().truncate().child("滚轮缩放 · 拖拽平移 · 双击重置")),
                ),
        )
    } else if is_intraday_mode && props.intraday_notice.is_some_and(|s| !s.is_empty()) {
        Some(
            div()
                .h(px(24.0))
                .px_3()
                .bg(theme::bg_sidebar())
                .border_t_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_end()
                .text_xs()
                .font_family(theme::mono_font())
                .text_color(theme::text_muted())
                .child(props.intraday_notice.unwrap_or("").to_string()),
        )
    } else {
        None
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
                                theme::accent_bg()
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .border_1()
                            .border_color(if active {
                                theme::border_focus()
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .hover(|s| s.bg(theme::bg_hover()))
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .text_color(if active {
                                theme::accent_text()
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
                sliced_candles,
            )
            .into_any_element(),
            ChartSideRailTab::Overview => render_side_rail_overview(
                cur_sym,
                latest_price,
                quote,
                props.profile,
                props.statements,
                props.indicators.as_deref(),
                sliced_candles,
            )
            .into_any_element(),
        };

        let rail_body = theme::tab_switch_transition(
            ("chart-side-rail-body", props.side_rail_tab as usize),
            rail_body,
        );

        Some(
            div()
                .w(px(212.0))
                .flex_shrink_0()
                .h_full()
                .child(theme::side_drawer_transition(
                    "chart-side-rail-drawer",
                    16.0,
                    div()
                        .w(px(212.0))
                        .h_full()
                        .bg(theme::bg_sidebar())
                        .border_l_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .child(tab_bar)
                        .child(div().flex_1().min_h_0().overflow_hidden().child(rail_body)),
                )),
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
        .child(toolbar)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(chart_body)
                        .when_some(footer_bar, |col, bar| col.child(bar)),
                )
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
    let pct_opt = match (low, high, current) {
        (Some(l), Some(h), Some(c)) if h > l => Some(((c - l) / (h - l)).clamp(0.0, 1.0)),
        _ => None,
    };
    let pct_label = pct_opt
        .map(|v| format!("分位 {:.0}%", v * 100.0))
        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string());
    let fmt = |v: Option<f64>| {
        v.map(|p| format!("{cur_sym}{p:.2}"))
            .unwrap_or_else(|| theme::EMPTY_VALUE.to_string())
    };
    let track = div()
        .relative()
        .h(px(6.0))
        .w_full()
        .rounded_sm()
        .bg(theme::bg_elevated())
        .when_some(pct_opt, |el, raw_pct| {
            let pct = raw_pct as f32;
            let marker_left = pct.clamp(0.02, 0.96);
            el.child(
                div()
                    .h_full()
                    .w(relative(pct))
                    .rounded_sm()
                    .bg(theme::accent_bg()),
            )
            .child(
                div()
                    .absolute()
                    .top(px(-2.0))
                    .left(relative(marker_left))
                    .w(px(3.0))
                    .h(px(10.0))
                    .rounded_sm()
                    .bg(theme::accent_primary()),
            )
        });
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
                        .text_color(if pct_opt.is_some() {
                            theme::accent_text()
                        } else {
                            theme::text_muted()
                        })
                        .child(pct_label),
                ),
        )
        .child(track)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .font_family(theme::mono_font())
                .text_color(theme::text_secondary())
                .child(fmt(low))
                .child(fmt(high)),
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

    if recent_bars.is_empty() {
        list = list.child(
            div()
                .p_4()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(theme::text_muted())
                .child("暂无成交明细"),
        );
    }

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
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(theme::text_muted())
                        .child(time_txt),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .text_right()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p_color)
                        .child(format!("{cur_sym}{p:.2}")),
                )
                .child(
                    div()
                        .w(px(66.0))
                        .flex_shrink_0()
                        .whitespace_nowrap()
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
                .gap_2p5()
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
                                        .child(format!("▲ {up_pct:.0}%")),
                                )
                                .child(div().text_color(theme::text_muted()).child("周期量能"))
                                .child(
                                    div()
                                        .font_family(theme::mono_font())
                                        .text_color(theme::loss_color())
                                        .child(format!("▼ {down_pct:.0}%")),
                                ),
                        )
                        .child(
                            div()
                                .h(px(6.0))
                                .w_full()
                                .rounded_sm()
                                .bg(theme::bg_elevated())
                                .flex()
                                .flex_row()
                                .when(up_vol > 0.0, |row| {
                                    row.child(
                                        div()
                                            .h_full()
                                            .rounded_l_sm()
                                            .when(down_vol <= 0.0, |d| d.rounded_r_sm())
                                            .w(relative((up_pct / 100.0) as f32))
                                            .bg(theme::gain_fill()),
                                    )
                                })
                                .when(down_vol > 0.0, |row| {
                                    row.child(
                                        div()
                                            .flex_1()
                                            .h_full()
                                            .rounded_r_sm()
                                            .when(up_vol <= 0.0, |d| d.rounded_l_sm())
                                            .bg(theme::loss_fill()),
                                    )
                                }),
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
    quote: Option<&Quote>,
    profile: Option<&CompanyProfile>,
    statements: Option<&FinancialStatements>,
    indicators: Option<&TechnicalIndicatorsSnapshot>,
    candles: &[Candle],
) -> impl IntoElement {
    let km = statements.and_then(|s| s.key_metrics.first());
    let ratios = statements.and_then(|s| s.ratios.first());

    let fmt_x = |v: Option<f64>| {
        v.filter(|x| x.is_finite())
            .map(|x| format!("{x:.2}x"))
            .unwrap_or_else(|| theme::EMPTY_VALUE.to_string())
    };
    let fmt_pct = |v: Option<f64>| {
        v.filter(|x| x.is_finite())
            .map(|x| format!("{:.2}%", x * 100.0))
            .unwrap_or_else(|| theme::EMPTY_VALUE.to_string())
    };

    let kv_row = |k: &'static str, v: String, c: Hsla| {
        div()
            .py_1()
            .border_b_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .text_xs()
            .child(div().whitespace_nowrap().text_color(theme::text_muted()).child(k))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_right()
                    .font_family(theme::mono_font())
                    .text_color(c)
                    .child(v),
            )
    };

    // 52周回撤
    let yr_high = quote.and_then(|q| q.year_high.and_then(|v| v.to_f64()));
    let drawdown_52w = match (latest_price, yr_high) {
        (Some(p), Some(h)) if h > 0.0 => {
            let dd = (p - h) / h * 100.0;
            let c = if dd >= -5.0 {
                theme::gain_color()
            } else if dd <= -20.0 {
                theme::loss_color()
            } else {
                theme::text_primary()
            };
            (format!("{dd:+.2}%"), c)
        }
        _ => (theme::EMPTY_VALUE.to_string(), theme::text_muted()),
    };

    // 近期 20 根支撑/阻力区间
    let recent_20 = &candles[candles.len().saturating_sub(20)..];
    let support_20 = recent_20
        .iter()
        .filter_map(|c| c.low.to_f64())
        .reduce(f64::min);
    let resist_20 = recent_20
        .iter()
        .filter_map(|c| c.high.to_f64())
        .reduce(f64::max);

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
        None => (theme::EMPTY_VALUE.to_string(), theme::text_muted()),
    };

    let macd_signal = match sum.and_then(|s| s.macd_histogram) {
        Some(h) if h > 0.0 => (format!("▲ +{h:.3} 多头"), theme::gain_color()),
        Some(h) if h < 0.0 => (format!("▼ {h:.3} 空头"), theme::loss_color()),
        Some(h) => (format!("{h:.3} 平轴"), theme::text_secondary()),
        None => (theme::EMPTY_VALUE.to_string(), theme::text_muted()),
    };

    let kdj_signal = match (sum.and_then(|s| s.kdj_k), sum.and_then(|s| s.kdj_d)) {
        (Some(k), Some(d)) if k > d => (format!("▲ 金叉 {k:.0}/{d:.0}"), theme::gain_color()),
        (Some(k), Some(d)) => (format!("▼ 死叉 {k:.0}/{d:.0}"), theme::loss_color()),
        _ => (theme::EMPTY_VALUE.to_string(), theme::text_muted()),
    };

    let boll_signal = match (
        latest_price,
        sum.and_then(|s| s.bollinger_upper),
        sum.and_then(|s| s.bollinger_lower),
    ) {
        (Some(p), Some(u), Some(_)) if p >= u => ("触及上轨".to_string(), theme::gain_color()),
        (Some(p), Some(_), Some(l)) if p <= l => ("触及下轨".to_string(), theme::loss_color()),
        (Some(_), Some(u), Some(l)) => (format!("{cur_sym}{l:.1}~{u:.1}"), theme::text_secondary()),
        _ => (theme::EMPTY_VALUE.to_string(), theme::text_muted()),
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
                        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string()),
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
                        .child("技术信号与关键位"),
                )
                .child(kv_row("均线趋势", ma_signal.0.to_string(), ma_signal.1))
                .child(kv_row("RSI(14)", rsi_signal.0, rsi_signal.1))
                .child(kv_row("MACD 动量", macd_signal.0, macd_signal.1))
                .child(kv_row("KDJ(9,3,3)", kdj_signal.0, kdj_signal.1))
                .child(kv_row("BOLL 通道", boll_signal.0, boll_signal.1))
                .child(kv_row("52周回撤", drawdown_52w.0, drawdown_52w.1))
                .child(kv_row(
                    "近20支撑",
                    support_20
                        .map(|v| format!("{cur_sym}{v:.2}"))
                        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string()),
                    theme::loss_color(),
                ))
                .child(kv_row(
                    "近20阻力",
                    resist_20
                        .map(|v| format!("{cur_sym}{v:.2}"))
                        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string()),
                    theme::gain_color(),
                )),
        )
}
