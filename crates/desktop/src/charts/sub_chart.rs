use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{
    App, Bounds, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, PathBuilder,
    Pixels, Point, StatefulInteractiveElement, Styled, canvas, div, fill,
    prelude::FluentBuilder as _, px,
};

use folio_finance::{Candle, TechnicalIndicatorsSnapshot, sma};

use crate::charts::scale::{
    CandleF64, TimeScale, measure_canvas_text, paint_axis_pill, paint_dashed_h_line,
    paint_dashed_v_line, paint_shaped_line,
};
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

pub struct SubChartProps {
    pub bars_f64: Arc<Vec<CandleF64>>,
    pub slice_range: Range<usize>,
    pub indicators: Option<Arc<TechnicalIndicatorsSnapshot>>,
    pub is_intraday: bool,
    pub prev_close: f64,
    pub active_indicator: SubChartIndicator,
    pub hovered_idx: Option<usize>,
    pub left_axis_width: Pixels,
    pub right_axis_width: Pixels,
    pub right_offset_bars: f32,
    pub vertical_grid_indices: Vec<usize>,
    pub extended_bands: Vec<(f32, f32)>,
    pub session_dividers: Vec<(f32, bool)>,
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
    props: SubChartProps,
    on_select: SubIndicatorSelectCallback,
) -> impl IntoElement + use<> {
    let start = props.slice_range.start.min(props.bars_f64.len());
    let end = props.slice_range.end.min(props.bars_f64.len()).max(start);
    let bars = &props.bars_f64[start..end];
    let count = bars.len();
    let focus_idx = props
        .hovered_idx
        .filter(|&i| i < count)
        .or_else(|| count.checked_sub(1));

    let vols: Vec<f64> = bars.iter().map(|c| c.volume.max(0) as f64).collect();
    let (mavol5, mavol10) = if props.active_indicator == SubChartIndicator::Volume {
        (sma(&vols, 5), sma(&vols, 10))
    } else {
        (Vec::new(), Vec::new())
    };

    let mut vol_up_flags =
        Vec::with_capacity(if props.active_indicator == SubChartIndicator::Volume {
            count
        } else {
            0
        });
    if props.active_indicator == SubChartIndicator::Volume {
        if props.is_intraday {
            let mut prev_p = if props.prev_close > 0.0 {
                props.prev_close
            } else {
                bars.first()
                    .map(|c| if c.open > 0.0 { c.open } else { c.close })
                    .unwrap_or(0.0)
            };
            for c in bars {
                let p = c.close;
                vol_up_flags.push(p >= prev_p);
                prev_p = p;
            }
        } else {
            for c in bars {
                vol_up_flags.push(c.close >= c.open);
            }
        }
    }

    let ind_ref = props.indicators.as_deref();
    let (macd_diff, macd_dea, macd_hist) = if props.active_indicator == SubChartIndicator::Macd {
        (
            slice_series(ind_ref.map(|s| &s.macd_line), start, count),
            slice_series(ind_ref.map(|s| &s.macd_signal), start, count),
            slice_series(ind_ref.map(|s| &s.macd_histogram), start, count),
        )
    } else {
        (Vec::new(), Vec::new(), Vec::new())
    };
    let rsi_series = if props.active_indicator == SubChartIndicator::Rsi {
        slice_series(ind_ref.map(|s| &s.rsi_14), start, count)
    } else {
        Vec::new()
    };
    let (kdj_k, kdj_d, kdj_j) = if props.active_indicator == SubChartIndicator::Kdj {
        (
            slice_series(ind_ref.map(|s| &s.kdj_k), start, count),
            slice_series(ind_ref.map(|s| &s.kdj_d), start, count),
            slice_series(ind_ref.map(|s| &s.kdj_j), start, count),
        )
    } else {
        (Vec::new(), Vec::new(), Vec::new())
    };

    let gain_color = theme::gain_color();
    let loss_color = theme::loss_color();
    let vol_gain_color = theme::volume_gain();
    let vol_loss_color = theme::volume_loss();
    let macd_gain_fading = theme::macd_gain_fading();
    let macd_loss_fading = theme::macd_loss_fading();
    let rsi_band_fill = theme::rsi_band_fill();
    let primary_text = theme::text_primary();
    let muted_text = theme::text_muted();
    let ma5_color = theme::ma_sma5();
    let ma10_color = theme::ma_sma10();
    let ma20_color = theme::ma_sma20();
    let grid_color = theme::chart_grid();
    let mut v_grid_color = grid_color;
    v_grid_color.a *= 0.55;
    let ref_line_color = theme::chart_ref_line();
    let hover_band_color = theme::chart_hover_band();
    let crosshair_color = theme::chart_crosshair();

    let (max_vol, max_macd_abs, kd_min, kd_max) = match props.active_indicator {
        SubChartIndicator::Volume => {
            let max_v = vols.iter().copied().fold(1.0_f64, f64::max) * 1.1;
            (max_v, 1.0, 0.0, 100.0)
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
            (1.0, abs_max * 1.15, 0.0, 100.0)
        }
        SubChartIndicator::Rsi => (1.0, 1.0, 0.0, 100.0),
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
            (1.0, 1.0, lo.min(0.0), hi.max(100.0))
        }
    };

    let hovered_axis_val: Option<(f32, String)> = props.hovered_idx.and_then(|idx| {
        if idx >= count {
            return None;
        }
        match props.active_indicator {
            SubChartIndicator::Volume => {
                let v = *vols.get(idx)?;
                let frac = (1.0 - (v / max_vol).clamp(0.0, 1.0)) as f32;
                Some((frac, format_compact_vol(v)))
            }
            SubChartIndicator::Macd => {
                let h = macd_hist.get(idx).copied().flatten()?;
                let frac = ((max_macd_abs - h) / (2.0 * max_macd_abs)).clamp(0.0, 1.0) as f32;
                Some((frac, format!("{h:+.2}")))
            }
            SubChartIndicator::Rsi => {
                let r = rsi_series.get(idx).copied().flatten()?;
                let frac = ((100.0 - r) / 100.0).clamp(0.0, 1.0) as f32;
                Some((frac, format!("{r:.1}")))
            }
            SubChartIndicator::Kdj => {
                let k = kdj_k.get(idx).copied().flatten()?;
                let span_k = (kd_max - kd_min).max(1.0);
                let frac = ((kd_max - k) / span_k).clamp(0.0, 1.0) as f32;
                Some((frac, format!("{k:.1}")))
            }
        }
    });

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

    let mut switch_pills = div().flex().items_center().gap_1();
    for (idx, ind) in SubChartIndicator::ALL.into_iter().enumerate() {
        let active = props.active_indicator == ind;
        let cb = Rc::clone(&on_select);
        switch_pills = switch_pills.child(
            div()
                .id(("subchart-ind", idx))
                .px_1p5()
                .py(px(1.5))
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
        .h(px(26.0))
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
    let is_intraday = props.is_intraday;
    let right_offset_bars = props.right_offset_bars;
    let vertical_grid_indices = props.vertical_grid_indices;
    let extended_bands = props.extended_bands;
    let session_dividers = props.session_dividers;
    let ext_bg_color = theme::chart_extended_session_bg();
    let session_divider_color = theme::chart_session_divider();
    let mut boundary_divider_color = ref_line_color;
    boundary_divider_color.a = 0.35;
    let time_scale = TimeScale {
        count,
        right_offset: right_offset_bars,
    };

    const SUB_PAD_Y: f32 = 8.0;

    let canvas_el = canvas(
        move |bounds, _, _| bounds,
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            if count == 0 || bounds.size.width <= px(20.0) || bounds.size.height <= px(20.0) {
                return;
            }
            let chart_left = bounds.origin.x;
            let chart_right = bounds.origin.x + bounds.size.width;
            let total_w = bounds.size.width;
            let pad_y = px(SUB_PAD_Y);
            let plot_top = bounds.origin.y + pad_y;
            let plot_h = (bounds.size.height - pad_y * 2.0).max(px(12.0));
            let slot_w = time_scale.slot_width(total_w);
            let x_at = |idx: usize| -> Pixels { time_scale.bar_center_x(idx, chart_left, total_w) };

            // Layer 1: 底纹、网格、分隔线、悬停带与柱体批量绘制
            window.paint_layer(|window| {
                for &(start_slot, end_slot) in &extended_bands {
                    let x0 = chart_left + slot_w * start_slot;
                    let x1 = chart_left + slot_w * end_slot;
                    if x1 > x0 {
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point {
                                    x: x0,
                                    y: bounds.origin.y,
                                },
                                size: gpui_kit::Size {
                                    width: x1 - x0,
                                    height: bounds.size.height,
                                },
                            },
                            ext_bg_color,
                        ));
                    }
                }

                for &g_idx in &vertical_grid_indices {
                    if g_idx > 0 && g_idx < count {
                        let vx = x_at(g_idx);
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
                            v_grid_color,
                        ));
                    }
                }

                for &(boundary_slot, is_major_break) in &session_dividers {
                    let bx = chart_left + slot_w * boundary_slot;
                    let col = if is_major_break {
                        session_divider_color
                    } else {
                        boundary_divider_color
                    };
                    paint_dashed_v_line(
                        bx,
                        bounds.origin.y,
                        bounds.origin.y + bounds.size.height,
                        px(4.0),
                        px(3.0),
                        col,
                        window,
                    );
                }

                if let Some(idx) = hovered_idx
                    && idx < count
                {
                    let cx_px = x_at(idx);
                    let slot_left = cx_px - slot_w * 0.5;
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

                match active_ind {
                    SubChartIndicator::Volume => {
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
                            (slot_w * 0.68).clamp(px(1.5), px(8.0))
                        } else {
                            (slot_w * 0.66).clamp(px(2.0), px(18.0))
                        };
                        for i in 0..count {
                            let ratio = (vols[i] / max_vol).clamp(0.0, 1.0) as f32;
                            let bar_h = (plot_h * ratio).max(px(1.5));
                            let is_up = vol_up_flags[i];
                            let color = if hovered_idx == Some(i) {
                                if is_up { gain_color } else { loss_color }
                            } else if is_up {
                                vol_gain_color
                            } else {
                                vol_loss_color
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
                    }
                    SubChartIndicator::Macd => {
                        let y_zero = plot_top + plot_h * 0.5;
                        paint_dashed_h_line(
                            chart_left,
                            chart_right,
                            y_zero,
                            px(4.0),
                            px(4.0),
                            ref_line_color,
                            window,
                        );
                        let bar_w = (slot_w * 0.56).clamp(px(1.5), px(12.0));
                        let mut prev_h: Option<f64> = None;
                        for (i, h_opt) in macd_hist.iter().enumerate() {
                            if let Some(hv) = h_opt {
                                let h_px = ((hv.abs() / max_macd_abs).clamp(0.0, 1.0) as f32)
                                    * (plot_h * 0.5);
                                let h_px = h_px.max(px(1.0));
                                let growing = prev_h.map(|p| hv.abs() >= p.abs()).unwrap_or(true);
                                let (top_y, color) = if *hv >= 0.0 {
                                    (
                                        y_zero - h_px,
                                        if growing {
                                            gain_color
                                        } else {
                                            macd_gain_fading
                                        },
                                    )
                                } else {
                                    (
                                        y_zero,
                                        if growing {
                                            loss_color
                                        } else {
                                            macd_loss_fading
                                        },
                                    )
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
                                prev_h = Some(*hv);
                            }
                        }
                    }
                    SubChartIndicator::Rsi => {
                        let r_to_y = |v: f64| -> Pixels {
                            let ratio = ((100.0 - v) / 100.0).clamp(0.0, 1.0) as f32;
                            plot_top + plot_h * ratio
                        };
                        let y70 = r_to_y(70.0);
                        let y30 = r_to_y(30.0);
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point {
                                    x: chart_left,
                                    y: y70,
                                },
                                size: gpui_kit::Size {
                                    width: total_w,
                                    height: (y30 - y70).max(px(1.0)),
                                },
                            },
                            rsi_band_fill,
                        ));
                        paint_dashed_h_line(
                            chart_left,
                            chart_right,
                            y70,
                            px(4.0),
                            px(4.0),
                            ref_line_color,
                            window,
                        );
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point {
                                    x: chart_left,
                                    y: r_to_y(50.0),
                                },
                                size: gpui_kit::Size {
                                    width: total_w,
                                    height: px(1.0),
                                },
                            },
                            grid_color,
                        ));
                        paint_dashed_h_line(
                            chart_left,
                            chart_right,
                            y30,
                            px(4.0),
                            px(4.0),
                            ref_line_color,
                            window,
                        );
                    }
                    SubChartIndicator::Kdj => {
                        let span_k = (kd_max - kd_min).max(1.0);
                        let k_to_y = |v: f64| -> Pixels {
                            let ratio = ((kd_max - v) / span_k).clamp(0.0, 1.0) as f32;
                            plot_top + plot_h * ratio
                        };
                        let y80 = k_to_y(80.0);
                        let y20 = k_to_y(20.0);
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point {
                                    x: chart_left,
                                    y: y80,
                                },
                                size: gpui_kit::Size {
                                    width: total_w,
                                    height: (y20 - y80).max(px(1.0)),
                                },
                            },
                            rsi_band_fill,
                        ));
                        paint_dashed_h_line(
                            chart_left,
                            chart_right,
                            y80,
                            px(4.0),
                            px(4.0),
                            ref_line_color,
                            window,
                        );
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point {
                                    x: chart_left,
                                    y: k_to_y(50.0),
                                },
                                size: gpui_kit::Size {
                                    width: total_w,
                                    height: px(1.0),
                                },
                            },
                            grid_color,
                        ));
                        paint_dashed_h_line(
                            chart_left,
                            chart_right,
                            y20,
                            px(4.0),
                            px(4.0),
                            ref_line_color,
                            window,
                        );
                    }
                }
            });

            // Layer 2: 指标曲线路径
            match active_ind {
                SubChartIndicator::Volume => {
                    let v_to_y = |v: f64| -> Pixels {
                        let ratio = (v / max_vol).clamp(0.0, 1.0) as f32;
                        plot_top + plot_h * (1.0 - ratio)
                    };
                    paint_line_series(&mavol5, ma5_color, 1.2, &x_at, &v_to_y, window);
                    paint_line_series(&mavol10, ma10_color, 1.2, &x_at, &v_to_y, window);
                }
                SubChartIndicator::Macd => {
                    let m_to_y = |v: f64| -> Pixels {
                        let ratio =
                            ((max_macd_abs - v) / (2.0 * max_macd_abs)).clamp(0.0, 1.0) as f32;
                        plot_top + plot_h * ratio
                    };
                    paint_line_series(&macd_diff, primary_text, 1.3, &x_at, &m_to_y, window);
                    paint_line_series(&macd_dea, ma5_color, 1.3, &x_at, &m_to_y, window);
                }
                SubChartIndicator::Rsi => {
                    let r_to_y = |v: f64| -> Pixels {
                        let ratio = ((100.0 - v) / 100.0).clamp(0.0, 1.0) as f32;
                        plot_top + plot_h * ratio
                    };
                    paint_line_series(&rsi_series, ma20_color, 1.5, &x_at, &r_to_y, window);
                }
                SubChartIndicator::Kdj => {
                    let span_k = (kd_max - kd_min).max(1.0);
                    let k_to_y = |v: f64| -> Pixels {
                        let ratio = ((kd_max - v) / span_k).clamp(0.0, 1.0) as f32;
                        plot_top + plot_h * ratio
                    };
                    paint_line_series(&kdj_k, primary_text, 1.3, &x_at, &k_to_y, window);
                    paint_line_series(&kdj_d, ma5_color, 1.3, &x_at, &k_to_y, window);
                    paint_line_series(&kdj_j, ma10_color, 1.3, &x_at, &k_to_y, window);
                }
            }

            // Layer 3: 十字光标虚线（与主图联动）
            if let Some(idx) = hovered_idx
                && idx < count
            {
                let cx_px = x_at(idx);
                paint_dashed_v_line(
                    cx_px,
                    bounds.origin.y,
                    bounds.origin.y + bounds.size.height,
                    px(4.0),
                    px(4.0),
                    crosshair_color,
                    window,
                );
            }
        },
    )
    .size_full();

    let right_axis_ticks: Vec<(f32, String)> = match active_ind {
        SubChartIndicator::Volume => vec![
            (0.0, format_compact_vol(max_vol)),
            (0.5, format_compact_vol(max_vol * 0.5)),
            (1.0, "0".to_string()),
        ],
        SubChartIndicator::Macd => vec![
            (0.0, format!("+{max_macd_abs:.2}")),
            (0.5, "0.00".to_string()),
            (1.0, format!("-{max_macd_abs:.2}")),
        ],
        SubChartIndicator::Rsi => vec![
            (0.30, "70".to_string()),
            (0.50, "50".to_string()),
            (0.70, "30".to_string()),
        ],
        SubChartIndicator::Kdj => {
            let span_k = (kd_max - kd_min).max(1.0);
            vec![
                (
                    ((kd_max - 80.0) / span_k).clamp(0.0, 1.0) as f32,
                    "80".to_string(),
                ),
                (
                    ((kd_max - 50.0) / span_k).clamp(0.0, 1.0) as f32,
                    "50".to_string(),
                ),
                (
                    ((kd_max - 20.0) / span_k).clamp(0.0, 1.0) as f32,
                    "20".to_string(),
                ),
            ]
        }
    };

    let border_subtle = theme::border_subtle();
    let border_focus = theme::border_focus();
    let bg_elevated = theme::bg_elevated();
    let right_axis_canvas = canvas(
        move |bounds, _, _| bounds,
        move |bounds: Bounds<Pixels>, _, window, cx| {
            let pad_y = px(SUB_PAD_Y);
            let plot_top = bounds.origin.y + pad_y;
            let plot_h = (bounds.size.height - pad_y * 2.0).max(px(12.0));
            let font_size = px(10.0);
            let line_h = font_size * 1.25;

            window.paint_layer(|window| {
                for (frac, label) in &right_axis_ticks {
                    let y = (plot_top + plot_h * *frac).clamp(
                        bounds.origin.y + px(2.0),
                        bounds.origin.y + bounds.size.height - px(2.0),
                    );
                    window.paint_quad(fill(
                        Bounds {
                            origin: Point {
                                x: bounds.origin.x,
                                y,
                            },
                            size: gpui_kit::Size {
                                width: px(3.0),
                                height: px(1.0),
                            },
                        },
                        border_subtle,
                    ));
                    let shaped = measure_canvas_text(
                        label,
                        font_size,
                        FontWeight::NORMAL,
                        muted_text,
                        window,
                    );
                    let text_y = (y - line_h * 0.5).clamp(
                        bounds.origin.y + px(1.0),
                        bounds.origin.y + bounds.size.height - line_h - px(1.0),
                    );
                    let text_x = (bounds.origin.x + bounds.size.width - shaped.width - px(5.0))
                        .max(bounds.origin.x + px(4.0));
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

                if let Some((frac, label)) = &hovered_axis_val {
                    let pill_h = px(16.0);
                    let y = plot_top + plot_h * *frac;
                    let pill_top = (y - pill_h * 0.5).clamp(
                        bounds.origin.y + px(1.0),
                        bounds.origin.y + bounds.size.height - pill_h - px(1.0),
                    );
                    paint_axis_pill(
                        Bounds {
                            origin: Point {
                                x: bounds.origin.x + px(2.0),
                                y: pill_top,
                            },
                            size: gpui_kit::Size {
                                width: (bounds.size.width - px(4.0)).max(px(20.0)),
                                height: pill_h,
                            },
                        },
                        label,
                        font_size,
                        FontWeight::MEDIUM,
                        bg_elevated,
                        primary_text,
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

    let mut plot_row = div()
        .h(px(106.0))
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
                    .child(right_axis_canvas),
            )
        });

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(top_bar)
        .child(plot_row)
}

fn fmt_opt(val: Option<f64>, decimals: usize, signed: bool) -> String {
    match val {
        Some(v) if signed => format!("{v:+.prec$}", prec = decimals),
        Some(v) => format!("{v:.prec$}", prec = decimals),
        None => theme::EMPTY_VALUE.to_string(),
    }
}

#[allow(dead_code)]
fn _unused_candle_marker(_: &Candle) {}
