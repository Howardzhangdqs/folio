use std::rc::Rc;

use gpui_kit::{
    App, Bounds, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, PathBuilder,
    Pixels, Point, StatefulInteractiveElement, Styled, canvas, div, fill,
    prelude::FluentBuilder as _, px,
};
use rust_decimal::prelude::ToPrimitive;

use folio_finance::{Candle, TechnicalIndicatorsSnapshot, sma};

use crate::theme;

pub type SubIndicatorSelectCallback = Rc<dyn Fn(SubChartIndicator, &mut App)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubChartIndicator {
    Volume,
    Macd,
    Rsi,
    Kdj,
}

impl SubChartIndicator {
    pub const ALL: [Self; 4] = [Self::Volume, Self::Macd, Self::Rsi, Self::Kdj];

    pub fn label(self) -> &'static str {
        match self {
            Self::Volume => "成交量",
            Self::Macd => "MACD",
            Self::Rsi => "RSI",
            Self::Kdj => "KDJ",
        }
    }
}

pub struct SubChartProps<'a> {
    pub candles: &'a [Candle],
    pub indicators: Option<&'a TechnicalIndicatorsSnapshot>,
    pub slice_offset: usize,
    pub is_intraday: bool,
    pub prev_close: f64,
    pub active_indicator: SubChartIndicator,
    pub hovered_idx: Option<usize>,
    pub left_axis_width: Pixels,
    pub right_axis_width: Pixels,
    pub pad_x: Pixels,
    pub vertical_lines_frac: Vec<f32>,
}

fn format_compact_vol(v: f64) -> String {
    if v >= 1e8 {
        format!("{:.2}亿", v / 1e8)
    } else if v >= 1e4 {
        format!("{:.1}万", v / 1e4)
    } else {
        format!("{:.0}", v)
    }
}

fn slice_series(
    series: Option<&Vec<Option<f64>>>,
    offset: usize,
    count: usize,
) -> Vec<Option<f64>> {
    let mut out = vec![None; count];
    let Some(src) = series else {
        return out;
    };
    for (i, dst) in out.iter_mut().enumerate() {
        *dst = src.get(offset + i).copied().flatten();
    }
    out
}

