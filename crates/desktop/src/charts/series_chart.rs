use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::{
    App, Bounds, FontWeight, Hsla, InteractiveElement, IntoElement, MouseMoveEvent, ParentElement,
    PathBuilder, Pixels, Point, SharedString, StatefulInteractiveElement, Styled, canvas, div,
    fill, prelude::FluentBuilder as _, px,
};

use folio_sandbox::EmittedSeries;

use crate::charts::scale::{
    measure_canvas_text, paint_axis_pill, paint_circle_dot, paint_dashed_h_line,
    paint_dashed_v_line, paint_shaped_line,
};
use crate::theme;

const CHART_HEIGHT: f32 = 228.0;
const PAD_LEFT: f32 = 10.0;
const PAD_TOP: f32 = 12.0;
const RIGHT_AXIS_W: f32 = 68.0;
const BOTTOM_AXIS_H: f32 = 24.0;
const Y_AXIS_GAP: f32 = 6.0;

type PlotSeriesEntry = (String, Vec<f64>, Hsla);

#[derive(Debug, Clone)]
pub enum SeriesHoverEvent {
    Move {
        chart_key: String,
        idx: usize,
        pos: Point<Pixels>,
    },
    Leave {
        chart_key: String,
    },
}

pub type SeriesHoverCb = Rc<Box<dyn Fn(SeriesHoverEvent, &mut App)>>;

#[derive(Debug, Clone, Default)]
pub struct SeriesChartHoverState {
    pub active_chart: Option<String>,
    pub hovered_idx: Option<usize>,
    pub cursor_pos: Option<Point<Pixels>>,
    pub plot_bounds: Arc<Mutex<HashMap<String, Bounds<Pixels>>>>,
}

impl SeriesChartHoverState {
    pub fn apply(&mut self, ev: SeriesHoverEvent) -> bool {
        match ev {
            SeriesHoverEvent::Move {
                chart_key,
                idx,
                pos,
            } => {
                let chart_changed = self.active_chart.as_deref() != Some(chart_key.as_str());
                let idx_changed = self.hovered_idx != Some(idx);
                let y_moved = self
                    .cursor_pos
                    .map(|prev| (prev.y - pos.y).abs() >= px(2.0))
                    .unwrap_or(true);
                if chart_changed || idx_changed || y_moved {
                    self.active_chart = Some(chart_key);
                    self.hovered_idx = Some(idx);
                    self.cursor_pos = Some(pos);
                    true
                } else {
                    false
                }
            }
            SeriesHoverEvent::Leave { chart_key } => {
                if self.active_chart.as_deref() == Some(chart_key.as_str()) {
                    self.active_chart = None;
                    self.hovered_idx = None;
                    self.cursor_pos = None;
                    true
                } else {
                    false
                }
            }
        }
    }

    pub fn clear(&mut self) {
        self.active_chart = None;
        self.hovered_idx = None;
        self.cursor_pos = None;
    }
}

