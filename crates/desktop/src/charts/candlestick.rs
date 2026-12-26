use std::ops::Range;
use std::sync::{Arc, Mutex};

use gpui_kit::{
    BorderStyle, Bounds, Corners, Edges, FontWeight, Hsla, IntoElement, ParentElement, PathBuilder,
    Pixels, Point, Size, Styled, canvas, div, fill, linear_color_stop, linear_gradient,
    prelude::FluentBuilder as _, px, quad,
};

use folio_finance::{Candle, TechnicalIndicatorsSnapshot};

use crate::charts::scale::{
    CandleF64, CandleStyle, PriceScale, PriceScaleMode, TimeScale, compute_time_ticks,
    measure_canvas_text, paint_axis_pill, paint_circle_dot, paint_dashed_h_line,
    paint_dashed_v_line, paint_shaped_line, paint_watermark,
};
use crate::charts::sub_chart::{
    SubChartIndicator, SubChartProps, SubIndicatorSelectCallback, render_sub_chart_section,
};
use crate::theme;

const KLINE_RIGHT_AXIS_W: f32 = 78.0;
const PRICE_MARGIN_TOP: f64 = 0.14;
const PRICE_MARGIN_BOTTOM: f64 = 0.10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartPeriod {
    Intraday,
    FiveDay,
    Daily,
    Weekly,
    Monthly,
}

impl ChartPeriod {
    pub const ALL: [Self; 5] = [
        Self::Intraday,
        Self::FiveDay,
        Self::Daily,
        Self::Weekly,
        Self::Monthly,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Intraday => "分时",
            Self::FiveDay => "五日",
            Self::Daily => "日K",
            Self::Weekly => "周K",
            Self::Monthly => "月K",
        }
    }

    pub fn is_intraday(self) -> bool {
        matches!(self, Self::Intraday | Self::FiveDay)
    }
}

pub struct CandlestickChartProps {
    pub symbol: String,
    pub period_label: &'static str,
    pub currency_symbol: &'static str,
    pub is_monthly: bool,
    pub candle_style: CandleStyle,
    pub price_scale_mode: PriceScaleMode,
    pub right_offset_bars: f32,
    pub is_panning: bool,
    pub is_zooming: bool,
    pub all_bars: Arc<Vec<Candle>>,
    pub bars_f64: Arc<Vec<CandleF64>>,
    pub slice_range: Range<usize>,
    pub indicators: Option<Arc<TechnicalIndicatorsSnapshot>>,
    pub show_sma5: bool,
    pub show_sma10: bool,
    pub show_sma20: bool,
    pub show_sma50: bool,
    pub show_boll: bool,
    pub hover_pos: Option<Point<Pixels>>,
    pub hovered_idx: Option<usize>,
    pub plot_bounds_out: Arc<Mutex<Option<Bounds<Pixels>>>>,
    pub sub_indicator: SubChartIndicator,
    pub on_select_sub_indicator: SubIndicatorSelectCallback,
}

fn format_compact_vol_local(vol: i64) -> String {
    let vf = vol.max(0) as f64;
    if vf >= 1e8 {
        format!("{:.2}亿", vf / 1e8)
    } else if vf >= 1e4 {
        format!("{:.1}万", vf / 1e4)
    } else {
        format!("{vol}")
    }
}

fn format_compact_amt_local(cur_sym: &str, amt: f64) -> String {
    if !amt.is_finite() || amt <= 0.0 {
        return theme::EMPTY_VALUE.to_string();
    }
    if cur_sym == "$" {
        if amt >= 1e12 {
            format!("{cur_sym}{:.2}T", amt / 1e12)
        } else if amt >= 1e9 {
            format!("{cur_sym}{:.2}B", amt / 1e9)
        } else if amt >= 1e6 {
            format!("{cur_sym}{:.1}M", amt / 1e6)
        } else {
            format!("{cur_sym}{amt:.0}")
        }
    } else if amt >= 1e12 {
        format!("{cur_sym}{:.2}万亿", amt / 1e12)
    } else if amt >= 1e8 {
        format!("{cur_sym}{:.2}亿", amt / 1e8)
    } else if amt >= 1e4 {
        format!("{cur_sym}{:.1}万", amt / 1e4)
    } else {
        format!("{cur_sym}{amt:.0}")
    }
}

