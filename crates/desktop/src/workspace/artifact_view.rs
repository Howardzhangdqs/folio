use std::collections::HashMap;

use gpui_kit::{
    App, FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Window,
    assets::IconName,
    base::Disableable as _,
    component::button::{Button, ButtonVariants as _},
    component::scroll::ScrollableElement,
    component::spinner::Spinner,
    component::{Sizable as _, Size},
    div,
    prelude::FluentBuilder as _,
    px,
};
use serde::Deserialize;

use folio_agent::{EvidenceVerificationStatus, audit_evidence_record};
use folio_sandbox::{EmittedMetrics, EmittedSeries, EmittedTable};
use folio_storage::{ArtifactRecord, EvidenceExplanationRecord, EvidenceRefRecord};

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

#[derive(Debug, Default, Deserialize)]
struct WatchlistScanArtifactItem {
    #[serde(default)]
    symbol: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    price_text: String,
    #[serde(default)]
    change_pct_text: String,
    #[serde(default)]
    change_pct: Option<f64>,
    #[serde(default)]
    sentiment: String,
    #[serde(default)]
    summary_text: String,
    #[serde(default)]
    model_id: String,
}

#[derive(Debug, Default, Deserialize)]
struct WatchlistScanArtifactContent {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    count: usize,
    #[serde(default)]
    generated_at: String,
    #[serde(default)]
    items: Vec<WatchlistScanArtifactItem>,
}

pub type SelectEvidenceCb = std::rc::Rc<Box<dyn Fn(String, &mut App)>>;
pub type ExplainEvidenceCb = std::rc::Rc<Box<dyn Fn(String, bool, &mut App)>>;
pub type JumpToSourceCb = std::rc::Rc<Box<dyn Fn(String, String, &mut Window, &mut App)>>;
pub type AskAgentCb = std::rc::Rc<Box<dyn Fn(String, &mut App)>>;

pub struct ArtifactViewProps<'a> {
    pub artifact: Option<&'a ArtifactRecord>,
    pub evidences: &'a [EvidenceRefRecord],
    pub selected_evidence_id: Option<&'a str>,
    pub explanations: &'a HashMap<String, EvidenceExplanationRecord>,
    pub explaining_evidence_id: Option<&'a str>,
    pub batch_explaining: bool,
    pub action_notice: Option<&'a str>,
    pub fast_model_label: &'a str,
}

pub struct ArtifactViewActions {
    pub on_select_evidence: SelectEvidenceCb,
    pub on_explain_evidence: ExplainEvidenceCb,
    pub on_batch_explain: Box<dyn Fn(&mut App)>,
    pub on_jump_to_source: JumpToSourceCb,
    pub on_export_markdown: Box<dyn Fn(&mut App)>,
    pub on_ask_agent: AskAgentCb,
}