fn paint_line_series(
    series: &[Option<f64>],
    color: Hsla,
    stroke_px: f32,
    x_at: &impl Fn(usize) -> Pixels,
    val_to_y: &impl Fn(f64) -> Pixels,
    window: &mut gpui_kit::Window,
) {
    let mut builder = PathBuilder::stroke(px(stroke_px));
    let mut started = false;
    for (i, val_opt) in series.iter().enumerate() {
        if let Some(v) = val_opt {
            let pt = Point {
                x: x_at(i),
                y: val_to_y(*v),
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
}

pub fn render_sub_chart_section(
    props: SubChartProps<'_>,
    on_select: SubIndicatorSelectCallback,
) -> impl IntoElement + use<> {
    let count = props.candles.len();
    let focus_idx = props
        .hovered_idx
        .filter(|&i| i < count)
        .or_else(|| count.checked_sub(1));

    let vols: Vec<f64> = props
        .candles
        .iter()
        .map(|c| c.volume.max(0) as f64)
        .collect();
    let mavol5 = sma(&vols, 5);
    let mavol10 = sma(&vols, 10);

    let mut vol_up_flags = Vec::with_capacity(count);
    if props.is_intraday {
        let mut prev_p = if props.prev_close > 0.0 {
            props.prev_close
        } else {
            props
                .candles
                .first()
                .and_then(|c| c.open.to_f64().or_else(|| c.close.to_f64()))
                .unwrap_or(0.0)
        };
        for c in props.candles {
            let p = c.close.to_f64().unwrap_or(prev_p);
            vol_up_flags.push(p >= prev_p);
            prev_p = p;
        }
    } else {
        for c in props.candles {
            vol_up_flags.push(c.close >= c.open);
        }
    }

    let macd_diff = slice_series(
        props.indicators.map(|s| &s.macd_line),
        props.slice_offset,
        count,
    );
    let macd_dea = slice_series(
        props.indicators.map(|s| &s.macd_signal),
        props.slice_offset,
        count,
    );
    let macd_hist = slice_series(
        props.indicators.map(|s| &s.macd_histogram),
        props.slice_offset,
        count,
    );
    let rsi_series = slice_series(
        props.indicators.map(|s| &s.rsi_14),
        props.slice_offset,
        count,
    );
    let kdj_k = slice_series(
        props.indicators.map(|s| &s.kdj_k),
        props.slice_offset,
        count,
    );
    let kdj_d = slice_series(
        props.indicators.map(|s| &s.kdj_d),
        props.slice_offset,
        count,
    );
    let kdj_j = slice_series(
        props.indicators.map(|s| &s.kdj_j),
        props.slice_offset,
        count,
    );

    let gain_color = theme::gain_color();
    let loss_color = theme::loss_color();
    let gain_bg_color = theme::gain_bg();
    let loss_bg_color = theme::loss_bg();
    let primary_text = theme::text_primary();
    let muted_text = theme::text_muted();
    let ma5_color = theme::ma_sma5();
    let ma10_color = theme::ma_sma10();
    let ma20_color = theme::ma_sma20();
    let grid_color = theme::chart_grid();
    let ref_line_color = theme::chart_ref_line();
    let hover_band_color = theme::chart_hover_band();
    let crosshair_color = theme::chart_crosshair();

    // 1. 计算各副图 Y 轴刻度与顶栏彩色指标读数
    let (axis_top, axis_mid, axis_bot, max_vol, max_macd_abs, kd_min, kd_max) =
        match props.active_indicator {
            SubChartIndicator::Volume => {
                let max_v = vols.iter().copied().fold(1.0_f64, f64::max);
                (
                    format_compact_vol(max_v),
                    format_compact_vol(max_v * 0.5),
                    "0".to_string(),
                    max_v,
                    1.0,
                    0.0,
                    100.0,
                )
            }
            SubChartIndicator::Macd => {
                let mut abs_max = 0.01_f64;
                for v in macd_diff
                    .iter()
                    .chain(macd_dea.iter())
                    .chain(macd_hist.iter())
                    .flatten()
                {
                    abs_max = abs_max.max(v.abs());
                }
                abs_max *= 1.12;
                (
                    format!("+{abs_max:.3}"),
                    "0.000".to_string(),
                    format!("-{abs_max:.3}"),
                    1.0,
                    abs_max,
                    0.0,
                    100.0,
                )
            }
            SubChartIndicator::Rsi => (
                "70".to_string(),
                "50".to_string(),
                "30".to_string(),
                1.0,
                1.0,
                0.0,
                100.0,
            ),
            SubChartIndicator::Kdj => {
                let mut lo = 0.0_f64;
                let mut hi = 100.0_f64;
                for v in kdj_k
                    .iter()
                    .chain(kdj_d.iter())
                    .chain(kdj_j.iter())
                    .flatten()
                {
                    lo = lo.min(*v);
                    hi = hi.max(*v);
                }
                (
                    "80".to_string(),
                    "50".to_string(),
                    "20".to_string(),
                    1.0,
                    1.0,
                    lo.min(0.0),
                    hi.max(100.0),
                )
            }
        };

    let readout_row = match props.active_indicator {
        SubChartIndicator::Volume => {
            let v_str = focus_idx
                .and_then(|i| vols.get(i))
                .map(|v| format_compact_vol(*v))
                .unwrap_or_else(|| theme::EMPTY_VALUE.to_string());
            let m5_str = focus_idx
                .and_then(|i| mavol5.get(i).copied().flatten())
                .map(format_compact_vol)
                .unwrap_or_else(|| theme::EMPTY_VALUE.to_string());
            let m10_str = focus_idx
                .and_then(|i| mavol10.get(i).copied().flatten())
                .map(format_compact_vol)
                .unwrap_or_else(|| theme::EMPTY_VALUE.to_string());
            div()
                .flex()
                .items_center()
                .gap_2()
                .whitespace_nowrap()
                .text_xs()
                .font_family(theme::mono_font())
                .child(div().text_color(primary_text).child(format!("量:{v_str}")))
                .child(div().text_color(ma5_color).child(format!("M5:{m5_str}")))
                .child(div().text_color(ma10_color).child(format!("M10:{m10_str}")))
        }
        SubChartIndicator::Macd => {
            let tag = if props.is_intraday { "MACDFS" } else { "MACD" };
            let d = focus_idx.and_then(|i| macd_diff.get(i).copied().flatten());
            let e = focus_idx.and_then(|i| macd_dea.get(i).copied().flatten());
            let h = focus_idx.and_then(|i| macd_hist.get(i).copied().flatten());
            let h_color = if h.unwrap_or(0.0) >= 0.0 {
                gain_color
            } else {
                loss_color
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                .whitespace_nowrap()
                .text_xs()
                .font_family(theme::mono_font())
                .child(div().text_color(muted_text).child(tag))
                .child(
                    div()
                        .text_color(primary_text)
                        .child(format!("DIFF:{}", fmt_opt(d, 3, true))),
                )
                .child(
                    div()
                        .text_color(ma5_color)
                        .child(format!("DEA:{}", fmt_opt(e, 3, true))),
                )
                .child(
                    div()
                        .text_color(h_color)
                        .child(format!("柱:{}", fmt_opt(h, 3, true))),
                )
        }
        SubChartIndicator::Rsi => {
            let r = focus_idx.and_then(|i| rsi_series.get(i).copied().flatten());
            let (status, st_color) = match r {
                Some(v) if v >= 70.0 => ("超买区间", gain_color),
                Some(v) if v <= 30.0 => ("超卖区间", loss_color),
                Some(_) => ("中性震荡", muted_text),
                None => ("样本不足", muted_text),
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                .whitespace_nowrap()
                .text_xs()
                .font_family(theme::mono_font())
                .child(
                    div()
                        .text_color(ma20_color)
                        .child(format!("RSI(14):{}", fmt_opt(r, 1, false))),
                )
                .child(div().text_color(st_color).child(status))
        }
        SubChartIndicator::Kdj => {
            let k = focus_idx.and_then(|i| kdj_k.get(i).copied().flatten());
            let d = focus_idx.and_then(|i| kdj_d.get(i).copied().flatten());
            let j = focus_idx.and_then(|i| kdj_j.get(i).copied().flatten());
            div()
                .flex()
                .items_center()
                .gap_2()
                .whitespace_nowrap()
                .text_xs()
                .font_family(theme::mono_font())
                .child(div().text_color(muted_text).child("KDJ"))
                .child(
                    div()
                        .text_color(primary_text)
                        .child(format!("K:{}", fmt_opt(k, 1, false))),
                )
                .child(
                    div()
                        .text_color(ma5_color)
                        .child(format!("D:{}", fmt_opt(d, 1, false))),
                )
                .child(
                    div()
                        .text_color(ma10_color)
                        .child(format!("J:{}", fmt_opt(j, 1, false))),
                )
        }
    };

    // 2. 副图顶部切换条
    let mut switch_pills = div().flex().items_center().gap_1();
    for (idx, ind) in SubChartIndicator::ALL.into_iter().enumerate() {
        let active = props.active_indicator == ind;
        let cb = Rc::clone(&on_select);
        switch_pills = switch_pills.child(
            div()
                .id(("subchart-ind", idx))
                .px_1p5()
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
                    theme::bg_sidebar()
                })
                .border_1()
                .border_color(if active {
                    theme::border_focus()
                } else {
                    theme::border_subtle()
                })
                .text_color(if active {
                    theme::accent_text()
                } else {
                    theme::text_secondary()
                })
                .hover(|s| s.bg(theme::bg_hover()))
                .active(|s| s.bg(theme::bg_active_tab()))
                .on_click(move |_, _, cx| cb(ind, cx))
                .child(ind.label()),
        );
    }

    let top_bar = div()
        .h(px(28.0))
        .px_2p5()
        .bg(theme::bg_sidebar())
        .border_t_1()
        .border_b_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(switch_pills)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .justify_start()
                .child(readout_row),
        );

    let active_ind = props.active_indicator;
    let hovered_idx = props.hovered_idx;
    let pad_x = props.pad_x;
    let is_intraday = props.is_intraday;
    let vertical_lines_frac = props.vertical_lines_frac;

    let canvas_el = canvas(
        move |bounds, _, _| bounds,
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            if count == 0 || bounds.size.width <= px(20.0) || bounds.size.height <= px(20.0) {
                return;
            }
            let chart_left = bounds.origin.x + pad_x;
            let chart_right = bounds.origin.x + bounds.size.width - pad_x;
            let total_w = (chart_right - chart_left).max(px(10.0));
            let pad_y = px(8.0);
            let plot_top = bounds.origin.y + pad_y;
            let plot_h = (bounds.size.height - pad_y * 2.0).max(px(12.0));
            let slot_w = total_w / count as f32;

            let x_at = |idx: usize| -> Pixels {
                if is_intraday && count == 1 {
                    chart_left + total_w * 0.5
                } else {
                    chart_left + slot_w * (idx as f32 + 0.5)
                }
            };

            // 垂直分割线（与主图对齐）
            for frac in &vertical_lines_frac {
                let vx = chart_left + total_w * *frac;
                window.paint_quad(fill(
                    Bounds {
                        origin: Point {
                            x: vx,
                            y: bounds.origin.y,
                        },
                        size: gpui_kit::Size {
                            width: px(1.0),
                            height: bounds.size.height,
                        },
                    },
                    grid_color,
                ));
            }

            // 悬停高亮带
            if let Some(idx) = hovered_idx
                && idx < count
            {
                let slot_left = chart_left + slot_w * (idx as f32);
                window.paint_quad(fill(
                    Bounds {
                        origin: Point {
                            x: slot_left,
                            y: bounds.origin.y,
                        },
                        size: gpui_kit::Size {
                            width: slot_w.max(px(3.0)),
                            height: bounds.size.height,
                        },
                    },
                    hover_band_color,
                ));
            }

            match active_indicator_draw_kind(active_ind) {
                DrawKind::Volume => {
                    let y_mid = plot_top + plot_h * 0.5;
                    window.paint_quad(fill(
                        Bounds {
                            origin: Point {
                                x: chart_left,
                                y: y_mid,
                            },
                            size: gpui_kit::Size {
                                width: total_w,
                                height: px(1.0),
                            },
                        },
                        grid_color,
                    ));
                    let bar_w = if is_intraday {
                        (slot_w * 0.65).clamp(px(1.5), px(8.0))
                    } else {
                        (slot_w * 0.62).clamp(px(2.0), px(14.0))
                    };
                    for i in 0..count {
                        let ratio = (vols[i] / max_vol).clamp(0.0, 1.0) as f32;
                        let bar_h = (plot_h * ratio).max(px(1.5));
                        let is_up = vol_up_flags[i];
                        let color = if hovered_idx == Some(i) || is_intraday {
                            if is_up { gain_color } else { loss_color }
                        } else if is_up {
                            gain_bg_color
                        } else {
                            loss_bg_color
                        };
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point {
                                    x: x_at(i) - bar_w * 0.5,
                                    y: plot_top + plot_h - bar_h,
                                },
                                size: gpui_kit::Size {
                                    width: bar_w,
                                    height: bar_h,
                                },
                            },
                            color,
                        ));
                    }
                    let v_to_y = |v: f64| -> Pixels {
                        let ratio = (v / max_vol).clamp(0.0, 1.0) as f32;
                        plot_top + plot_h * (1.0 - ratio)
                    };
                    paint_line_series(&mavol5, ma5_color, 1.2, &x_at, &v_to_y, window);
                    paint_line_series(&mavol10, ma10_color, 1.2, &x_at, &v_to_y, window);
                }
                DrawKind::Macd => {
                    let y_zero = plot_top + plot_h * 0.5;
                    paint_dashed_h_line(chart_left, chart_right, y_zero, ref_line_color, window);
                    let bar_w = (slot_w * 0.52).clamp(px(1.5), px(10.0));
                    for (i, h_opt) in macd_hist.iter().enumerate() {
                        if let Some(hv) = h_opt {
                            let h_px =
                                ((hv.abs() / max_macd_abs).clamp(0.0, 1.0) as f32) * (plot_h * 0.5);
                            let h_px = h_px.max(px(1.0));
                            let (top_y, color) = if *hv >= 0.0 {
                                (y_zero - h_px, gain_color)
                            } else {
                                (y_zero, loss_color)
                            };
                            window.paint_quad(fill(
                                Bounds {
                                    origin: Point {
                                        x: x_at(i) - bar_w * 0.5,
                                        y: top_y,
                                    },
                                    size: gpui_kit::Size {
                                        width: bar_w,
                                        height: h_px,
                                    },
                                },
                                color,
                            ));
                        }
                    }
                    let m_to_y = |v: f64| -> Pixels {
                        let ratio =
                            ((max_macd_abs - v) / (2.0 * max_macd_abs)).clamp(0.0, 1.0) as f32;
                        plot_top + plot_h * ratio
                    };
                    paint_line_series(&macd_diff, primary_text, 1.3, &x_at, &m_to_y, window);
                    paint_line_series(&macd_dea, ma5_color, 1.3, &x_at, &m_to_y, window);
                }
                DrawKind::Rsi => {
                    let r_to_y = |v: f64| -> Pixels {
                        let ratio = ((100.0 - v) / 100.0).clamp(0.0, 1.0) as f32;
                        plot_top + plot_h * ratio
                    };
                    for lvl in [70.0_f64, 50.0, 30.0] {
                        let y = r_to_y(lvl);
                        if (lvl - 50.0).abs() < 1.0 {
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
                        } else {
                            paint_dashed_h_line(chart_left, chart_right, y, ref_line_color, window);
                        }
                    }
                    paint_line_series(&rsi_series, ma20_color, 1.5, &x_at, &r_to_y, window);
                }
                DrawKind::Kdj => {
                    let span_k = (kd_max - kd_min).max(1.0);
                    let k_to_y = |v: f64| -> Pixels {
                        let ratio = ((kd_max - v) / span_k).clamp(0.0, 1.0) as f32;
                        plot_top + plot_h * ratio
                    };
                    for lvl in [80.0_f64, 50.0, 20.0] {
                        let y = k_to_y(lvl);
                        if (lvl - 50.0).abs() < 1.0 {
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
                        } else {
                            paint_dashed_h_line(chart_left, chart_right, y, ref_line_color, window);
                        }
                    }
                    paint_line_series(&kdj_k, primary_text, 1.3, &x_at, &k_to_y, window);
                    paint_line_series(&kdj_d, ma5_color, 1.3, &x_at, &k_to_y, window);
                    paint_line_series(&kdj_j, ma10_color, 1.3, &x_at, &k_to_y, window);
                }
            }

            // 十字光标竖线（与主图联动）
            if let Some(idx) = hovered_idx
                && idx < count
            {
                let cx_px = x_at(idx);
                window.paint_quad(fill(
                    Bounds {
                        origin: Point {
                            x: cx_px,
                            y: bounds.origin.y,
                        },
                        size: gpui_kit::Size {
                            width: px(1.0),
                            height: bounds.size.height,
                        },
                    },
                    crosshair_color,
                ));
            }
        },
    )
    .size_full();

    let mut plot_row = div()
        .h(px(104.0))
        .w_full()
        .bg(theme::bg_root())
        .flex()
        .flex_row();

    if props.left_axis_width > px(0.0) {
        plot_row = plot_row.child(
            div()
                .w(props.left_axis_width)
                .h_full()
                .bg(theme::bg_sidebar())
                .border_r_1()
                .border_color(theme::border_subtle())
                .py_1p5()
                .px_1p5()
                .flex()
                .flex_col()
                .justify_between()
                .text_xs()
                .font_family(theme::mono_font())
                .text_right()
                .text_color(muted_text)
                .child(props.active_indicator.label())
                .child(if props.is_intraday {
                    "分时副图"
                } else {
                    "周期副图"
                }),
        );
    }

    plot_row = plot_row
        .child(div().flex_1().min_w_0().h_full().child(canvas_el))
        .when(props.right_axis_width > px(0.0), |row| {
            row.child(
                div()
                    .w(props.right_axis_width)
                    .h_full()
                    .bg(theme::bg_sidebar())
                    .border_l_1()
                    .border_color(theme::border_subtle())
                    .py_1p5()
                    .px_1p5()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .text_xs()
                    .font_family(theme::mono_font())
                    .text_right()
                    .text_color(muted_text)
                    .child(div().whitespace_nowrap().child(axis_top))
                    .child(div().whitespace_nowrap().child(axis_mid))
                    .child(div().whitespace_nowrap().child(axis_bot)),
            )
        });

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(top_bar)
        .child(plot_row)
}

