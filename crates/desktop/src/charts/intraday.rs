use std::sync::{Arc, Mutex};

use gpui_kit::{
    Bounds, FontWeight, Hsla, IntoElement, ParentElement, PathBuilder, Pixels, Point, Styled,
    canvas, div, fill,
    prelude::FluentBuilder as _,
    px, relative,
};
use rust_decimal::prelude::ToPrimitive;

use folio_finance::{Candle, calculate_technical_indicators};

use crate::charts::sub_chart::{
    SubChartIndicator, SubChartProps, SubIndicatorSelectCallback, render_sub_chart_section,
};
use crate::theme;

const INTRADAY_AXIS_W: f32 = 64.0;
const INTRADAY_PAD_X: f32 = 8.0;

pub struct IntradayChartProps {
    pub currency_symbol: &'static str,
    pub points: Vec<Candle>,
    pub prev_close: f64,
    pub is_five_day: bool,
    pub hover_pos: Option<Point<Pixels>>,
    pub hovered_idx: Option<usize>,
    pub plot_bounds_out: Arc<Mutex<Option<Bounds<Pixels>>>>,
    pub sub_indicator: SubChartIndicator,
    pub on_select_sub_indicator: SubIndicatorSelectCallback,
}

/// 按交易日分段计算分时累计均价线（VWAP；若无成交量则回退到算术均值）。
pub fn compute_intraday_vwap(points: &[Candle]) -> Vec<f64> {
    let mut out = Vec::with_capacity(points.len());
    let mut cur_day = "";
    let mut sum_pv = 0.0_f64;
    let mut sum_v = 0.0_f64;
    let mut sum_p = 0.0_f64;
    let mut cnt = 0usize;

    for c in points {
        let day = c.date.get(..10).unwrap_or(c.date.as_str());
        if day != cur_day {
            cur_day = day;
            sum_pv = 0.0;
            sum_v = 0.0;
            sum_p = 0.0;
            cnt = 0;
        }
        let price = c.close.to_f64().unwrap_or(0.0);
        let vol = (c.volume.max(0)) as f64;
        sum_pv += price * vol;
        sum_v += vol;
        sum_p += price;
        cnt += 1;

        let vwap = if sum_v > 0.0 {
            sum_pv / sum_v
        } else {
            sum_p / cnt.max(1) as f64
        };
        out.push(vwap);
    }
    out
}