pub fn render_artifact_view(
    props: ArtifactViewProps<'_>,
    actions: ArtifactViewActions,
) -> impl IntoElement {
    let Some(art) = props.artifact else {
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
    let ask_cb = actions.on_ask_agent.clone();
    let on_batch_explain = actions.on_batch_explain;
    let on_export_markdown = actions.on_export_markdown;

    let left_doc = div()
        .id("artifact-doc-scroll")
        .flex_1()
        .h_full()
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
                .flex_wrap()
                .items_start()
                .justify_between()
                .gap_3()
                .pb_3()
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(
                    div()
                        .flex_1()
                        .min_w(px(220.0))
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
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .when(!props.evidences.is_empty(), |el| {
                            el.child(
                                Button::new("btn-art-batch-explain")
                                    .compact()
                                    .secondary()
                                    .disabled(props.batch_explaining)
                                    .label(if props.batch_explaining {
                                        "正在批量解读..."
                                    } else {
                                        "批量解读证据"
                                    })
                                    .on_click(move |_, _, cx| on_batch_explain(cx)),
                            )
                        })
                        .child(
                            Button::new("btn-art-export-md")
                                .compact()
                                .secondary()
                                .label("导出 Markdown")
                                .on_click(move |_, _, cx| on_export_markdown(cx)),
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
                ),
        )
        .when_some(props.action_notice, |el, notice| {
            el.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(theme::bg_elevated())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .child(notice.to_string()),
            )
        })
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
            } else if let Ok(scan) =
                serde_json::from_str::<WatchlistScanArtifactContent>(&art.content_json)
                && scan.kind == "watchlist_fast_scan"
                && !scan.items.is_empty()
            {
                body_container = body_container.child(render_watchlist_scan_body(&scan));
            } else {
                body_container = body_container.child(theme::markdown_view(
                    gpui_kit::SharedString::from(format!("art-md-{}", art.id)),
                    body_text,
                ));
            }
            body_container
        });

    // 右侧可点击溯源 Evidence 分栏面板：上方证据列表独立滚动 + 下方详卡与 AI 解读常驻可见
    let mut right_ev = div()
        .w(px(340.0))
        .h_full()
        .flex_shrink_0()
        .overflow_hidden()
        .p_3()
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
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_between()
                .gap_1p5()
                .pb_1()
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .child(theme::icon_xs(IconName::ShieldCheck, theme::accent_text()))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_secondary())
                                .truncate()
                                .child(format!("可验证证据链（共 {} 条）", props.evidences.len())),
                        ),
                )
                .when(props.batch_explaining, |el| {
                    el.child(Spinner::new().with_size(Size::XSmall))
                }),
        );

    if props.evidences.is_empty() {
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
        let mut ev_list = div()
            .id("artifact-ev-list-scroll")
            .flex_1()
            .min_h(px(140.0))
            .overflow_y_scrollbar()
            .pr(px(theme::SCROLLBAR_GUTTER_PX))
            .flex()
            .flex_col()
            .gap_1p5();

        for (idx, ev) in props.evidences.iter().enumerate() {
            let is_sel = props.selected_evidence_id == Some(ev.id.as_str());
            let ev_id = ev.id.clone();
            let cb = actions.on_select_evidence.clone();
            let origin_label = origin_badge_label(ev);
            let (verify_status, _) = audit_evidence_record(ev);
            let has_exp = props.explanations.contains_key(&ev.id);

            ev_list = ev_list.child(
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
                            .gap_1p5()
                            .text_xs()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .truncate()
                                    .child(format!("[E{}] {}", idx + 1, ev.metric)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .flex_shrink_0()
                                    .when(has_exp, |el| {
                                        el.child(theme::icon_xs(
                                            IconName::Check,
                                            theme::status_ok(),
                                        ))
                                    })
                                    .child(
                                        div()
                                            .whitespace_nowrap()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(theme::bg_elevated())
                                            .border_1()
                                            .border_color(theme::border_subtle())
                                            .text_color(verification_color(verify_status))
                                            .child(origin_label),
                                    ),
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

        right_ev = right_ev.child(ev_list);

        if let Some(selected_ev) = props
            .selected_evidence_id
            .and_then(|id| props.evidences.iter().find(|e| e.id == id))
            .or_else(|| props.evidences.first())
        {
            right_ev = right_ev.child(
                div()
                    .id("artifact-ev-detail-scroll")
                    .max_h(px(360.0))
                    .flex_shrink_0()
                    .overflow_y_scrollbar()
                    .pr(px(theme::SCROLLBAR_GUTTER_PX))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .pt_2()
                    .child(render_selected_evidence_audit_card(
                        selected_ev,
                        props.explanations.get(&selected_ev.id),
                        props.explaining_evidence_id == Some(selected_ev.id.as_str()),
                        props.fast_model_label,
                        actions.on_explain_evidence,
                        actions.on_jump_to_source,
                        actions.on_ask_agent,
                    )),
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

fn render_selected_evidence_audit_card(
    ev: &EvidenceRefRecord,
    exp: Option<&EvidenceExplanationRecord>,
    is_explaining: bool,
    fast_model_label: &str,
    on_explain: ExplainEvidenceCb,
    on_jump: JumpToSourceCb,
    on_ask_agent: AskAgentCb,
) -> impl IntoElement {
    let (status, note) = audit_evidence_record(ev);
    let ev_id_gen = ev.id.clone();
    let ev_id_regen = ev.id.clone();
    let sym_jump = ev.symbol.clone();
    let ep_jump = ev.endpoint.clone();
    let ask_prompt = format!(
        "请深度核查 {} 的证据「{}」（数值 {}，周期 {}，来源 {} / {}），分析其在当前研究结论中的关键假设与敏感性。",
        ev.symbol,
        ev.metric,
        ev.value_text,
        ev.period.as_deref().unwrap_or("-"),
        ev.source,
        ev.endpoint
    );

    let mut card = div()
        .mt_1()
        .p_3()
        .rounded_lg()
        .bg(theme::bg_elevated())
        .border_1()
        .border_color(theme::border_strong())
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .child(theme::icon_xs(IconName::ShieldCheck, theme::accent_text()))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .truncate()
                                .child("可信溯源与 AI 解读"),
                        ),
                )
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(theme::bg_root())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .text_xs()
                        .text_color(verification_color(status))
                        .child(status.label_zh()),
                ),
        )
        .child(
            div()
                .p_2()
                .rounded_md()
                .bg(theme::bg_root())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .child("确定性核验事实层"),
                )
                .child(div().text_xs().text_color(theme::text_muted()).child(note))
                .child(
                    div()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_muted())
                        .child(format!(
                            "采集时间: {}",
                            ev.retrieved_at.chars().take(19).collect::<String>()
                        )),
                )
                .child(
                    div()
                        .pt_1()
                        .flex()
                        .flex_wrap()
                        .gap_1p5()
                        .child(
                            Button::new("btn-ev-jump-source")
                                .compact()
                                .secondary()
                                .label("定位原始视图")
                                .on_click(move |_, window, cx| {
                                    on_jump(sym_jump.clone(), ep_jump.clone(), window, cx);
                                }),
                        )
                        .child(
                            Button::new("btn-ev-ask-main")
                                .compact()
                                .secondary()
                                .label("主 Agent 深挖")
                                .on_click(move |_, _, cx| on_ask_agent(ask_prompt.clone(), cx)),
                        ),
                ),
        );

    let on_explain_fresh = on_explain.clone();
    let mut ai_layer = div()
        .p_2()
        .rounded_md()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .child("模型辅助解读（以原始事实为准）"),
                )
                .child(
                    div()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_muted())
                        .truncate()
                        .child(
                            exp.map(|e| e.model_id.as_str())
                                .unwrap_or(fast_model_label)
                                .to_string(),
                        ),
                ),
        );

    if is_explaining {
        ai_layer = ai_layer.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .py_1()
                .text_xs()
                .text_color(theme::text_muted())
                .child(Spinner::new().with_size(Size::XSmall))
                .child("正在调用高速模型生成口径与风险解读..."),
        );
    } else if let Some(exp_rec) = exp {
        ai_layer = ai_layer
            .child(theme::markdown_view(
                gpui_kit::SharedString::from(format!(
                    "ev-exp-md-{}-{}",
                    ev.id, exp_rec.generated_at
                )),
                exp_rec.explanation_markdown.clone(),
            ))
            .child(
                div().flex().justify_end().child(
                    Button::new("btn-ev-regen-explain")
                        .compact()
                        .secondary()
                        .label("重新生成解读")
                        .on_click(move |_, _, cx| {
                            on_explain_fresh(ev_id_regen.clone(), true, cx);
                        }),
                ),
            );
    } else {
        ai_layer = ai_layer
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("尚未生成 AI 解释，点击下方按钮由高速模型即时解读指标口径与局限性。"),
            )
            .child(
                Button::new("btn-ev-quick-explain")
                    .compact()
                    .primary()
                    .label("快速解读该证据")
                    .on_click(move |_, _, cx| on_explain(ev_id_gen.clone(), false, cx)),
            );
    }

    card = card.child(ai_layer);
    card
}