/// 专业 K 线主图：零克隆 Arc 切片 + paint_layer 批处理 + 单次文字塑形。
pub fn render_candlestick_canvas(props: CandlestickChartProps) -> impl IntoElement {
    let CandlestickChartProps {
        symbol,
        period_label,
        currency_symbol,
        is_monthly,
        candle_style,
        price_scale_mode,
        right_offset_bars,
        is_panning,
        is_zooming,
        all_bars,
        bars_f64,
        slice_range,
        indicators,
        show_sma5,
        show_sma10,
        show_sma20,
        show_sma50,
        show_boll,
        hover_pos,
        hovered_idx,
        plot_bounds_out,
        sub_indicator,
        on_select_sub_indicator,
    } = props;

    let start = slice_range.start.min(all_bars.len());
    let end = slice_range.end.min(all_bars.len()).max(start);
    let safe_range = start..end;
    let candles = &all_bars[safe_range.clone()];
    let f64_slice = &bars_f64[safe_range.clone()];
    let n = candles.len();

    let (data_min, data_max, latest_close, hi_extremum, lo_extremum, base_price) =
        if f64_slice.is_empty() {
            (0.0, 100.0, None, None, None, 100.0)
        } else {
            let mut lo_min = f64::MAX;
            let mut hi_max = f64::MIN;
            let mut lo_idx = 0usize;
            let mut hi_idx = 0usize;
            for (i, c) in f64_slice.iter().enumerate() {
                if c.low < lo_min {
                    lo_min = c.low;
                    lo_idx = i;
                }
                if c.high > hi_max {
                    hi_max = c.high;
                    hi_idx = i;
                }
            }
            if show_boll && let Some(snap) = &indicators {
                for i in 0..n {
                    let src_idx = start + i;
                    if let Some(Some(u)) = snap.bollinger_upper_20.get(src_idx)
                        && *u > hi_max
                    {
                        hi_max = *u;
                    }
                    if let Some(Some(l)) = snap.bollinger_lower_20.get(src_idx)
                        && *l < lo_min
                    {
                        lo_min = *l;
                    }
                }
            }
            let first = f64_slice[0];
            let base = if first.close > 1e-6 {
                first.close
            } else if first.open > 1e-6 {
                first.open
            } else {
                100.0
            };
            let latest = f64_slice.last().map(|c| c.close);
            (
                lo_min,
                hi_max,
                latest,
                Some((hi_idx, f64_slice[hi_idx].high)),
                Some((lo_idx, f64_slice[lo_idx].low)),
                base,
            )
        };

    let price_scale = PriceScale::from_range(
        data_min,
        data_max,
        price_scale_mode,
        base_price,
        PRICE_MARGIN_TOP,
        PRICE_MARGIN_BOTTOM,
    );
    let price_ticks = price_scale.nice_ticks(5, currency_symbol);
    let time_scale = TimeScale {
        count: n,
        right_offset: right_offset_bars,
    };
    let time_ticks = compute_time_ticks(candles, is_monthly, false, false, 6);
    let vertical_grid_indices: Vec<usize> = time_ticks.iter().map(|t| t.idx).collect();

    let latest_is_gain = f64_slice.last().map(|c| c.close >= c.open).unwrap_or(true);
    let hover_date_label = hovered_idx.and_then(|idx| candles.get(idx)).map(|c| {
        let take_n = if is_monthly { 7 } else { 10 };
        c.date.chars().take(take_n).collect::<String>()
    });

    let grid_color = theme::chart_grid();
    let mut v_grid_color = grid_color;
    v_grid_color.a *= 0.5;
    let hover_band_color = theme::chart_hover_band();
    let crosshair_color = theme::chart_crosshair();
    let gain_color = theme::gain_color();
    let loss_color = theme::loss_color();
    let gain_fill_bg = theme::gain_fill();
    let gain_fill_fg = theme::gain_on_fill();
    let loss_fill_bg = theme::loss_fill();
    let loss_fill_fg = theme::loss_on_fill();
    let sma5_color = theme::ma_sma5();
    let sma10_color = theme::ma_sma10();
    let sma20_color = theme::ma_sma20();
    let sma50_color = theme::ma_sma50();
    let boll_fill_color = theme::boll_band_fill();
    let focus_dot_color = theme::accent_primary();
    let mut focus_halo_color = focus_dot_color;
    focus_halo_color.a = 0.25;
    let bg_root = theme::bg_root();
    let bg_elevated = theme::bg_elevated();
    let border_subtle = theme::border_subtle();
    let border_focus = theme::border_focus();
    let text_primary = theme::text_primary();
    let text_muted = theme::text_muted();
    let area_accent = theme::accent_primary();

    // 左上角内嵌 OHLCV + 均线浮层图例
    let focus_idx = hovered_idx
        .filter(|&idx| idx < n)
        .or_else(|| n.checked_sub(1));
    let legend_overlay = focus_idx.and_then(|idx| {
        let c = candles.get(idx)?;
        let src_idx = start + idx;
        let date_disp = if is_monthly {
            c.date.get(..7).unwrap_or(c.date.as_str())
        } else {
            c.date.get(..10).unwrap_or(c.date.as_str())
        };
        let c_up = f64_slice[idx].close >= f64_slice[idx].open;
        let c_arrow = if c_up { "▲" } else { "▼" };
        let c_color = if c_up { gain_color } else { loss_color };
        let pct_part = c
            .change_percent
            .map(|p| format!("({c_arrow}{p:+.2}%)"))
            .unwrap_or_default();

        let mut row = div()
            .absolute()
            .left(px(8.0))
            .top(px(6.0))
            .max_w(px(760.0))
            .px_2()
            .py(px(3.0))
            .rounded_sm()
            .bg(theme::chart_legend_bg())
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .text_xs()
            .font_family(theme::mono_font())
            .child(
                div()
                    .whitespace_nowrap()
                    .text_color(theme::text_muted())
                    .child(format!("{symbol} · {period_label} · {date_disp}")),
            )
            .child(
                div()
                    .whitespace_nowrap()
                    .text_color(theme::text_secondary())
                    .child(format!("开:{}", c.open)),
            )
            .child(
                div()
                    .whitespace_nowrap()
                    .text_color(gain_color)
                    .child(format!("高:{}", c.high)),
            )
            .child(
                div()
                    .whitespace_nowrap()
                    .text_color(loss_color)
                    .child(format!("低:{}", c.low)),
            )
            .child(
                div()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c_color)
                    .child(format!("收:{}{pct_part}", c.close)),
            );

        if let Some(ind) = indicators.as_deref() {
            let fmt_ma = |s: &[Option<f64>]| -> String {
                s.get(src_idx)
                    .copied()
                    .flatten()
                    .map(|v| format!("{v:.2}"))
                    .unwrap_or_else(|| theme::EMPTY_VALUE.to_string())
            };
            if show_sma5 {
                row = row.child(
                    div()
                        .whitespace_nowrap()
                        .text_color(sma5_color)
                        .child(format!("MA5:{}", fmt_ma(&ind.sma_5))),
                );
            }
            if show_sma10 {
                row = row.child(
                    div()
                        .whitespace_nowrap()
                        .text_color(sma10_color)
                        .child(format!("MA10:{}", fmt_ma(&ind.sma_10))),
                );
            }
            if show_sma20 {
                row = row.child(
                    div()
                        .whitespace_nowrap()
                        .text_color(sma20_color)
                        .child(format!("MA20:{}", fmt_ma(&ind.sma_20))),
                );
            }
            if show_sma50 {
                row = row.child(
                    div()
                        .whitespace_nowrap()
                        .text_color(sma50_color)
                        .child(format!("MA50:{}", fmt_ma(&ind.sma_50))),
                );
            }
            if show_boll {
                let u = fmt_ma(&ind.bollinger_upper_20);
                let l = fmt_ma(&ind.bollinger_lower_20);
                row = row.child(
                    div()
                        .whitespace_nowrap()
                        .text_color(sma20_color)
                        .child(format!("BOLL:{l}~{u}")),
                );
            }
        }
        Some(row)
    });

    // 自动避让悬浮详情卡（平移或活跃缩放期间抑制重建，确保高帧率）
    let tooltip_card = if !is_panning
        && !is_zooming
        && let Some(idx) = hovered_idx
        && let Some(c) = candles.get(idx)
    {
        let cf = f64_slice[idx];
        let dock_right = idx * 2 < n;
        let prev_close_v = idx
            .checked_sub(1)
            .and_then(|pi| f64_slice.get(pi))
            .map(|pc| pc.close)
            .filter(|&v| v > 0.0)
            .unwrap_or(cf.open);
        let chg = cf.close - prev_close_v;
        let chg_pct = c.change_percent.unwrap_or_else(|| {
            if prev_close_v > 0.0 {
                (cf.close - prev_close_v) / prev_close_v * 100.0
            } else {
                0.0
            }
        });
        let amp_pct = if prev_close_v > 0.0 {
            (cf.high - cf.low) / prev_close_v * 100.0
        } else {
            0.0
        };
        let turnover = (cf.volume.max(0) as f64) * cf.close;
        let up = chg >= 0.0;
        let arrow = if up { "▲" } else { "▼" };
        let chg_c = if up { gain_color } else { loss_color };
        let date_disp = if is_monthly {
            c.date.get(..7).unwrap_or(c.date.as_str()).to_string()
        } else {
            c.date.get(..10).unwrap_or(c.date.as_str()).to_string()
        };

        let kv = |k: &'static str, v: String, vc: Hsla| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .text_xs()
                .child(div().text_color(theme::text_muted()).child(k))
                .child(
                    div()
                        .font_family(theme::mono_font())
                        .text_color(vc)
                        .child(v),
                )
        };

        let mut card = div()
            .absolute()
            .w(px(168.0))
            .p_2()
            .rounded_md()
            .bg(theme::chart_tooltip_bg())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                div()
                    .pb_1()
                    .mb_0p5()
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .font_family(theme::mono_font())
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary)
                            .child(date_disp),
                    )
                    .child(
                        div()
                            .text_color(chg_c)
                            .child(format!("{arrow} {chg_pct:+.2}%")),
                    ),
            )
            .child(kv(
                "开盘",
                format!("{currency_symbol}{:.2}", cf.open),
                text_primary,
            ))
            .child(kv(
                "最高",
                format!("{currency_symbol}{:.2}", cf.high),
                gain_color,
            ))
            .child(kv(
                "最低",
                format!("{currency_symbol}{:.2}", cf.low),
                loss_color,
            ))
            .child(kv(
                "收盘",
                format!("{currency_symbol}{:.2}", cf.close),
                chg_c,
            ))
            .child(kv("涨跌额", format!("{chg:+.2}"), chg_c))
            .child(kv(
                "振幅",
                format!("{amp_pct:.2}%"),
                theme::text_secondary(),
            ))
            .child(kv(
                "成交量",
                format_compact_vol_local(cf.volume),
                text_primary,
            ))
            .child(kv(
                "成交额",
                format_compact_amt_local(currency_symbol, turnover),
                theme::text_secondary(),
            ));

        card = if dock_right {
            card.right(px(10.0)).top(px(10.0))
        } else {
            card.left(px(10.0)).top(px(38.0))
        };
        Some(card)
    } else {
        None
    };

    let sub_chart_el = render_sub_chart_section(
        SubChartProps {
            bars_f64: Arc::clone(&bars_f64),
            slice_range: safe_range.clone(),
            indicators: indicators.clone(),
            is_intraday: false,
            prev_close: 0.0,
            active_indicator: sub_indicator,
            hovered_idx,
            left_axis_width: px(0.0),
            right_axis_width: px(KLINE_RIGHT_AXIS_W),
            right_offset_bars,
            vertical_grid_indices,
            extended_bands: Vec::new(),
            session_dividers: Vec::new(),
        },
        on_select_sub_indicator,
    );

    let plot_bounds_canvas = Arc::clone(&plot_bounds_out);
    let plot_bounds_axis = Arc::clone(&plot_bounds_out);
    let ticks_main = price_ticks.clone();
    let ticks_axis = price_ticks;
    let time_ticks_main = time_ticks.clone();
    let time_ticks_axis = time_ticks;
    let wm_symbol = symbol;
    let wm_period = period_label;
    let cur_sym_axis = currency_symbol;
    let cur_sym_main = currency_symbol;
    let bars_f64_paint = Arc::clone(&bars_f64);
    let indicators_paint = indicators;
    let range_paint = safe_range;

    let main_canvas = canvas(
        move |bounds, _, _| {
            if let Ok(mut guard) = plot_bounds_canvas.lock() {
                *guard = Some(bounds);
            }
            bounds
        },
        move |bounds: Bounds<Pixels>, _, window, cx| {
            let f64_bars = &bars_f64_paint[range_paint.clone()];
            let count = f64_bars.len();
            if count == 0 || bounds.size.width <= px(20.0) || bounds.size.height <= px(24.0) {
                return;
            }

            let left = bounds.origin.x;
            let right = bounds.origin.x + bounds.size.width;
            let top = bounds.origin.y;
            let width = bounds.size.width;
            let height = bounds.size.height;
            let slot_w = time_scale.slot_width(width);
            let x_at = |idx: usize| -> Pixels { time_scale.bar_center_x(idx, left, width) };
            let y_at = |p: f64| -> Pixels { price_scale.value_to_y(p, top, height) };

            // Layer 1: 水印与网格线
            paint_watermark(bounds, &wm_symbol, wm_period, window, cx);
            window.paint_layer(|window| {
                for tick in &ticks_main {
                    let y = top + height * tick.y_frac;
                    window.paint_quad(fill(
                        Bounds {
                            origin: Point { x: left, y },
                            size: Size {
                                width,
                                height: px(1.0),
                            },
                        },
                        grid_color,
                    ));
                }
                for t_tick in &time_ticks_main {
                    if t_tick.idx < count {
                        let vx = x_at(t_tick.idx);
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point { x: vx, y: top },
                                size: Size {
                                    width: px(1.0),
                                    height,
                                },
                            },
                            v_grid_color,
                        ));
                    }
                }
            });

            // Layer 2: 布林带通道阴影与上下轨
            if show_boll && let Some(snap) = &indicators_paint {
                let mut upper_pts: Vec<Point<Pixels>> = Vec::new();
                let mut lower_pts: Vec<Point<Pixels>> = Vec::new();
                for i in 0..count {
                    let src_idx = range_paint.start + i;
                    if let (Some(Some(u)), Some(Some(l))) = (
                        snap.bollinger_upper_20.get(src_idx),
                        snap.bollinger_lower_20.get(src_idx),
                    ) {
                        let x = x_at(i);
                        upper_pts.push(Point { x, y: y_at(*u) });
                        lower_pts.push(Point { x, y: y_at(*l) });
                    }
                }
                if upper_pts.len() >= 2 {
                    let mut fill_path = PathBuilder::fill();
                    fill_path.move_to(upper_pts[0]);
                    for pt in upper_pts.iter().skip(1) {
                        fill_path.line_to(*pt);
                    }
                    for pt in lower_pts.iter().rev() {
                        fill_path.line_to(*pt);
                    }
                    fill_path.close();
                    if let Ok(path) = fill_path.build() {
                        window.paint_path(path, boll_fill_color);
                    }

                    let mut up_line = PathBuilder::stroke(px(1.0));
                    let mut lo_line = PathBuilder::stroke(px(1.0));
                    up_line.move_to(upper_pts[0]);
                    lo_line.move_to(lower_pts[0]);
                    for i in 1..upper_pts.len() {
                        up_line.line_to(upper_pts[i]);
                        lo_line.line_to(lower_pts[i]);
                    }
                    if let Ok(p) = up_line.build() {
                        window.paint_path(p, sma20_color);
                    }
                    if let Ok(p) = lo_line.build() {
                        window.paint_path(p, sma20_color);
                    }
                }
            }

            // Layer 3: 悬停带与蜡烛批处理（或面积渐变）
            match candle_style {
                CandleStyle::Solid | CandleStyle::Hollow => {
                    window.paint_layer(|window| {
                        if let Some(idx) = hovered_idx
                            && idx < count
                        {
                            let cx_px = x_at(idx);
                            let slot_left = cx_px - slot_w * 0.5;
                            window.paint_quad(fill(
                                Bounds {
                                    origin: Point {
                                        x: slot_left,
                                        y: top,
                                    },
                                    size: Size {
                                        width: slot_w.max(px(4.0)),
                                        height,
                                    },
                                },
                                hover_band_color,
                            ));
                        }

                        let body_w = (slot_w * 0.66).clamp(px(2.0), px(18.0));
                        let wick_w = px(1.0);
                        for (idx, c) in f64_bars.iter().enumerate() {
                            let is_gain = c.close >= c.open;
                            let color = if is_gain { gain_color } else { loss_color };

                            let center_x = x_at(idx);
                            let y_high = y_at(c.high);
                            let y_low = y_at(c.low);
                            let y_open = y_at(c.open);
                            let y_close = y_at(c.close);
                            let body_top = y_open.min(y_close);
                            let body_h = (y_open - y_close).abs().max(px(1.5));
                            let body_bottom = body_top + body_h;

                            if candle_style == CandleStyle::Hollow && is_gain {
                                if body_top > y_high {
                                    window.paint_quad(fill(
                                        Bounds {
                                            origin: Point {
                                                x: center_x - wick_w * 0.5,
                                                y: y_high,
                                            },
                                            size: Size {
                                                width: wick_w,
                                                height: (body_top - y_high).max(px(0.5)),
                                            },
                                        },
                                        color,
                                    ));
                                }
                                if y_low > body_bottom {
                                    window.paint_quad(fill(
                                        Bounds {
                                            origin: Point {
                                                x: center_x - wick_w * 0.5,
                                                y: body_bottom,
                                            },
                                            size: Size {
                                                width: wick_w,
                                                height: (y_low - body_bottom).max(px(0.5)),
                                            },
                                        },
                                        color,
                                    ));
                                }
                                window.paint_quad(quad(
                                    Bounds {
                                        origin: Point {
                                            x: center_x - body_w * 0.5,
                                            y: body_top,
                                        },
                                        size: Size {
                                            width: body_w,
                                            height: body_h.max(px(2.0)),
                                        },
                                    },
                                    Corners::all(px(0.0)),
                                    bg_root,
                                    Edges::all(px(1.2)),
                                    color,
                                    BorderStyle::Solid,
                                ));
                            } else {
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: Point {
                                            x: center_x - wick_w * 0.5,
                                            y: y_high,
                                        },
                                        size: Size {
                                            width: wick_w,
                                            height: (y_low - y_high).max(px(1.0)),
                                        },
                                    },
                                    color,
                                ));
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: Point {
                                            x: center_x - body_w * 0.5,
                                            y: body_top,
                                        },
                                        size: Size {
                                            width: body_w,
                                            height: body_h,
                                        },
                                    },
                                    color,
                                ));
                            }
                        }
                    });
                }
                CandleStyle::Area => {
                    if let Some(idx) = hovered_idx
                        && idx < count
                    {
                        let cx_px = x_at(idx);
                        let slot_left = cx_px - slot_w * 0.5;
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point {
                                    x: slot_left,
                                    y: top,
                                },
                                size: Size {
                                    width: slot_w.max(px(4.0)),
                                    height,
                                },
                            },
                            hover_band_color,
                        ));
                    }
                    if count >= 2 {
                        let baseline_y = top + height;
                        let mut area_path = PathBuilder::fill();
                        area_path.move_to(Point {
                            x: x_at(0),
                            y: baseline_y,
                        });
                        let mut line_path = PathBuilder::stroke(px(1.8));
                        for (i, c) in f64_bars.iter().enumerate() {
                            let pt = Point {
                                x: x_at(i),
                                y: y_at(c.close),
                            };
                            area_path.line_to(pt);
                            if i == 0 {
                                line_path.move_to(pt);
                            } else {
                                line_path.line_to(pt);
                            }
                        }
                        area_path.line_to(Point {
                            x: x_at(count - 1),
                            y: baseline_y,
                        });
                        area_path.close();

                        let mut top_col = area_accent;
                        top_col.a = if theme::is_dark() { 0.24 } else { 0.18 };
                        let mut bot_col = area_accent;
                        bot_col.a = 0.0;

                        if let Ok(path) = area_path.build() {
                            window.paint_path(
                                path,
                                linear_gradient(
                                    180.0,
                                    linear_color_stop(top_col, 0.0),
                                    linear_color_stop(bot_col, 1.0),
                                ),
                            );
                        }
                        if let Ok(path) = line_path.build() {
                            window.paint_path(path, area_accent);
                        }
                    }
                }
            }

            // Layer 4: 均线 Path 叠加
            if let Some(snap) = &indicators_paint {
                let draw_ma =
                    |series: &[Option<f64>], color: Hsla, window: &mut gpui_kit::Window| {
                        let mut builder = PathBuilder::stroke(px(1.4));
                        let mut started = false;
                        for i in 0..count {
                            let src_idx = range_paint.start + i;
                            if let Some(Some(val)) = series.get(src_idx) {
                                let pt = Point {
                                    x: x_at(i),
                                    y: y_at(*val),
                                };
                                if !started {
                                    builder.move_to(pt);
                                    started = true;
                                } else {
                                    builder.line_to(pt);
                                }
                            } else {
                                started = false;
                            }
                        }
                        if let Ok(path) = builder.build() {
                            window.paint_path(path, color);
                        }
                    };
                if show_sma5 {
                    draw_ma(&snap.sma_5, sma5_color, window);
                }
                if show_sma10 {
                    draw_ma(&snap.sma_10, sma10_color, window);
                }
                if show_sma20 {
                    draw_ma(&snap.sma_20, sma20_color, window);
                }
                if show_sma50 {
                    draw_ma(&snap.sma_50, sma50_color, window);
                }
            }

            // Layer 5: 极值指针线 + 最新价水平虚线 + 十字光标（单次文字塑形）
            let extremum_font = px(10.0);
            let extremum_lh = extremum_font * 1.25;
            window.paint_layer(|window| {
                let draw_extremum = |idx: usize,
                                     val: f64,
                                     color: Hsla,
                                     is_high: bool,
                                     window: &mut gpui_kit::Window,
                                     cx: &mut gpui_kit::App| {
                    let px_x = x_at(idx);
                    let py_y = y_at(val);
                    let label = price_scale.format_label(val, cur_sym_main);
                    let shaped = measure_canvas_text(
                        &label,
                        extremum_font,
                        FontWeight::MEDIUM,
                        color,
                        window,
                    );
                    let line_len = px(14.0);
                    let go_right = idx * 2 < count;
                    let (seg_x, text_x) = if go_right {
                        (
                            px_x,
                            (px_x + line_len + px(3.0)).min(right - shaped.width - px(4.0)),
                        )
                    } else {
                        (
                            px_x - line_len,
                            (px_x - line_len - shaped.width - px(3.0)).max(left + px(4.0)),
                        )
                    };
                    window.paint_quad(fill(
                        Bounds {
                            origin: Point {
                                x: seg_x.max(left),
                                y: py_y,
                            },
                            size: Size {
                                width: line_len,
                                height: px(1.0),
                            },
                        },
                        color,
                    ));
                    let text_y = if is_high {
                        (py_y - extremum_lh * 0.55).max(top + px(2.0))
                    } else {
                        (py_y - extremum_lh * 0.45).min(top + height - extremum_lh - px(2.0))
                    };
                    paint_shaped_line(
                        &shaped,
                        extremum_font,
                        Point {
                            x: text_x,
                            y: text_y,
                        },
                        window,
                        cx,
                    );
                };
                if let Some((hi_idx, hi_val)) = hi_extremum {
                    draw_extremum(hi_idx, hi_val, gain_color, true, window, cx);
                }
                if let Some((lo_idx, lo_val)) = lo_extremum {
                    draw_extremum(lo_idx, lo_val, loss_color, false, window, cx);
                }

                if let Some(last_p) = latest_close {
                    let y_last = y_at(last_p);
                    let mut ref_col = if latest_is_gain {
                        gain_color
                    } else {
                        loss_color
                    };
                    ref_col.a = 0.65;
                    paint_dashed_h_line(left, right, y_last, px(4.0), px(4.0), ref_col, window);
                }

                if let Some(idx) = hovered_idx
                    && idx < count
                {
                    let cx_px = x_at(idx);
                    paint_dashed_v_line(
                        cx_px,
                        top,
                        top + height,
                        px(4.0),
                        px(4.0),
                        crosshair_color,
                        window,
                    );
                    let close_y = f64_bars.get(idx).map(|c| y_at(c.close));
                    let hy = hover_pos
                        .map(|hp| hp.y)
                        .filter(|y| *y >= top && *y <= top + height)
                        .or(close_y);
                    if let Some(y_line) = hy {
                        paint_dashed_h_line(
                            left,
                            right,
                            y_line,
                            px(4.0),
                            px(4.0),
                            crosshair_color,
                            window,
                        );
                    }
                    if let Some(cy) = close_y {
                        paint_circle_dot(
                            Point { x: cx_px, y: cy },
                            px(3.5),
                            focus_dot_color,
                            Some(focus_halo_color),
                            window,
                        );
                    }
                }
            });
        },
    )
    .size_full();

    // 右侧价格轴 Canvas（paint_layer + 单次文字塑形）
    let right_axis_canvas = canvas(
        move |bounds, _, _| bounds,
        move |bounds: Bounds<Pixels>, _, window, cx| {
            let font_size = px(10.0);
            let line_h = font_size * 1.25;
            let height = bounds.size.height;
            let top = bounds.origin.y;

            window.paint_layer(|window| {
                for tick in &ticks_axis {
                    let y = top + height * tick.y_frac;
                    window.paint_quad(fill(
                        Bounds {
                            origin: Point {
                                x: bounds.origin.x,
                                y,
                            },
                            size: Size {
                                width: px(4.0),
                                height: px(1.0),
                            },
                        },
                        border_subtle,
                    ));
                    let shaped = measure_canvas_text(
                        &tick.label,
                        font_size,
                        FontWeight::NORMAL,
                        text_muted,
                        window,
                    );
                    let text_x = (bounds.origin.x + bounds.size.width - shaped.width - px(6.0))
                        .max(bounds.origin.x + px(5.0));
                    let text_y =
                        (y - line_h * 0.5).clamp(top + px(1.0), top + height - line_h - px(1.0));
                    paint_shaped_line(
                        &shaped,
                        font_size,
                        Point {
                            x: text_x,
                            y: text_y,
                        },
                        window,
                        cx,
                    );
                }

                let pill_h = px(18.0);
                if let Some(last_p) = latest_close {
                    let y_last = price_scale.value_to_y(last_p, top, height);
                    let pill_top = (y_last - pill_h * 0.5)
                        .clamp(top + px(1.0), top + height - pill_h - px(1.0));
                    let lbl = price_scale.format_label(last_p, cur_sym_axis);
                    paint_axis_pill(
                        Bounds {
                            origin: Point {
                                x: bounds.origin.x + px(2.0),
                                y: pill_top,
                            },
                            size: Size {
                                width: (bounds.size.width - px(4.0)).max(px(24.0)),
                                height: pill_h,
                            },
                        },
                        &lbl,
                        font_size,
                        FontWeight::BOLD,
                        if latest_is_gain {
                            gain_fill_bg
                        } else {
                            loss_fill_bg
                        },
                        if latest_is_gain {
                            gain_fill_fg
                        } else {
                            loss_fill_fg
                        },
                        None,
                        true,
                        window,
                        cx,
                    );
                }

                if hovered_idx.is_some()
                    && let Some(hp) = hover_pos
                    && let Some(pb) = plot_bounds_axis.lock().ok().and_then(|g| *g)
                    && pb.size.height > px(10.0)
                    && hp.y >= pb.origin.y
                    && hp.y <= pb.origin.y + pb.size.height
                {
                    let hover_price = price_scale.y_to_value(hp.y, pb.origin.y, pb.size.height);
                    let frac = ((hp.y - pb.origin.y) / pb.size.height).clamp(0.0, 1.0);
                    let y_hover = top + height * frac;
                    let pill_top = (y_hover - pill_h * 0.5)
                        .clamp(top + px(1.0), top + height - pill_h - px(1.0));
                    let lbl = price_scale.format_label(hover_price, cur_sym_axis);
                    paint_axis_pill(
                        Bounds {
                            origin: Point {
                                x: bounds.origin.x + px(2.0),
                                y: pill_top,
                            },
                            size: Size {
                                width: (bounds.size.width - px(4.0)).max(px(24.0)),
                                height: pill_h,
                            },
                        },
                        &lbl,
                        font_size,
                        FontWeight::MEDIUM,
                        bg_elevated,
                        text_primary,
                        Some(border_focus),
                        true,
                        window,
                        cx,
                    );
                }
            });
        },
    )
    .size_full();

    // 底部时间轴 Canvas（paint_layer + 单次文字塑形）
    let accent_bg = theme::accent_bg();
    let accent_text = theme::accent_text();
    let time_axis_canvas = canvas(
        move |bounds, _, _| bounds,
        move |bounds: Bounds<Pixels>, _, window, cx| {
            let left = bounds.origin.x;
            let right = bounds.origin.x + bounds.size.width;
            let width = bounds.size.width;
            let top = bounds.origin.y;
            let font_size = px(10.0);
            let line_h = font_size * 1.25;

            window.paint_layer(|window| {
                let mut last_right_x = left - px(20.0);
                for t_tick in &time_ticks_axis {
                    if t_tick.idx >= n {
                        continue;
                    }
                    let cx_px = time_scale.bar_center_x(t_tick.idx, left, width);
                    let weight = if t_tick.is_major {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    };
                    let color = if t_tick.is_major {
                        text_primary
                    } else {
                        text_muted
                    };
                    let shaped =
                        measure_canvas_text(&t_tick.label, font_size, weight, color, window);
                    let text_x = (cx_px - shaped.width * 0.5).clamp(
                        left + px(2.0),
                        (right - shaped.width - px(2.0)).max(left + px(2.0)),
                    );
                    if text_x < last_right_x + px(12.0) {
                        continue;
                    }
                    window.paint_quad(fill(
                        Bounds {
                            origin: Point { x: cx_px, y: top },
                            size: Size {
                                width: px(1.0),
                                height: px(4.0),
                            },
                        },
                        border_subtle,
                    ));
                    paint_shaped_line(
                        &shaped,
                        font_size,
                        Point {
                            x: text_x,
                            y: top + px(6.0),
                        },
                        window,
                        cx,
                    );
                    last_right_x = text_x + shaped.width;
                }

                if let Some(idx) = hovered_idx
                    && idx < n
                    && let Some(lbl) = &hover_date_label
                {
                    let cx_px = time_scale.bar_center_x(idx, left, width);
                    let shaped = measure_canvas_text(
                        lbl,
                        font_size,
                        FontWeight::SEMIBOLD,
                        accent_text,
                        window,
                    );
                    let pill_w = shaped.width + px(12.0);
                    let pill_h = (line_h + px(4.0)).min(bounds.size.height - px(4.0));
                    let pill_x = (cx_px - pill_w * 0.5).clamp(
                        left + px(2.0),
                        (right - pill_w - px(2.0)).max(left + px(2.0)),
                    );
                    let pill_y = top + (bounds.size.height - pill_h) * 0.5;
                    paint_axis_pill(
                        Bounds {
                            origin: Point {
                                x: pill_x,
                                y: pill_y,
                            },
                            size: Size {
                                width: pill_w,
                                height: pill_h,
                            },
                        },
                        lbl,
                        font_size,
                        FontWeight::SEMIBOLD,
                        accent_bg,
                        accent_text,
                        Some(border_focus),
                        false,
                        window,
                        cx,
                    );
                }
            });
        },
    )
    .size_full();

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme::bg_root())
        .overflow_hidden()
        .when(is_panning, |el| el.cursor_grabbing())
        .when(!is_panning, |el| el.cursor_crosshair())
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(main_canvas)
                        .when_some(legend_overlay, |el, ov| el.child(ov))
                        .when_some(tooltip_card, |el, card| el.child(card)),
                )
                .child(
                    div()
                        .w(px(KLINE_RIGHT_AXIS_W))
                        .h_full()
                        .bg(theme::bg_sidebar())
                        .border_l_1()
                        .border_color(theme::border_subtle())
                        .child(right_axis_canvas),
                ),
        )
        .child(sub_chart_el)
        .child(
            div()
                .h(px(24.0))
                .w_full()
                .bg(theme::bg_sidebar())
                .border_t_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_row()
                .child(div().flex_1().min_w_0().h_full().child(time_axis_canvas))
                .child(
                    div()
                        .w(px(KLINE_RIGHT_AXIS_W))
                        .h_full()
                        .border_l_1()
                        .border_color(theme::border_subtle()),
                ),
        )
}