/// 原生 GPUI Canvas 多序列折线/分布图组件（自适应双主题，支持交互式悬停十字准星与刻度读数卡片）。
pub fn render_series_chart(
    chart_key: String,
    series_data: &EmittedSeries,
    hover_state: &SeriesChartHoverState,
    on_hover: SeriesHoverCb,
) -> impl IntoElement {
    let title = series_data.title.clone();
    let x_labels = series_data.x_labels.clone();
    let entries: Vec<PlotSeriesEntry> = series_data
        .series
        .iter()
        .enumerate()
        .map(|(i, (name, vals))| (name.clone(), vals.clone(), theme::series_color(i)))
        .collect();

    let max_points = entries
        .iter()
        .map(|(_, vals, _)| vals.len())
        .max()
        .unwrap_or(0)
        .max(x_labels.len());

    let (min_v, max_v) = compute_bounds(&entries);
    let span = (max_v - min_v).max(1e-6);

    let legend_items: Vec<(String, Hsla)> = entries
        .iter()
        .map(|(name, _, color)| (name.clone(), *color))
        .collect();

    let mut header = div().flex().items_center().justify_between().gap_2().child(
        div()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::text_primary())
            .child(title),
    );

    let mut legend = div().flex().flex_wrap().items_center().gap_2();
    for (name, color) in legend_items {
        legend = legend.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().w(px(10.0)).h(px(3.0)).rounded_sm().bg(color))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child(name),
                ),
        );
    }
    header = header.child(legend);

    let is_hovered = hover_state.active_chart.as_deref() == Some(chart_key.as_str())
        && max_points > 0
        && hover_state.hovered_idx.is_some();
    let hovered_idx = is_hovered
        .then_some(hover_state.hovered_idx)
        .flatten()
        .map(|i| i.min(max_points.saturating_sub(1)));
    let cursor_pos = is_hovered.then_some(hover_state.cursor_pos).flatten();

    let bounds_prepaint = Arc::clone(&hover_state.plot_bounds);
    let bounds_move = Arc::clone(&hover_state.plot_bounds);
    let bounds_tooltip = Arc::clone(&hover_state.plot_bounds);
    let key_prepaint = chart_key.clone();
    let key_leave = chart_key.clone();
    let key_move = chart_key.clone();
    let key_el_id = chart_key.clone();
    let on_hover_leave = Rc::clone(&on_hover);
    let on_hover_move = Rc::clone(&on_hover);

    let plot_entries = entries.clone();
    let plot_x_labels = x_labels.clone();
    let grid_color = theme::chart_grid();
    let axis_text_color = theme::text_muted();
    let crosshair_color = theme::chart_crosshair();
    let bg_elevated = theme::bg_elevated();
    let border_strong = theme::border_strong();
    let text_primary = theme::text_primary();
    let accent_primary = theme::accent_primary();
    let accent_on_fill = theme::accent_on_fill();

    let plot_canvas = canvas(
        move |bounds, _, _| {
            if let Ok(mut map) = bounds_prepaint.lock() {
                map.insert(key_prepaint.clone(), bounds);
            }
            (bounds, plot_entries, plot_x_labels)
        },
        move |bounds: Bounds<Pixels>,
              (_, entries, x_labels): (Bounds<Pixels>, Vec<PlotSeriesEntry>, Vec<String>),
              window,
              cx| {
            if bounds.size.width <= px(RIGHT_AXIS_W + 40.0)
                || bounds.size.height <= px(BOTTOM_AXIS_H + 40.0)
            {
                return;
            }
            let left = bounds.origin.x + px(PAD_LEFT);
            let top = bounds.origin.y + px(PAD_TOP);
            let w = (bounds.size.width - px(PAD_LEFT + Y_AXIS_GAP + RIGHT_AXIS_W)).max(px(10.0));
            let h = (bounds.size.height - px(PAD_TOP + BOTTOM_AXIS_H)).max(px(10.0));
            let right = left + w;
            let bottom = top + h;
            let font_size = px(10.5);

            // 1. 水平网格线 + 右侧 Y 轴静态刻度
            for i in 0..=4 {
                let frac = i as f32 / 4.0;
                let y = top + h * frac;
                window.paint_quad(fill(
                    Bounds {
                        origin: Point { x: left, y },
                        size: gpui_kit::Size {
                            width: w,
                            height: px(1.0),
                        },
                    },
                    grid_color,
                ));

                let val = max_v - span * (i as f64 / 4.0);
                let label = format_compact_number(val);
                let shaped =
                    measure_canvas_text(&label, font_size, FontWeight::NORMAL, axis_text_color, window);
                let tx = (bounds.origin.x + bounds.size.width - shaped.width - px(4.0))
                    .max(right + px(Y_AXIS_GAP));
                let ty = (y - font_size * 0.65).clamp(bounds.origin.y, bottom - font_size * 0.5);
                paint_shaped_line(&shaped, font_size, Point { x: tx, y: ty }, window, cx);
            }

            // 2. 底部 X 轴静态刻度（最多均匀取 5 个避免重叠）
            let tick_indices = sample_x_tick_indices(max_points, 5);
            let mut last_label_right = px(-1000.0);
            for idx in tick_indices {
                let label = resolve_x_label(&x_labels, idx);
                if label.is_empty() {
                    continue;
                }
                let x = index_to_x(idx, max_points, left, w);
                let shaped =
                    measure_canvas_text(&label, font_size, FontWeight::NORMAL, axis_text_color, window);
                let tx = (x - shaped.width * 0.5).clamp(left, (right - shaped.width).max(left));
                if tx < last_label_right + px(12.0) {
                    continue;
                }
                last_label_right = tx + shaped.width;
                let ty = bottom + px(6.0);
                paint_shaped_line(&shaped, font_size, Point { x: tx, y: ty }, window, cx);
            }

            let val_to_y = |v: f64| -> Pixels {
                let ratio = ((v - min_v) / span).clamp(0.0, 1.0) as f32;
                top + h * (1.0 - ratio)
            };

            let snap_x = hovered_idx.map(|idx| index_to_x(idx, max_points, left, w));
            let clamped_cursor_y = cursor_pos.map(|pos| pos.y.clamp(top, bottom));

            // 3. 多序列折线及小样本数据点
            for (_, vals, color) in &entries {
                if vals.is_empty() {
                    continue;
                }
                let n = vals.len();
                let mut builder = PathBuilder::stroke(px(1.8));
                let mut points = Vec::with_capacity(n);

                for (idx, val) in vals.iter().enumerate() {
                    let x = index_to_x(idx, n, left, w);
                    let y = val_to_y(*val);
                    let pt = Point { x, y };
                    if idx == 0 {
                        builder.move_to(pt);
                    } else {
                        builder.line_to(pt);
                    }
                    points.push(pt);
                }

                if n >= 2
                    && let Ok(path) = builder.build()
                {
                    window.paint_path(path, *color);
                }

                if n <= 36 {
                    for pt in points {
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point {
                                    x: pt.x - px(2.0),
                                    y: pt.y - px(2.0),
                                },
                                size: gpui_kit::Size {
                                    width: px(4.0),
                                    height: px(4.0),
                                },
                            },
                            *color,
                        ));
                    }
                }
            }

            // 4. 悬停十字虚线准星（位于折线之上、焦点圆点之下，避免被曲线遮挡）
            if let Some(sx) = snap_x {
                paint_dashed_v_line(sx, top, bottom, px(5.0), px(4.0), crosshair_color, window);
            }
            if let Some(cy) = clamped_cursor_y {
                paint_dashed_h_line(left, right, cy, px(5.0), px(4.0), crosshair_color, window);
            }

            // 5. 悬停焦点圆点与轴动态刻度胶囊
            if let Some(idx) = hovered_idx {
                for (_, vals, color) in &entries {
                    if let Some(&val) = vals.get(idx)
                        && val.is_finite()
                    {
                        let x = index_to_x(idx, vals.len(), left, w);
                        let y = val_to_y(val);
                        let mut halo = *color;
                        halo.a = 0.25;
                        paint_circle_dot(Point { x, y }, px(4.0), *color, Some(halo), window);
                    }
                }

                if let Some(cy) = clamped_cursor_y {
                    let ratio_from_top = f32::from(cy - top) / f32::from(h).max(1.0);
                    let y_val = max_v - span * (ratio_from_top as f64).clamp(0.0, 1.0);
                    let y_text = format_compact_number(y_val);
                    let pill_h = px(18.0);
                    let pill_y = (cy - pill_h * 0.5).clamp(top - px(4.0), bottom - pill_h + px(4.0));
                    paint_axis_pill(
                        Bounds {
                            origin: Point {
                                x: right + px(4.0),
                                y: pill_y,
                            },
                            size: gpui_kit::Size {
                                width: px(RIGHT_AXIS_W - 4.0),
                                height: pill_h,
                            },
                        },
                        &y_text,
                        px(10.0),
                        FontWeight::SEMIBOLD,
                        bg_elevated,
                        text_primary,
                        Some(border_strong),
                        true,
                        window,
                        cx,
                    );
                }

                if let Some(sx) = snap_x {
                    let x_text = resolve_x_label(&x_labels, idx);
                    let shaped = measure_canvas_text(
                        &x_text,
                        px(10.0),
                        FontWeight::SEMIBOLD,
                        accent_on_fill,
                        window,
                    );
                    let pill_w = (shaped.width + px(14.0)).max(px(48.0));
                    let pill_x =
                        (sx - pill_w * 0.5).clamp(bounds.origin.x, (right - pill_w + px(8.0)).max(bounds.origin.x));
                    paint_axis_pill(
                        Bounds {
                            origin: Point {
                                x: pill_x,
                                y: bottom + px(3.0),
                            },
                            size: gpui_kit::Size {
                                width: pill_w,
                                height: px(18.0),
                            },
                        },
                        &x_text,
                        px(10.0),
                        FontWeight::SEMIBOLD,
                        accent_primary,
                        accent_on_fill,
                        None,
                        false,
                        window,
                        cx,
                    );
                }
            }
        },
    )
    .size_full();

    // 浮层读数卡片（左半区显示在准星右侧，右半区自动翻转至准星左侧）
    let tooltip_el = hovered_idx.and_then(|idx| {
        let bounds = bounds_tooltip.lock().ok().and_then(|m| m.get(&chart_key).copied())?;
        let total_w = f32::from(bounds.size.width);
        let plot_w = (total_w - PAD_LEFT - Y_AXIS_GAP - RIGHT_AXIS_W).max(10.0);
        let local_snap_x = if max_points <= 1 {
            PAD_LEFT + plot_w * 0.5
        } else {
            PAD_LEFT + plot_w * (idx as f32 / (max_points - 1) as f32)
        };
        let show_on_right = local_snap_x <= PAD_LEFT + plot_w * 0.55;
        let x_title = resolve_x_label(&x_labels, idx);

        let mut rows = div().flex().flex_col().gap_1();
        for (name, vals, color) in &entries {
            let val_text = vals
                .get(idx)
                .filter(|v| v.is_finite())
                .map(|v| format_tooltip_value(*v))
                .unwrap_or_else(|| theme::EMPTY_VALUE.to_string());
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(div().size(px(7.0)).flex_shrink_0().rounded_full().bg(*color))
                            .child(
                                div()
                                    .text_color(theme::text_secondary())
                                    .truncate()
                                    .child(name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(theme::mono_font())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child(val_text),
                    ),
            );
        }

        let card = div()
            .absolute()
            .top(px(10.0))
            .when(show_on_right, |el| el.left(px(local_snap_x + 12.0)))
            .when(!show_on_right, |el| {
                el.right(px((total_w - local_snap_x + 12.0).max(RIGHT_AXIS_W + 6.0)))
            })
            .min_w(px(136.0))
            .max_w(px(260.0))
            .px_2p5()
            .py_2()
            .rounded_lg()
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::border_strong())
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .pb_1()
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .text_xs()
                    .font_family(theme::mono_font())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_primary())
                    .child(x_title),
            )
            .child(rows);

        Some(card)
    });

    div()
        .p_3p5()
        .rounded_lg()
        .bg(theme::bg_root())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_2()
        .child(header)
        .child(
            div()
                .id(SharedString::from(format!("series-chart-{key_el_id}")))
                .relative()
                .w_full()
                .h(px(CHART_HEIGHT))
                .on_hover(move |hovered, _, cx| {
                    if !*hovered {
                        on_hover_leave(
                            SeriesHoverEvent::Leave {
                                chart_key: key_leave.clone(),
                            },
                            cx,
                        );
                    }
                })
                .on_mouse_move(move |ev: &MouseMoveEvent, _, cx| {
                    if max_points == 0 {
                        return;
                    }
                    let Some(bounds) = bounds_move
                        .lock()
                        .ok()
                        .and_then(|m| m.get(&key_move).copied())
                    else {
                        return;
                    };
                    let plot_left = f32::from(bounds.origin.x) + PAD_LEFT;
                    let plot_w =
                        (f32::from(bounds.size.width) - PAD_LEFT - Y_AXIS_GAP - RIGHT_AXIS_W)
                            .max(10.0);
                    let idx = x_to_series_index(f32::from(ev.position.x), plot_left, plot_w, max_points);
                    on_hover_move(
                        SeriesHoverEvent::Move {
                            chart_key: key_move.clone(),
                            idx,
                            pos: ev.position,
                        },
                        cx,
                    );
                })
                .child(plot_canvas)
                .when_some(tooltip_el, |el, card| el.child(card)),
        )
}

