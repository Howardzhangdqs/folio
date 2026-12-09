use gpui_kit::{
    App, FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, assets::IconName, component::scroll::ScrollableElement, div,
    prelude::FluentBuilder as _, px,
};
use serde::Deserialize;

use folio_sandbox::{EmittedMetrics, EmittedSeries, EmittedTable};
use folio_storage::{ArtifactRecord, EvidenceRefRecord};

use crate::charts::series_chart::render_series_chart;
use crate::theme;

#[derive(Debug, Default, Deserialize)]
struct QuantArtifactContent {
    #[serde(default)]
    duration_ms: u64,
    #[serde(default)]
    rpc_calls_used: usize,
    #[serde(default)]
    evidence_count: usize,
    #[serde(default)]
    metrics: Vec<EmittedMetrics>,
    #[serde(default)]
    tables: Vec<EmittedTable>,
    #[serde(default)]
    series: Vec<EmittedSeries>,
    #[serde(default)]
    stdout: String,
    #[serde(default)]
    code: String,
}

pub fn render_artifact_view(
    artifact: Option<&ArtifactRecord>,
    evidences: &[EvidenceRefRecord],
    selected_evidence_id: Option<&str>,
    on_select_evidence: impl Fn(String, &mut App) + Clone + 'static,
    on_ask_agent: impl Fn(String, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let Some(art) = artifact else {
        return div()
            .size_full()
            .p_6()
            .bg(theme::bg_root())
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .max_w(px(460.0))
                    .p_6()
                    .rounded_lg()
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2p5()
                    .child(theme::icon_md(IconName::Bookmark, theme::accent_text()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child("暂无已打开的研究产物"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child("请从左侧「产物」面板或右侧投研智能体卡片中选择任意报告，即可阅读完整结论与可验证证据链。"),
                    ),
            );
    };

    let body_text = art
        .markdown_body
        .clone()
        .unwrap_or_else(|| format!("```json\n{}\n```", art.content_json));

    let art_title = art.title.clone();
    let art_sym = art.symbol.clone().unwrap_or_else(|| "-".to_string());
    let ask_cb = on_ask_agent;

    let left_doc = div()
        .id("artifact-doc-scroll")
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .overflow_y_scrollbar()
        .p_5()
        .rounded_lg()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap_3()
                .pb_3()
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(art.title.clone()),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .truncate()
                                .child(format!("标的: {art_sym} · 类型: {}", art.kind)),
                        ),
                )
                .child(
                    div()
                        .id("btn-art-ask-agent")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(theme::button_surface())
                        .border_1()
                        .border_color(theme::border_strong())
                        .hover(|s| s.bg(theme::button_surface_hover()))
                        .active(|s| s.bg(theme::button_surface_active()))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .on_click(move |_, _, cx| {
                            ask_cb(
                                format!(
                                    "请针对研究产物「{art_title}」（标的 {art_sym}）复核关键结论，补充反方风险视角并检查证据链完整性。"
                                ),
                                cx,
                            );
                        })
                        .child(theme::icon_xs(IconName::Compass, theme::accent_text()))
                        .child("复核并延展"),
                ),
        )
        .child({
            let mut body_container = div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap_3();
            if art.kind == "quant_analysis"
                && let Ok(quant) = serde_json::from_str::<QuantArtifactContent>(&art.content_json)
            {
                body_container = body_container.child(render_quant_summary_strip(&quant));
                for m in &quant.metrics {
                    body_container = body_container.child(render_quant_metrics_card(m));
                }
                for s in &quant.series {
                    body_container = body_container.child(render_series_chart(s));
                }
                for (t_idx, t) in quant.tables.iter().enumerate() {
                    body_container = body_container.child(render_quant_table(t_idx, t));
                }
                if !quant.stdout.trim().is_empty() || !quant.code.trim().is_empty() {
                    body_container = body_container.child(theme::markdown_view(
                        gpui_kit::SharedString::from(format!("art-md-{}", art.id)),
                        body_text,
                    ));
                }
            } else {
                body_container = body_container.child(theme::markdown_view(
                    gpui_kit::SharedString::from(format!("art-md-{}", art.id)),
                    body_text,
                ));
            }
            body_container
        });

    // 右侧可点击溯源 Evidence 面板
    let mut right_ev = div()
        .id("artifact-ev-scroll")
        .w(px(300.0))
        .flex_shrink_0()
        .overflow_hidden()
        .overflow_y_scrollbar()
        .p_3()
        .pr(px(theme::SCROLLBAR_GUTTER_PX))
        .rounded_lg()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap_1p5()
                .pb_1()
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(theme::icon_xs(IconName::ShieldCheck, theme::accent_text()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_secondary())
                        .truncate()
                        .child(format!("可验证证据链（共 {} 条）", evidences.len())),
                ),
        );

    if evidences.is_empty() {
        right_ev = right_ev.child(
            div()
                .p_3()
                .rounded_md()
                .bg(theme::bg_root())
                .text_xs()
                .text_color(theme::text_muted())
                .child("当前产物尚未关联独立的 EvidenceRef 证据记录。"),
        );
    } else {
        for (idx, ev) in evidences.iter().enumerate() {
            let is_sel = selected_evidence_id == Some(ev.id.as_str());
            let ev_id = ev.id.clone();
            let cb = on_select_evidence.clone();
            let origin_label = origin_badge_label(ev);

            right_ev = right_ev.child(
                div()
                    .id(("ev-card", idx))
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .p_2p5()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(if is_sel {
                        theme::accent_bg()
                    } else {
                        theme::bg_root()
                    })
                    .border_1()
                    .border_color(if is_sel {
                        theme::border_focus()
                    } else {
                        theme::border_subtle()
                    })
                    .hover(|s| s.border_color(theme::border_strong()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .on_click(move |_, _, cx| cb(ev_id.clone(), cx))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_xs()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .truncate()
                                    .child(ev.metric.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .text_color(theme::text_secondary())
                                    .child(origin_label),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .font_family(theme::mono_font())
                            .text_color(theme::text_primary())
                            .truncate()
                            .child(ev.value_text.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .truncate()
                            .child(format!(
                                "{} · {} · {}",
                                ev.source,
                                ev.endpoint,
                                ev.period.as_deref().unwrap_or("-")
                            )),
                    )
                    .when_some(ev.formula.clone(), |el, formula| {
                        el.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child(format!("计算公式: {formula}")),
                        )
                    }),
            );
        }
    }

    div()
        .size_full()
        .min_w_0()
        .overflow_hidden()
        .p_3()
        .bg(theme::bg_root())
        .flex()
        .gap_3()
        .child(left_doc)
        .child(right_ev)
}

fn origin_badge_label(ev: &EvidenceRefRecord) -> &'static str {
    if ev.source.contains("User") || ev.endpoint.contains("assumption") {
        "用户假设"
    } else if ev.formula.is_some()
        || ev.source.contains("DCF")
        || ev.source.contains("Tech")
        || ev.endpoint.contains("calc")
    {
        "确定性计算"
    } else if ev.source.contains("FMP")
        || ev.source.contains("Financial Modeling Prep")
        || ev.source.contains("Mock")
    {
        "行情事实"
    } else {
        "AI 推演"
    }
}