#[derive(Clone, Copy)]
enum DrawKind {
    Volume,
    Macd,
    Rsi,
    Kdj,
}

fn active_indicator_draw_kind(ind: SubChartIndicator) -> DrawKind {
    match ind {
        SubChartIndicator::Volume => DrawKind::Volume,
        SubChartIndicator::Macd => DrawKind::Macd,
        SubChartIndicator::Rsi => DrawKind::Rsi,
        SubChartIndicator::Kdj => DrawKind::Kdj,
    }
}

fn paint_dashed_h_line(
    x_start: Pixels,
    x_end: Pixels,
    y: Pixels,
    color: Hsla,
    window: &mut gpui_kit::Window,
) {
    let dash_w = px(5.0);
    let dash_gap = px(4.0);
    let mut x_cur = x_start;
    while x_cur < x_end {
        let seg_w = (x_end - x_cur).min(dash_w);
        window.paint_quad(fill(
            Bounds {
                origin: Point { x: x_cur, y },
                size: gpui_kit::Size {
                    width: seg_w,
                    height: px(1.0),
                },
            },
            color,
        ));
        x_cur += dash_w + dash_gap;
    }
}

fn fmt_opt(val: Option<f64>, decimals: usize, signed: bool) -> String {
    match val {
        Some(v) if signed => format!("{v:+.prec$}", prec = decimals),
        Some(v) => format!("{v:.prec$}", prec = decimals),
        None => theme::EMPTY_VALUE.to_string(),
    }
}