fn index_to_x(idx: usize, count: usize, left: Pixels, width: Pixels) -> Pixels {
    if count <= 1 {
        left + width * 0.5
    } else {
        left + width * (idx.min(count - 1) as f32 / (count - 1) as f32)
    }
}

pub fn x_to_series_index(mouse_x: f32, plot_left: f32, plot_w: f32, count: usize) -> usize {
    if count <= 1 || plot_w <= 1.0 {
        return 0;
    }
    let frac = ((mouse_x - plot_left) / plot_w).clamp(0.0, 1.0);
    (frac * (count - 1) as f32).round() as usize
}

fn sample_x_tick_indices(count: usize, max_ticks: usize) -> Vec<usize> {
    if count == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![0];
    }
    let n_ticks = max_ticks.max(2).min(count);
    let mut out = Vec::with_capacity(n_ticks);
    for i in 0..n_ticks {
        let idx = ((i * (count - 1)) as f64 / (n_ticks - 1) as f64).round() as usize;
        if out.last().copied() != Some(idx) {
            out.push(idx);
        }
    }
    out
}

fn resolve_x_label(x_labels: &[String], idx: usize) -> String {
    x_labels
        .get(idx)
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| format!("#{}", idx + 1))
}

fn compute_bounds(entries: &[(String, Vec<f64>, Hsla)]) -> (f64, f64) {
    let mut min_v = f64::MAX;
    let mut max_v = f64::MIN;
    for (_, vals, _) in entries {
        for &v in vals {
            if v.is_finite() {
                if v < min_v {
                    min_v = v;
                }
                if v > max_v {
                    max_v = v;
                }
            }
        }
    }
    if min_v == f64::MAX || max_v == f64::MIN {
        return (0.0, 1.0);
    }
    if (max_v - min_v).abs() < 1e-9 {
        let lo = if min_v >= 0.0 {
            (min_v - 1.0).max(0.0)
        } else {
            min_v - 1.0
        };
        return (lo, max_v + 1.0);
    }
    let pad = (max_v - min_v) * 0.08;
    let lo = if min_v >= 0.0 && min_v - pad < 0.0 {
        0.0
    } else {
        min_v - pad
    };
    (lo, max_v + pad)
}

