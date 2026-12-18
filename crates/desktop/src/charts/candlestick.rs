use std::sync::{Arc, Mutex};

use gpui_kit::{
    Bounds, FontWeight, Hsla, IntoElement, ParentElement, PathBuilder, Pixels, Point, Styled,
    canvas, div, fill, prelude::FluentBuilder as _, px, relative,
};
use rust_decimal::prelude::ToPrimitive;

use folio_finance::{Candle, TechnicalIndicatorsSnapshot};

use crate::charts::sub_chart::{
    SubChartIndicator, SubChartProps, SubIndicatorSelectCallback, render_sub_chart_section,
};
use crate::theme;

const KLINE_RIGHT_AXIS_W: f32 = 76.0;
const KLINE_PAD_X: f32 = 10.0;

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
    pub currency_symbol: &'static str,
    pub is_monthly: bool,
    pub candles: Vec<Candle>,
    pub indicators: Option<TechnicalIndicatorsSnapshot>,
    pub slice_offset: usize,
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

/// 专业 K 线主图 + 均线/布林带叠加 + 极值价位标注 + 右侧动态刻度与十字价签 + 共享多指标副图。
pub fn render_candlestick_canvas(props: CandlestickChartProps) -> impl IntoElement {
    let CandlestickChartProps {
        currency_symbol,
        is_monthly,
        candles,
        indicators,
        slice_offset,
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

    let n = candles.len();

    let (min_p, max_p, latest_close, high_marker, low_marker, axis_dates) = if candles.is_empty() {
        (0.0, 100.0, None, None, None, Vec::new())
    } else {
        let mut lo_min = f64::MAX;
        let mut hi_max = f64::MIN;
        let mut lo_idx = 0usize;
        let mut hi_idx = 0usize;
        for (i, c) in candles.iter().enumerate() {
            let lo = c.low.to_f64().unwrap_or(0.0);
            let hi = c.high.to_f64().unwrap_or(0.0);
            if lo < lo_min {
                lo_min = lo;
                lo_idx = i;
            }
            if hi > hi_max {
                hi_max = hi;
                hi_idx = i;
            }
        }
        if show_boll && let Some(snap) = &indicators {
            for i in 0..n {
                let src_idx = slice_offset + i;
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
        let span = (hi_max - lo_min).max(0.01);
        let adj_min = lo_min - span * 0.08;
        let adj_max = hi_max + span * 0.08;
        let latest = candles.last().and_then(|c| c.close.to_f64());

        let hi_val = candles[hi_idx].high.to_f64().unwrap_or(hi_max);
        let lo_val = candles[lo_idx].low.to_f64().unwrap_or(lo_min);
        let adj_span = (adj_max - adj_min).max(0.01);
        let hi_mark = (
            ((hi_idx as f32 + 0.5) / n.max(1) as f32).clamp(0.04, 0.84),
            ((adj_max - hi_val) / adj_span).clamp(0.01, 0.25) as f32,
            format!("{currency_symbol}{hi_val:.2}"),
        );
        let lo_mark = (
            ((lo_idx as f32 + 0.5) / n.max(1) as f32).clamp(0.04, 0.84),
            (((adj_max - lo_val) / adj_span) as f32 - 0.06).clamp(0.68, 0.91),
            format!("{currency_symbol}{lo_val:.2}"),
        );

        let fmt_axis_date = |c: &Candle| -> String {
            let take_n = if is_monthly { 7 } else { 10 };
            c.date.chars().take(take_n).collect()
        };
        let dates = if n >= 5 {
            vec![0, n / 4, n / 2, (n * 3) / 4, n - 1]
                .into_iter()
                .map(|idx| fmt_axis_date(&candles[idx]))
                .collect()
        } else {
            candles.iter().map(fmt_axis_date).collect()
        };

        (
            adj_min,
            adj_max,
            latest,
            Some(hi_mark),
            Some(lo_mark),
            dates,
        )
    };

    let span_p = (max_p - min_p).max(0.01);
    let price_ticks: Vec<String> = (0..=4)
        .map(|i| {
            let p = max_p - span_p * (i as f64 / 4.0);
            format!("{currency_symbol}{p:.2}")
        })
        .collect();

    let latest_candle = candles.last();
    let latest_is_gain = latest_candle.map(|c| c.close >= c.open).unwrap_or(true);
    let latest_price_str = latest_close
        .map(|p| format!("{currency_symbol}{p:.2}"))
        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string());
    let latest_y_frac = latest_close
        .map(|p| ((max_p - p) / span_p).clamp(0.03, 0.90) as f32)
        .unwrap_or(0.5);

    let hover_y_badge: Option<(f32, String)> = hovered_idx.and_then(|_| {
        let hp = hover_pos?;
        let bounds = plot_bounds_out.lock().ok().and_then(|g| *g)?;
        if bounds.size.height <= px(10.0) {
            return None;
        }
        let frac = ((hp.y - bounds.origin.y) / bounds.size.height).clamp(0.0, 1.0);
        let p = max_p - span_p * (frac as f64);
        Some((frac.clamp(0.03, 0.90), format!("{currency_symbol}{p:.2}")))
    });

    let hover_date_label = hovered_idx.and_then(|idx| candles.get(idx)).map(|c| {
        let take_n = if is_monthly { 7 } else { 10 };
        c.date.chars().take(take_n).collect::<String>()
    });

    let grid_color = theme::chart_grid();
    let ref_line_color = theme::chart_ref_line();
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

    let sub_chart_el = render_sub_chart_section(
        SubChartProps {
            candles: &candles,
            indicators: indicators.as_ref(),
            slice_offset,
            is_intraday: false,
            prev_close: 0.0,
            active_indicator: sub_indicator,
            hovered_idx,
            left_axis_width: px(0.0),
            right_axis_width: px(KLINE_RIGHT_AXIS_W),
            pad_x: px(KLINE_PAD_X),
            vertical_lines_frac: Vec::new(),
        },
        on_select_sub_indicator,
    );

    let plot_bounds_canvas = Arc::clone(&plot_bounds_out);

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme::bg_root())
        .overflow_hidden()
        .cursor_crosshair()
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
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    let pad_x = px(KLINE_PAD_X);
                                    let pad_top = px(14.0);
                                    let pad_bottom = px(12.0);
                                    let chart_left = bounds.origin.x + pad_x;
                                    let chart_right = bounds.origin.x + bounds.size.width - pad_x;
                                    let total_w = (chart_right - chart_left).max(px(10.0));
                                    let price_h =
                                        (bounds.size.height - pad_top - pad_bottom).max(px(20.0));
                                    if let Ok(mut guard) = plot_bounds_canvas.lock() {
                                        *guard = Some(Bounds {
                                            origin: Point {
                                                x: chart_left,
                                                y: bounds.origin.y + pad_top,
                                            },
                                            size: gpui_kit::Size {
                                                width: total_w,
                                                height: price_h,
                                            },
                                        });
                                    }
                                    (bounds, candles, indicators)
                                },
                                move |bounds: Bounds<Pixels>,
                                      (_, candles, indicators): (
                                    Bounds<Pixels>,
                                    Vec<Candle>,
                                    Option<TechnicalIndicatorsSnapshot>,
                                ),
                                      window,
                                      _cx| {
                                    if candles.is_empty()
                                        || bounds.size.width <= px(20.0)
                                        || bounds.size.height <= px(24.0)
                                    {
                                        return;
                                    }

                                    let pad_x = px(KLINE_PAD_X);
                                    let pad_top = px(14.0);
                                    let pad_bottom = px(12.0);
                                    let chart_left = bounds.origin.x + pad_x;
                                    let chart_right = bounds.origin.x + bounds.size.width - pad_x;
                                    let total_w = (chart_right - chart_left).max(px(10.0));
                                    let price_top = bounds.origin.y + pad_top;
                                    let price_h =
                                        (bounds.size.height - pad_top - pad_bottom).max(px(20.0));

                                    // 1. 横向参考网格线
                                    for i in 0..=4 {
                                        let frac = i as f32 / 4.0;
                                        let y = price_top + price_h * frac;
                                        window.paint_quad(fill(
                                            Bounds {
                                                origin: Point { x: chart_left, y },
                                                size: gpui_kit::Size {
                                                    width: total_w,
                                                    height: px(1.0),
                                                },
                                            },
                                            grid_color,
                                        ));
                                    }

                                    let count = candles.len();
                                    let slot_w = total_w / count as f32;
                                    let body_w = (slot_w * 0.62).clamp(px(2.0), px(14.0));
                                    let wick_w = px(1.3);

                                    let price_to_y = |p: f64| -> Pixels {
                                        let ratio = ((max_p - p) / span_p).clamp(0.0, 1.0) as f32;
                                        price_top + price_h * ratio
                                    };

                                    // 2. 布林带通道阴影与上下轨（在蜡烛线底层绘制）
                                    if show_boll && let Some(snap) = &indicators {
                                        let mut upper_pts: Vec<Point<Pixels>> = Vec::new();
                                        let mut lower_pts: Vec<Point<Pixels>> = Vec::new();
                                        for i in 0..count {
                                            let src_idx = slice_offset + i;
                                            if let (Some(Some(u)), Some(Some(l))) = (
                                                snap.bollinger_upper_20.get(src_idx),
                                                snap.bollinger_lower_20.get(src_idx),
                                            ) {
                                                let x = chart_left + slot_w * (i as f32 + 0.5);
                                                upper_pts.push(Point {
                                                    x,
                                                    y: price_to_y(*u),
                                                });
                                                lower_pts.push(Point {
                                                    x,
                                                    y: price_to_y(*l),
                                                });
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

                                    // 3. 最新收盘价水平参考虚线
                                    if let Some(last_p) = latest_close {
                                        let y_last = price_to_y(last_p);
                                        let dash_w = px(5.0);
                                        let dash_gap = px(4.0);
                                        let mut x_cur = chart_left;
                                        while x_cur < chart_right {
                                            let seg_w = (chart_right - x_cur).min(dash_w);
                                            window.paint_quad(fill(
                                                Bounds {
                                                    origin: Point {
                                                        x: x_cur,
                                                        y: y_last,
                                                    },
                                                    size: gpui_kit::Size {
                                                        width: seg_w,
                                                        height: px(1.0),
                                                    },
                                                },
                                                ref_line_color,
                                            ));
                                            x_cur += dash_w + dash_gap;
                                        }
                                    }

                                    // 4. 悬停列的柔和背景高亮带
                                    if let Some(idx) = hovered_idx
                                        && idx < count
                                    {
                                        let slot_left = chart_left + slot_w * (idx as f32);
                                        window.paint_quad(fill(
                                            Bounds {
                                                origin: Point {
                                                    x: slot_left,
                                                    y: price_top,
                                                },
                                                size: gpui_kit::Size {
                                                    width: slot_w.max(px(4.0)),
                                                    height: price_h,
                                                },
                                            },
                                            hover_band_color,
                                        ));
                                    }

                                    // 5. 绘制蜡烛线（上下影线与实体）
                                    for (idx, c) in candles.iter().enumerate() {
                                        let open = c.open.to_f64().unwrap_or(0.0);
                                        let close = c.close.to_f64().unwrap_or(0.0);
                                        let high = c.high.to_f64().unwrap_or(0.0);
                                        let low = c.low.to_f64().unwrap_or(0.0);

                                        let is_gain = close >= open;
                                        let color = if is_gain { gain_color } else { loss_color };

                                        let center_x = chart_left + slot_w * (idx as f32 + 0.5);
                                        let y_high = price_to_y(high);
                                        let y_low = price_to_y(low);
                                        let y_open = price_to_y(open);
                                        let y_close = price_to_y(close);

                                        window.paint_quad(fill(
                                            Bounds {
                                                origin: Point {
                                                    x: center_x - wick_w * 0.5,
                                                    y: y_high,
                                                },
                                                size: gpui_kit::Size {
                                                    width: wick_w,
                                                    height: (y_low - y_high).max(px(1.0)),
                                                },
                                            },
                                            color,
                                        ));

                                        let body_top = y_open.min(y_close);
                                        let body_h = (y_open - y_close).abs().max(px(1.5));
                                        window.paint_quad(fill(
                                            Bounds {
                                                origin: Point {
                                                    x: center_x - body_w * 0.5,
                                                    y: body_top,
                                                },
                                                size: gpui_kit::Size {
                                                    width: body_w,
                                                    height: body_h,
                                                },
                                            },
                                            color,
                                        ));
                                    }

                                    // 6. 绘制均线 Path 叠加（MA5 / MA10 / MA20 / MA50）
                                    if let Some(snap) = &indicators {
                                        let draw_ma = |series: &[Option<f64>],
                                                       color: Hsla,
                                                       window: &mut gpui_kit::Window| {
                                            let mut builder = PathBuilder::stroke(px(1.4));
                                            let mut started = false;
                                            for i in 0..count {
                                                let src_idx = slice_offset + i;
                                                if let Some(Some(val)) = series.get(src_idx) {
                                                    let pt = Point {
                                                        x: chart_left + slot_w * (i as f32 + 0.5),
                                                        y: price_to_y(*val),
                                                    };
                                                    if !started {
                                                        builder.move_to(pt);
                                                        started = true;
                                                    } else {
                                                        builder.line_to(pt);
                                                    }
                                                }
                                            }
                                            if started && let Ok(path) = builder.build() {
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

                                    // 7. 悬停十字光标 + 焦点圆点
                                    if let Some(idx) = hovered_idx
                                        && idx < count
                                    {
                                        let cx_px = chart_left + slot_w * (idx as f32 + 0.5);
                                        window.paint_quad(fill(
                                            Bounds {
                                                origin: Point {
                                                    x: cx_px,
                                                    y: price_top,
                                                },
                                                size: gpui_kit::Size {
                                                    width: px(1.0),
                                                    height: price_h,
                                                },
                                            },
                                            crosshair_color,
                                        ));

                                        let close_y = candles
                                            .get(idx)
                                            .and_then(|c| c.close.to_f64())
                                            .map(price_to_y);
                                        let hy = hover_pos
                                            .map(|hp| hp.y)
                                            .filter(|y| {
                                                *y >= price_top && *y <= price_top + price_h
                                            })
                                            .or(close_y);

                                        if let Some(y_line) = hy {
                                            window.paint_quad(fill(
                                                Bounds {
                                                    origin: Point {
                                                        x: chart_left,
                                                        y: y_line,
                                                    },
                                                    size: gpui_kit::Size {
                                                        width: total_w,
                                                        height: px(1.0),
                                                    },
                                                },
                                                crosshair_color,
                                            ));
                                        }

                                        if let Some(cy) = close_y {
                                            window.paint_quad(fill(
                                                Bounds {
                                                    origin: Point {
                                                        x: cx_px - px(3.5),
                                                        y: cy - px(3.5),
                                                    },
                                                    size: gpui_kit::Size {
                                                        width: px(7.0),
                                                        height: px(7.0),
                                                    },
                                                },
                                                focus_dot_color,
                                            ));
                                        }
                                    }
                                },
                            )
                            .size_full(),
                        )
                        .when_some(high_marker, |el, (x_frac, y_frac, txt)| {
                            el.child(
                                div()
                                    .absolute()
                                    .left(relative(x_frac))
                                    .top(relative(y_frac))
                                    .px_1()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .text_color(gain_color)
                                    .child(format!("高 {txt}")),
                            )
                        })
                        .when_some(low_marker, |el, (x_frac, y_frac, txt)| {
                            el.child(
                                div()
                                    .absolute()
                                    .left(relative(x_frac))
                                    .top(relative(y_frac))
                                    .px_1()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .text_color(loss_color)
                                    .child(format!("低 {txt}")),
                            )
                        }),
                )
                .child(
                    // 右侧价格刻度尺 + 最新收盘实心标签 + 悬停动态价格标签
                    div()
                        .relative()
                        .w(px(KLINE_RIGHT_AXIS_W))
                        .h_full()
                        .bg(theme::bg_sidebar())
                        .border_l_1()
                        .border_color(theme::border_subtle())
                        .py(px(10.0))
                        .px_1p5()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .children(price_ticks.into_iter().map(|tick| {
                            div()
                                .text_xs()
                                .font_family(theme::mono_font())
                                .text_right()
                                .whitespace_nowrap()
                                .text_color(theme::text_muted())
                                .child(tick)
                        }))
                        .when(latest_close.is_some(), |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .left_1()
                                    .right_1()
                                    .top(relative(latest_y_frac))
                                    .px_1()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .bg(if latest_is_gain {
                                        gain_fill_bg
                                    } else {
                                        loss_fill_bg
                                    })
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .font_weight(FontWeight::BOLD)
                                    .text_right()
                                    .text_color(if latest_is_gain {
                                        gain_fill_fg
                                    } else {
                                        loss_fill_fg
                                    })
                                    .child(latest_price_str),
                            )
                        })
                        .when_some(hover_y_badge, |el, (frac, txt)| {
                            el.child(
                                div()
                                    .absolute()
                                    .left_1()
                                    .right_1()
                                    .top(relative(frac))
                                    .px_1()
                                    .py(px(1.0))
                                    .rounded_sm()
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_focus())
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .text_right()
                                    .text_color(theme::text_primary())
                                    .child(txt),
                            )
                        }),
                ),
        )
        .child(sub_chart_el)
        .child(
            // 底部日期参考轴
            div()
                .h(px(24.0))
                .pl(px(KLINE_PAD_X))
                .pr(px(KLINE_RIGHT_AXIS_W + KLINE_PAD_X))
                .bg(theme::bg_sidebar())
                .border_t_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .font_family(theme::mono_font())
                .text_color(theme::text_muted())
                .children(axis_dates.into_iter().map(|d| div().child(d)))
                .when_some(hover_date_label, |row, lbl| {
                    row.child(
                        div()
                            .px_1p5()
                            .py(px(1.0))
                            .rounded_sm()
                            .bg(theme::accent_bg())
                            .border_1()
                            .border_color(theme::border_focus())
                            .text_color(theme::accent_text())
                            .child(lbl),
                    )
                }),
        )
}