/// 专业分时 / 五日交互式行情画布：
/// - 左价格轴 + 主图区 + 右涨跌幅轴严格对齐；
/// - 昨收为绝对中轴，支持面积阴影、分时主线、暖金 VWAP 均价线、实心最新价标签与浮动十字价签；
/// - 下方独立可切换副图（成交量 / MACDFS(12,26,9) / RSI / KDJ），与主图列像素 100% 对齐。
pub fn render_intraday_canvas(props: IntradayChartProps) -> impl IntoElement {
    let IntradayChartProps {
        currency_symbol,
        points,
        prev_close,
        is_five_day,
        hover_pos,
        hovered_idx,
        plot_bounds_out,
        sub_indicator,
        on_select_sub_indicator,
    } = props;

    let n = points.len();
    let base_close = if prev_close > 0.0 {
        prev_close
    } else {
        points
            .first()
            .and_then(|c| c.open.to_f64().or_else(|| c.close.to_f64()))
            .filter(|&v| v > 0.0)
            .unwrap_or(100.0)
    };

    let vwap_series = compute_intraday_vwap(&points);
    let intraday_indicators = (!points.is_empty())
        .then(|| calculate_technical_indicators("INTRADAY", &points));

    let (top_p, bot_p, max_pct_dev) = if points.is_empty() {
        let dev = base_close * 0.02;
        (base_close + dev, (base_close - dev).max(0.01), 2.0)
    } else {
        let mut max_dev = base_close * 0.004;
        for (idx, c) in points.iter().enumerate() {
            let p = c.close.to_f64().unwrap_or(base_close);
            max_dev = max_dev.max((p - base_close).abs());
            if let Some(&vw) = vwap_series.get(idx) {
                max_dev = max_dev.max((vw - base_close).abs());
            }
        }
        let padded_dev = max_dev * 1.08;
        let top = base_close + padded_dev;
        let bot = (base_close - padded_dev).max(0.01);
        let pct = (padded_dev / base_close * 100.0).max(0.01);
        (top, bot, pct)
    };
    let span_p = (top_p - bot_p).max(0.0001);

    // 计算交易日切换分割索引与底部时间标签
    let mut day_boundaries: Vec<usize> = Vec::new();
    let mut day_labels: Vec<String> = Vec::new();
    let mut last_day: Option<&str> = None;
    for (idx, c) in points.iter().enumerate() {
        let d = c.date.get(..10).unwrap_or(c.date.as_str());
        if last_day != Some(d) {
            if idx > 0 {
                day_boundaries.push(idx);
            }
            let short_day = if d.len() >= 10 { &d[5..10] } else { d };
            day_labels.push(short_day.to_string());
            last_day = Some(d);
        }
    }

    let vertical_lines_frac: Vec<f32> = if is_five_day && n > 0 {
        day_boundaries
            .iter()
            .map(|&idx| (idx as f32) / (n as f32))
            .collect()
    } else {
        vec![0.25, 0.50, 0.75]
    };

    let fmt_hm = |c: &Candle| -> String {
        if c.date.len() >= 16 {
            c.date[11..16].to_string()
        } else {
            c.date.clone()
        }
    };

    let time_labels: Vec<String> = if points.is_empty() {
        vec!["09:30".into(), "11:30".into(), "15:00".into()]
    } else if is_five_day {
        if day_labels.is_empty() {
            vec!["--".into()]
        } else {
            day_labels
        }
    } else if n >= 5 {
        vec![0, n / 4, n / 2, (n * 3) / 4, n - 1]
            .into_iter()
            .map(|i| fmt_hm(&points[i]))
            .collect()
    } else {
        vec![
            points.first().map(fmt_hm).unwrap_or_default(),
            points.last().map(fmt_hm).unwrap_or_default(),
        ]
    };

    let hover_time_label = hovered_idx
        .and_then(|idx| points.get(idx))
        .map(|c| {
            if is_five_day && c.date.len() >= 16 {
                c.date[5..16].to_string()
            } else {
                fmt_hm(c)
            }
        });

    let latest_pt = points.last();
    let latest_close = latest_pt
        .and_then(|c| c.close.to_f64())
        .unwrap_or(base_close);
    let latest_is_gain = latest_close >= base_close;
    let latest_pct = if base_close > 0.0 {
        (latest_close - base_close) / base_close * 100.0
    } else {
        0.0
    };
    let latest_y_frac = ((top_p - latest_close) / span_p).clamp(0.04, 0.88) as f32;

    // 悬停时的十字光标价签（显示在左侧价格轴对应高度）
    let hover_y_badge: Option<(f32, String)> = hovered_idx.and_then(|_| {
        let hp = hover_pos?;
        let bounds = plot_bounds_out.lock().ok().and_then(|g| *g)?;
        if bounds.size.height <= px(10.0) {
            return None;
        }
        let frac = ((hp.y - bounds.origin.y) / bounds.size.height).clamp(0.0, 1.0);
        let price_at_y = top_p - span_p * (frac as f64);
        Some((
            frac.clamp(0.03, 0.88),
            format!("{currency_symbol}{price_at_y:.2}"),
        ))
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
    let line_color = theme::text_primary();
    let vwap_color = theme::ma_sma5();
    let focus_dot_color = theme::accent_primary();

    let mut area_fill_color: Hsla = theme::accent_primary();
    area_fill_color.a = if theme::is_dark() { 0.14 } else { 0.12 };

    let sub_chart_el = render_sub_chart_section(
        SubChartProps {
            candles: &points,
            indicators: intraday_indicators.as_ref(),
            slice_offset: 0,
            is_intraday: true,
            prev_close: base_close,
            active_indicator: sub_indicator,
            hovered_idx,
            left_axis_width: px(INTRADAY_AXIS_W),
            right_axis_width: px(INTRADAY_AXIS_W),
            pad_x: px(INTRADAY_PAD_X),
            vertical_lines_frac: vertical_lines_frac.clone(),
        },
        on_select_sub_indicator,
    );

    let v_lines_paint = vertical_lines_frac;
    let vwap_paint = vwap_series;
    let plot_bounds_canvas = Arc::clone(&plot_bounds_out);

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme::bg_root())
        .overflow_hidden()
        .cursor_crosshair()
        .child(
            // 主图行：左价格轴 + 主画布 + 右涨跌幅轴
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .child(
                    // 左侧价格刻度（顶高价 / 中昨收 / 底低价 + 悬停价签）
                    div()
                        .relative()
                        .w(px(INTRADAY_AXIS_W))
                        .h_full()
                        .bg(theme::bg_sidebar())
                        .border_r_1()
                        .border_color(theme::border_subtle())
                        .py(px(10.0))
                        .px_1p5()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_right()
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_color(gain_color)
                                .child(format!("{currency_symbol}{top_p:.2}")),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_color(theme::text_secondary())
                                .child(format!("{currency_symbol}{base_close:.2}")),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_color(loss_color)
                                .child(format!("{currency_symbol}{bot_p:.2}")),
                        )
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
                )
                .child(
                    div().flex_1().min_w_0().h_full().child(
                        canvas(
                            move |bounds, _, _| {
                                let pad_x = px(INTRADAY_PAD_X);
                                let pad_top = px(10.0);
                                let pad_bottom = px(10.0);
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
                                (bounds, points, vwap_paint)
                            },
                            move |bounds: Bounds<Pixels>,
                                  (_, points, vwap_series): (
                                Bounds<Pixels>,
                                Vec<Candle>,
                                Vec<f64>,
                            ),
                                  window,
                                  _cx| {
                                if points.is_empty()
                                    || bounds.size.width <= px(20.0)
                                    || bounds.size.height <= px(24.0)
                                {
                                    return;
                                }

                                let pad_x = px(INTRADAY_PAD_X);
                                let pad_top = px(10.0);
                                let pad_bottom = px(10.0);
                                let chart_left = bounds.origin.x + pad_x;
                                let chart_right = bounds.origin.x + bounds.size.width - pad_x;
                                let total_w = (chart_right - chart_left).max(px(10.0));
                                let price_top = bounds.origin.y + pad_top;
                                let price_h =
                                    (bounds.size.height - pad_top - pad_bottom).max(px(20.0));

                                let count = points.len();
                                let slot_w = total_w / count as f32;
                                let x_at = |idx: usize| -> Pixels {
                                    if count == 1 {
                                        chart_left + total_w * 0.5
                                    } else {
                                        chart_left + slot_w * (idx as f32 + 0.5)
                                    }
                                };
                                let price_to_y = |p: f64| -> Pixels {
                                    let ratio = ((top_p - p) / span_p).clamp(0.0, 1.0) as f32;
                                    price_top + price_h * ratio
                                };

                                // 1. 横向网格线与昨收中轴虚线
                                for i in 0..=4 {
                                    let y = price_top + price_h * (i as f32 / 4.0);
                                    if i == 2 {
                                        let dash_w = px(5.0);
                                        let dash_gap = px(4.0);
                                        let mut x_cur = chart_left;
                                        while x_cur < chart_right {
                                            let seg_w = (chart_right - x_cur).min(dash_w);
                                            window.paint_quad(fill(
                                                Bounds {
                                                    origin: Point { x: x_cur, y },
                                                    size: gpui_kit::Size {
                                                        width: seg_w,
                                                        height: px(1.0),
                                                    },
                                                },
                                                ref_line_color,
                                            ));
                                            x_cur += dash_w + dash_gap;
                                        }
                                    } else {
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
                                }

                                // 2. 竖向时间/交易日分割线
                                for frac in &v_lines_paint {
                                    let vx = chart_left + total_w * *frac;
                                    window.paint_quad(fill(
                                        Bounds {
                                            origin: Point {
                                                x: vx,
                                                y: price_top,
                                            },
                                            size: gpui_kit::Size {
                                                width: px(1.0),
                                                height: price_h,
                                            },
                                        },
                                        grid_color,
                                    ));
                                }

                                // 3. 悬停列背景带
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
                                                width: slot_w.max(px(3.0)),
                                                height: price_h,
                                            },
                                        },
                                        hover_band_color,
                                    ));
                                }

                                // 4. 分时面积阴影 + 分时主线 + 暖金均价线
                                if count >= 2 {
                                    let baseline_y = price_top + price_h;
                                    let mut area = PathBuilder::fill();
                                    let first_x = x_at(0);
                                    let last_x = x_at(count - 1);
                                    area.move_to(Point {
                                        x: first_x,
                                        y: baseline_y,
                                    });
                                    for (i, c) in points.iter().enumerate() {
                                        let p = c.close.to_f64().unwrap_or(base_close);
                                        area.line_to(Point {
                                            x: x_at(i),
                                            y: price_to_y(p),
                                        });
                                    }
                                    area.line_to(Point {
                                        x: last_x,
                                        y: baseline_y,
                                    });
                                    area.close();
                                    if let Ok(path) = area.build() {
                                        window.paint_path(path, area_fill_color);
                                    }

                                    let mut vwap_path = PathBuilder::stroke(px(1.3));
                                    let mut price_path = PathBuilder::stroke(px(1.6));
                                    for (i, c) in points.iter().enumerate() {
                                        let px_x = x_at(i);
                                        let p = c.close.to_f64().unwrap_or(base_close);
                                        let py_p = price_to_y(p);
                                        let vw = vwap_series.get(i).copied().unwrap_or(p);
                                        let py_vw = price_to_y(vw);
                                        if i == 0 {
                                            price_path.move_to(Point { x: px_x, y: py_p });
                                            vwap_path.move_to(Point { x: px_x, y: py_vw });
                                        } else {
                                            price_path.line_to(Point { x: px_x, y: py_p });
                                            vwap_path.line_to(Point { x: px_x, y: py_vw });
                                        }
                                    }
                                    if let Ok(path) = vwap_path.build() {
                                        window.paint_path(path, vwap_color);
                                    }
                                    if let Ok(path) = price_path.build() {
                                        window.paint_path(path, line_color);
                                    }
                                }

                                // 5. 悬停十字光标与焦点圆点
                                if let Some(idx) = hovered_idx
                                    && idx < count
                                {
                                    let cx_px = x_at(idx);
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

                                    let close_y = points[idx]
                                        .close
                                        .to_f64()
                                        .map(price_to_y)
                                        .unwrap_or(price_top + price_h * 0.5);
                                    let hy = hover_pos
                                        .map(|hp| hp.y)
                                        .filter(|y| *y >= price_top && *y <= price_top + price_h)
                                        .unwrap_or(close_y);

                                    window.paint_quad(fill(
                                        Bounds {
                                            origin: Point {
                                                x: chart_left,
                                                y: hy,
                                            },
                                            size: gpui_kit::Size {
                                                width: total_w,
                                                height: px(1.0),
                                            },
                                        },
                                        crosshair_color,
                                    ));

                                    window.paint_quad(fill(
                                        Bounds {
                                            origin: Point {
                                                x: cx_px - px(3.5),
                                                y: close_y - px(3.5),
                                            },
                                            size: gpui_kit::Size {
                                                width: px(7.0),
                                                height: px(7.0),
                                            },
                                        },
                                        focus_dot_color,
                                    ));
                                }
                            },
                        )
                        .size_full(),
                    ),
                )
                .child(
                    // 右侧涨跌幅刻度与最新价动态定位徽章
                    div()
                        .relative()
                        .w(px(INTRADAY_AXIS_W))
                        .h_full()
                        .bg(theme::bg_sidebar())
                        .border_l_1()
                        .border_color(theme::border_subtle())
                        .py(px(10.0))
                        .px_1p5()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_right()
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_color(gain_color)
                                .child(format!("+{max_pct_dev:.2}%")),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_color(theme::text_secondary())
                                .child("0.00%"),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_color(loss_color)
                                .child(format!("-{max_pct_dev:.2}%")),
                        )
                        .when(n > 0, |el| {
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
                                    .child(format!("{latest_pct:+.2}%")),
                            )
                        }),
                ),
        )
        .child(sub_chart_el)
        .child(
            // 底部时间 / 交易日轴
            div()
                .h(px(24.0))
                .pl(px(INTRADAY_AXIS_W + INTRADAY_PAD_X))
                .pr(px(INTRADAY_AXIS_W + INTRADAY_PAD_X))
                .bg(theme::bg_sidebar())
                .border_t_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .font_family(theme::mono_font())
                .text_color(theme::text_muted())
                .children(time_labels.into_iter().map(|lbl| div().child(lbl)))
                .when_some(hover_time_label, |row, lbl| {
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