fn format_compact_number(v: f64) -> String {
    let abs = v.abs();
    if abs >= 1_000_000_000.0 {
        format!("{:.2}B", v / 1_000_000_000.0)
    } else if abs >= 1_000_000.0 {
        format!("{:.2}M", v / 1_000_000.0)
    } else if abs >= 10_000.0 {
        format!("{:.1}K", v / 1_000.0)
    } else if abs >= 10.0 {
        format!("{:.1}", v)
    } else {
        format!("{:.3}", v)
    }
}

fn format_tooltip_value(v: f64) -> String {
    let abs = v.abs();
    if abs >= 1_000_000_000.0 {
        format!("{:.3}B", v / 1_000_000_000.0)
    } else if abs >= 1_000_000.0 {
        format!("{:.3}M", v / 1_000_000.0)
    } else if abs >= 100.0 && v.fract().abs() < 1e-6 {
        format!("{v:.0}")
    } else if abs >= 1.0 {
        format!("{v:.2}")
    } else {
        format!("{v:.4}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_to_series_index_clamps_and_rounds_nearest() {
        assert_eq!(x_to_series_index(-50.0, 10.0, 200.0, 5), 0);
        assert_eq!(x_to_series_index(10.0, 10.0, 200.0, 5), 0);
        assert_eq!(x_to_series_index(60.0, 10.0, 200.0, 5), 1);
        assert_eq!(x_to_series_index(110.0, 10.0, 200.0, 5), 2);
        assert_eq!(x_to_series_index(210.0, 10.0, 200.0, 5), 4);
        assert_eq!(x_to_series_index(999.0, 10.0, 200.0, 5), 4);
        assert_eq!(x_to_series_index(50.0, 10.0, 200.0, 1), 0);
    }

    #[test]
    fn compute_bounds_clamps_non_negative_series_floor_to_zero() {
        let color = Hsla::default();
        let non_neg = vec![("路径数".to_string(), vec![0.0, 500.0, 3400.0], color)];
        let (lo, hi) = compute_bounds(&non_neg);
        assert_eq!(lo, 0.0);
        assert!(hi > 3400.0);

        let with_neg = vec![("收益".to_string(), vec![-10.0, 20.0], color)];
        let (lo_neg, hi_neg) = compute_bounds(&with_neg);
        assert!(lo_neg < -10.0);
        assert!(hi_neg > 20.0);
    }

    #[test]
    fn format_tooltip_value_handles_ranges_cleanly() {
        assert_eq!(format_tooltip_value(2450.0), "2450");
        assert_eq!(format_tooltip_value(141.834), "141.83");
        assert_eq!(format_tooltip_value(0.12345), "0.1235");
        assert_eq!(format_tooltip_value(1_500_000.0), "1.500M");
    }
}