fn verification_color(status: EvidenceVerificationStatus) -> gpui_kit::Hsla {
    match status {
        EvidenceVerificationStatus::VerifiedFact => theme::status_ok(),
        EvidenceVerificationStatus::DeterministicCalc => theme::accent_text(),
        EvidenceVerificationStatus::UserAssumption => theme::text_secondary(),
        EvidenceVerificationStatus::ModelInferred => theme::text_secondary(),
        EvidenceVerificationStatus::NeedsReview => theme::status_err(),
    }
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

fn render_watchlist_scan_body(scan: &WatchlistScanArtifactContent) -> impl IntoElement {
    let mut container = div().w_full().min_w_0().flex().flex_col().gap_2p5().child(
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
            .gap_3()
            .text_xs()
            .font_family(theme::mono_font())
            .text_color(theme::text_secondary())
            .child(format!("生成模型: {}", scan.model))
            .child(format!("扫描标的: {} 只", scan.count.max(scan.items.len())))
            .when(!scan.generated_at.is_empty(), |el| {
                el.child(format!("扫描时间: {}", scan.generated_at))
            }),
    );

    for (idx, item) in scan.items.iter().enumerate() {
        let (signal_label, signal_color, signal_bg) = match item.sentiment.as_str() {
            "positive" => ("偏多", theme::status_ok(), theme::gain_bg()),
            "caution" => ("留意", theme::status_err(), theme::loss_bg()),
            _ => ("中性", theme::text_muted(), theme::bg_elevated()),
        };
        let change_color = match item.change_pct {
            Some(pct) if pct > 0.0 => theme::gain_color(),
            Some(pct) if pct < 0.0 => theme::loss_color(),
            _ => theme::text_secondary(),
        };

        container = container.child(
            div()
                .id(("wl-scan-row", idx))
                .w_full()
                .min_w_0()
                .p_3()
                .rounded_md()
                .bg(theme::bg_root())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .font_family(theme::mono_font())
                                        .text_color(theme::text_primary())
                                        .child(item.symbol.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .truncate()
                                        .child(item.display_name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_2p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .font_family(theme::mono_font())
                                        .text_color(theme::text_primary())
                                        .child(item.price_text.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .font_family(theme::mono_font())
                                        .text_color(change_color)
                                        .child(item.change_pct_text.clone()),
                                )
                                .child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(signal_bg)
                                        .border_1()
                                        .border_color(theme::border_subtle())
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(signal_color)
                                        .child(signal_label),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child(item.summary_text.clone()),
                )
                .when(!item.model_id.is_empty(), |el| {
                    el.child(
                        div()
                            .text_xs()
                            .font_family(theme::mono_font())
                            .text_color(theme::text_muted())
                            .child(format!("归因模型: {}", item.model_id)),
                    )
                }),
        );
    }

    container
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
