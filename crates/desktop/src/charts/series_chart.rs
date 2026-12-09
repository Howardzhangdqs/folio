use gpui_kit::{
    Bounds, FontWeight, Hsla, IntoElement, ParentElement, PathBuilder, Pixels, Point, Styled,
    canvas, div, fill, px,
};

use folio_sandbox::EmittedSeries;

use crate::theme;

type PlotSeriesEntry = (String, Vec<f64>, Hsla);

/// 原生 GPUI Canvas 多序列折线/分布图组件（自适应双主题高对比，零外部图片渲染）。
pub fn render_series_chart(series_data: &EmittedSeries) -> impl IntoElement {
    let title = series_data.title.clone();
    let x_labels = series_data.x_labels.clone();
    let entries: Vec<PlotSeriesEntry> = series_data
        .series
        .iter()
        .enumerate()
        .map(|(i, (name, vals))| (name.clone(), vals.clone(), theme::series_color(i)))
        .collect();

    let (min_v, max_v) = compute_bounds(&entries);
    let span = (max_v - min_v).max(1e-6);
    let y_ticks: Vec<String> = (0..=4)
        .map(|i| {
            let v = max_v - span * (i as f64 / 4.0);
            format_compact_number(v)
        })
        .collect();

    let first_x = x_labels.first().cloned().unwrap_or_default();
    let mid_x = if x_labels.len() > 2 {
        x_labels
            .get(x_labels.len() / 2)
            .cloned()
            .unwrap_or_default()
    } else {
        String::new()
    };
    let last_x = if x_labels.len() > 1 {
        x_labels.last().cloned().unwrap_or_default()
    } else {
        String::new()
    };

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

    let mut y_col = div()
        .w(px(58.0))
        .h(px(196.0))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .justify_between()
        .py_2();
    for tick in y_ticks {
        y_col = y_col.child(
            div()
                .text_xs()
                .font_family(theme::mono_font())
                .text_right()
                .text_color(theme::text_muted())
                .child(tick),
        );
    }

    let plot_entries = entries.clone();
    let grid_color = theme::chart_grid();
    let plot_canvas = canvas(
        move |bounds, _, _| (bounds, plot_entries),
        move |bounds: Bounds<Pixels>,
              (_, entries): (Bounds<Pixels>, Vec<PlotSeriesEntry>),
              window,
              _cx| {
            if bounds.size.width <= px(20.0) || bounds.size.height <= px(20.0) {
                return;
            }
            let pad_x = px(10.0);
            let pad_y = px(10.0);
            let left = bounds.origin.x + pad_x;
            let top = bounds.origin.y + pad_y;
            let w = (bounds.size.width - pad_x * 2.0).max(px(10.0));
            let h = (bounds.size.height - pad_y * 2.0).max(px(10.0));

            for i in 0..=4 {
                let y = top + h * (i as f32 / 4.0);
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
            }

            let val_to_y = |v: f64| -> Pixels {
                let ratio = ((v - min_v) / span).clamp(0.0, 1.0) as f32;
                top + h * (1.0 - ratio)
            };

            for (_, vals, color) in entries {
                if vals.is_empty() {
                    continue;
                }
                let n = vals.len();
                let mut builder = PathBuilder::stroke(px(1.8));
                let mut points = Vec::with_capacity(n);

                for (idx, val) in vals.iter().enumerate() {
                    let x = if n <= 1 {
                        left + w * 0.5
                    } else {
                        left + w * (idx as f32 / (n - 1) as f32)
                    };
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
                    window.paint_path(path, color);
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
                            color,
                        ));
                    }
                }
            }
        },
    )
    .size_full();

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
                .flex()
                .items_stretch()
                .gap_2()
                .child(div().flex_1().h(px(196.0)).child(plot_canvas))
                .child(y_col),
        )
        .child(
            div()
                .pr(px(66.0))
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .font_family(theme::mono_font())
                .text_color(theme::text_muted())
                .child(first_x)
                .child(mid_x)
                .child(last_x),
        )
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
        return (min_v - 1.0, max_v + 1.0);
    }
    let pad = (max_v - min_v) * 0.08;
    (min_v - pad, max_v + pad)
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