fn render_quant_summary_strip(quant: &QuantArtifactContent) -> impl IntoElement {
    div()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(theme::bg_root())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_wrap()
        .items_center()
        .gap_4()
        .text_xs()
        .font_family(theme::mono_font())
        .text_color(theme::text_secondary())
        .child(format!("沙箱耗时: {} ms", quant.duration_ms))
        .child(format!("宿主 RPC 取数: {} 次", quant.rpc_calls_used))
        .child(format!("采集证据链: {} 条", quant.evidence_count))
        .child("隔离引擎: Wasmtime 51 · wasi-python (Zero Host FS/Net)")
}

fn render_quant_metrics_card(m: &EmittedMetrics) -> impl IntoElement {
    let mut grid = div().w_full().min_w_0().flex().flex_wrap().gap_2();
    for (k, v) in &m.data {
        let val_str = match v {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        grid = grid.child(
            div()
                .min_w(px(140.0))
                .max_w_full()
                .overflow_hidden()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(theme::bg_root())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .truncate()
                        .child(k.clone()),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .font_family(theme::mono_font())
                        .text_color(theme::text_primary())
                        .truncate()
                        .child(val_str),
                ),
        );
    }

    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .p_3p5()
        .rounded_lg()
        .bg(theme::bg_elevated())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_primary())
                .truncate()
                .child(m.title.clone()),
        )
        .child(grid)
}

fn format_quant_cell(cell: &serde_json::Value) -> String {
    match cell {
        serde_json::Value::Null => "-".to_string(),
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                if (f.fract()).abs() < 1e-9 {
                    format!("{}", f as i64)
                } else {
                    format!("{f:.4}")
                }
            } else {
                n.to_string()
            }
        }
        other => other.to_string(),
    }
}

fn render_quant_table(table_idx: usize, t: &EmittedTable) -> impl IntoElement {
    let mut container = div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .p_3p5()
        .rounded_lg()
        .bg(theme::bg_root())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_xs()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .truncate()
                        .child(t.title.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_muted())
                        .child(format!(
                            "共 {} 行（展示前 {} 行）",
                            t.total_rows,
                            t.rows.len().min(60)
                        )),
                ),
        );

    let col_count = t
        .columns
        .len()
        .max(t.rows.iter().map(|r| r.len()).max().unwrap_or(0));
    let mut col_widths = Vec::with_capacity(col_count);
    for col_idx in 0..col_count {
        let mut max_units = t
            .columns
            .get(col_idx)
            .map(|c| {
                c.chars()
                    .map(|ch| if ch.is_ascii() { 1.0_f32 } else { 1.85_f32 })
                    .sum::<f32>()
            })
            .unwrap_or(0.0);
        for row in t.rows.iter().take(20) {
            if let Some(val) = row.get(col_idx) {
                let s = format_quant_cell(val);
                let u: f32 = s
                    .chars()
                    .map(|ch| if ch.is_ascii() { 1.0_f32 } else { 1.85_f32 })
                    .sum();
                if u > max_units {
                    max_units = u;
                }
            }
        }
        col_widths.push((max_units * 7.2 + 20.0).clamp(84.0, 200.0));
    }
    let gap_total = col_count.saturating_sub(1) as f32 * 8.0;
    let total_min_w = col_widths.iter().sum::<f32>() + gap_total + 24.0;

    let mut table_track = div()
        .min_w(px(total_min_w))
        .w_full()
        .flex()
        .flex_col()
        .gap_0p5()
        .pb(px(theme::SCROLLBAR_GUTTER_PX));

    let mut header = div()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .px_2p5()
        .py_1p5()
        .rounded_sm()
        .bg(theme::bg_elevated())
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_secondary());
    for (c_idx, col) in t.columns.iter().enumerate() {
        let col_w = col_widths.get(c_idx).copied().unwrap_or(84.0);
        let mut cell = div().flex_1().min_w(px(col_w)).overflow_hidden().truncate();
        if c_idx > 0 {
            cell = cell.text_right();
        }
        header = header.child(cell.child(col.clone()));
    }
    table_track = table_track.child(header);

    for (r_idx, row) in t.rows.iter().take(60).enumerate() {
        let mut r_div = div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px_2p5()
            .py_1p5()
            .rounded_sm()
            .bg(if r_idx % 2 == 0 {
                theme::bg_surface()
            } else {
                theme::bg_root()
            })
            .text_xs()
            .font_family(theme::mono_font())
            .text_color(theme::text_primary());
        for (c_idx, cell) in row.iter().enumerate() {
            let col_w = col_widths.get(c_idx).copied().unwrap_or(84.0);
            let cell_str = format_quant_cell(cell);
            let mut cell_el = div().flex_1().min_w(px(col_w)).overflow_hidden().truncate();
            if c_idx > 0 {
                cell_el = cell_el.text_right();
            }
            r_div = r_div.child(cell_el.child(cell_str));
        }
        table_track = table_track.child(r_div);
    }

    container = container.child(
        div()
            .w_full()
            .min_w_0()
            .overflow_x_scrollbar()
            .id(("quant-table-x", table_idx))
            .child(table_track),
    );
    container
}
