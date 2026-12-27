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
use folio_finance::{MarketRegion, currency_symbol};
use folio_sandbox::{EmittedMetrics, EmittedSeries, EmittedTable};
use folio_storage::{ArtifactRecord, EvidenceExplanationRecord, EvidenceRefRecord};

use crate::charts::series_chart::{SeriesChartHoverState, SeriesHoverCb, render_series_chart};
use crate::theme;

use super::json_view::{JsonActionCb, JsonViewState, render_json_viewer};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactSubTab {
    Report,
    Supporting,
    Evidence,
}

impl ArtifactSubTab {
    pub const ALL: [Self; 3] = [Self::Report, Self::Supporting, Self::Evidence];

    pub fn icon(&self) -> IconName {
        match self {
            Self::Report => IconName::FileText,
            Self::Supporting => IconName::Layers,
            Self::Evidence => IconName::ShieldCheck,
        }
    }
}

pub type SelectEvidenceCb = std::rc::Rc<Box<dyn Fn(String, &mut App)>>;
pub type ExplainEvidenceCb = std::rc::Rc<Box<dyn Fn(String, bool, &mut App)>>;
pub type JumpToSourceCb = std::rc::Rc<Box<dyn Fn(String, String, &mut Window, &mut App)>>;
pub type AskAgentCb = std::rc::Rc<Box<dyn Fn(String, &mut App)>>;
pub type SelectSupportingCb = std::rc::Rc<Box<dyn Fn(Option<String>, &mut App)>>;
pub type SelectArtifactSubTabCb = std::rc::Rc<Box<dyn Fn(ArtifactSubTab, &mut App)>>;

pub struct ArtifactViewProps<'a> {
    pub artifact: Option<&'a ArtifactRecord>,
    pub supporting_artifacts: &'a [ArtifactRecord],
    pub active_supporting_id: Option<&'a str>,
    pub active_sub_tab: ArtifactSubTab,
    pub json_view: &'a JsonViewState,
    pub series_hover: &'a SeriesChartHoverState,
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
    pub on_json_action: JsonActionCb,
    pub on_series_hover: SeriesHoverCb,
    pub on_select_supporting: SelectSupportingCb,
    pub on_select_sub_tab: SelectArtifactSubTabCb,
}

pub(crate) fn artifact_kind_short_label(kind: &str) -> &'static str {
    match kind {
        "research_report" => "报告",
        "quant_analysis" => "定量",
        "valuation_model" => "DCF",
        "comparison_table" => "对标",
        "chart_spec" => "图表",
        "dataset_ref" => "数据",
        _ => "产物",
    }
}

pub(crate) fn artifact_kind_full_label(kind: &str) -> &'static str {
    match kind {
        "research_report" => "投研报告",
        "quant_analysis" => "Python 定量分析",
        "valuation_model" => "DCF 估值模型",
        "comparison_table" => "同业对标表",
        "chart_spec" => "图表规格",
        "dataset_ref" => "行情数据集",
        _ => "研究产物",
    }
}

pub(crate) fn artifact_kind_icon(kind: &str) -> IconName {
    match kind {
        "research_report" => IconName::FileText,
        "quant_analysis" => IconName::Code,
        "valuation_model" => IconName::Calculator,
        "comparison_table" => IconName::Table,
        "chart_spec" => IconName::ChartCandlestick,
        "dataset_ref" => IconName::Database,
        _ => IconName::Bookmark,
    }
}

fn is_json_only_artifact(art: &ArtifactRecord) -> bool {
    art.markdown_body
        .as_deref()
        .is_none_or(|md| md.trim().is_empty())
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
                    .rounded_xl()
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
                            .text_center()
                            .child("请从左侧「产物」面板或右侧投研智能体卡片中选择任意报告，即可阅读完整结论与可验证证据链。"),
                    ),
            );
    };

    let art_title = art.title.clone();
    let art_sym = art
        .symbol
        .clone()
        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string());
    let ask_cb = actions.on_ask_agent.clone();
    let on_json_action = actions.on_json_action.clone();
    let on_batch_explain = actions.on_batch_explain;
    let on_export_markdown = actions.on_export_markdown;
    let on_select_supporting_list = actions.on_select_supporting.clone();
    let on_select_sub_tab = actions.on_select_sub_tab.clone();
    let supporting_count = props.supporting_artifacts.len();
    let evidence_count = props.evidences.len();

    let header_bar = div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .px_4()
        .py_2p5()
        .bg(theme::bg_surface())
        .border_b_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w(px(180.0))
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .truncate()
                        .child(art.title.clone()),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .truncate()
                        .child(format!(
                            "{art_sym} · {} · {supporting_count} 项过程产物 · {evidence_count} 条核验证据",
                            artifact_kind_full_label(&art.kind),
                        )),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .when(evidence_count > 0, |el| {
                    el.child(
                        Button::new("btn-art-batch-explain")
                            .compact()
                            .secondary()
                            .disabled(props.batch_explaining)
                            .label(if props.batch_explaining {
                                "解读中..."
                            } else {
                                "批量解读"
                            })
                            .on_click(move |_, _, cx| on_batch_explain(cx)),
                    )
                })
                .child(
                    Button::new("btn-art-export-md")
                        .compact()
                        .secondary()
                        .label("导出 MD")
                        .on_click(move |_, _, cx| on_export_markdown(cx)),
                )
                .child(
                    div()
                        .id("btn-art-ask-agent")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px_2p5()
                        .py_1()
                        .rounded_lg()
                        .cursor_pointer()
                        .bg(theme::button_surface())
                        .border_1()
                        .border_color(theme::border_subtle())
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
                                    "请针对研究报告「{art_title}」（标的 {art_sym}）复核关键结论，补充反方风险视角并检查证据链完整性。"
                                ),
                                cx,
                            );
                        })
                        .child(theme::icon_xs(IconName::Compass, theme::accent_text()))
                        .child("复核延展"),
                ),
        );

    let mut sub_tab_bar = div()
        .h(px(34.0))
        .w_full()
        .flex_shrink_0()
        .px_4()
        .bg(theme::bg_root())
        .border_b_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_stretch()
        .gap_1();

    for tab in ArtifactSubTab::ALL {
        let is_active = props.active_sub_tab == tab;
        let cb_tab = on_select_sub_tab.clone();
        let label = match tab {
            ArtifactSubTab::Report => "报告正文".to_string(),
            ArtifactSubTab::Supporting => format!("过程产物 ({supporting_count})"),
            ArtifactSubTab::Evidence => format!("证据链 ({evidence_count})"),
        };
        sub_tab_bar = sub_tab_bar.child(
            div()
                .id(("artifact-subtab", tab as usize))
                .h_full()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px_2p5()
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .font_weight(if is_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if is_active {
                    theme::text_primary()
                } else {
                    theme::text_secondary()
                })
                .border_b_2()
                .border_color(if is_active {
                    theme::accent_primary()
                } else {
                    theme::bg_root()
                })
                .hover(|s| s.text_color(theme::text_primary()))
                .active(|s| s.bg(theme::bg_active_tab()))
                .on_click(move |_, _, cx| cb_tab(tab, cx))
                .child(theme::icon_xs(
                    tab.icon(),
                    if is_active {
                        theme::accent_text()
                    } else {
                        theme::text_muted()
                    },
                ))
                .child(label)
                .when(tab == ArtifactSubTab::Evidence && props.batch_explaining, |el| {
                    el.child(Spinner::new().with_size(Size::XSmall))
                }),
        );
    }

    let main_content = match props.active_sub_tab {
        ArtifactSubTab::Report => render_artifact_doc_body(
            art,
            props.json_view,
            props.series_hover,
            on_json_action,
            actions.on_series_hover,
        )
        .into_any_element(),
        ArtifactSubTab::Supporting => {
            if props.supporting_artifacts.is_empty() {
                div()
                    .size_full()
                    .p_6()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px(420.0))
                            .p_6()
                            .rounded_xl()
                            .bg(theme::bg_surface())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .child(theme::icon_md(IconName::Layers, theme::text_muted()))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .child("当前报告没有独立的过程产物"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .text_center()
                                    .child("如智能体在生成本报告前输出过 JSON 行情数据、Python 定量分析等，将会在此按序聚合展示。"),
                            ),
                    )
                    .into_any_element()
            } else {
                let selected_sup = props
                    .active_supporting_id
                    .and_then(|sid| props.supporting_artifacts.iter().find(|s| s.id == sid))
                    .or_else(|| props.supporting_artifacts.first())
                    .expect("supporting_artifacts is non-empty");

                let mut sup_list = div()
                    .id("artifact-chain-list-scroll")
                    .w(px(252.0))
                    .h_full()
                    .flex_shrink_0()
                    .overflow_y_scrollbar()
                    .p_2()
                    .bg(theme::bg_sidebar())
                    .border_r_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap_1p5();

                for (idx, sup) in props.supporting_artifacts.iter().enumerate() {
                    let is_sel = sup.id == selected_sup.id;
                    let sup_id = sup.id.clone();
                    let cb_sup = on_select_supporting_list.clone();
                    let created_short: String = sup.created_at.chars().take(19).collect();
                    let kind_short = artifact_kind_short_label(&sup.kind).to_string();
                    let sym_label = sup
                        .symbol
                        .as_deref()
                        .unwrap_or(theme::EMPTY_VALUE)
                        .to_string();

                    sup_list = sup_list.child(
                        div()
                            .id(("chain-rail-item", idx))
                            .w_full()
                            .min_w_0()
                            .px_2p5()
                            .py_2()
                            .rounded_lg()
                            .cursor_pointer()
                            .bg(if is_sel {
                                theme::accent_bg()
                            } else {
                                theme::bg_surface()
                            })
                            .border_1()
                            .border_color(if is_sel {
                                theme::border_focus()
                            } else {
                                theme::border_subtle()
                            })
                            .hover(move |s| {
                                s.bg(if is_sel {
                                    theme::accent_bg()
                                } else {
                                    theme::bg_hover()
                                })
                            })
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .on_click(move |_, _, cx| cb_sup(Some(sup_id.clone()), cx))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1p5()
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .min_w_0()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_sel {
                                                theme::accent_text()
                                            } else {
                                                theme::text_primary()
                                            })
                                            .child(theme::icon_xs(
                                                artifact_kind_icon(&sup.kind),
                                                if is_sel {
                                                    theme::accent_text()
                                                } else {
                                                    theme::text_muted()
                                                },
                                            ))
                                            .child(format!("#{} {kind_short}", idx + 1)),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::text_muted())
                                            .child(sym_label),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_primary())
                                    .truncate()
                                    .child(sup.title.clone()),
                            )
                            .when(!created_short.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .font_family(theme::mono_font())
                                        .text_color(theme::text_muted())
                                        .child(created_short),
                                )
                            }),
                    );
                }

                let sup_meta_bar = div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .bg(theme::bg_surface())
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(140.0))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(theme::icon_xs(
                                artifact_kind_icon(&selected_sup.kind),
                                theme::accent_text(),
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text_primary())
                                    .truncate()
                                    .child(selected_sup.title.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .font_family(theme::mono_font())
                            .text_color(theme::text_muted())
                            .child(format!(
                                "{} · {}",
                                selected_sup.symbol.as_deref().unwrap_or(theme::EMPTY_VALUE),
                                artifact_kind_full_label(&selected_sup.kind),
                            )),
                    );

                let sup_detail = div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(sup_meta_bar)
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(theme::tab_switch_transition(
                                format!("artifact-sup-detail-{}", selected_sup.id),
                                render_artifact_doc_body(
                                    selected_sup,
                                    props.json_view,
                                    props.series_hover,
                                    on_json_action,
                                    actions.on_series_hover,
                                ),
                            )),
                    );

                div()
                    .size_full()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .child(sup_list)
                    .child(sup_detail)
                    .into_any_element()
            }
        }
        ArtifactSubTab::Evidence => {
            if props.evidences.is_empty() {
                div()
                    .size_full()
                    .p_6()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px(420.0))
                            .p_6()
                            .rounded_xl()
                            .bg(theme::bg_surface())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .child(theme::icon_md(IconName::ShieldCheck, theme::text_muted()))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .child("当前报告尚未关联独立的 EvidenceRef 核验证据"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .text_center()
                                    .child("当智能体引用行情接口或定量计算指标生成结论时，可溯源的核验证据将汇总在此供逐条审计。"),
                            ),
                    )
                    .into_any_element()
            } else {
                let selected_ev = props
                    .selected_evidence_id
                    .and_then(|id| props.evidences.iter().find(|e| e.id == id))
                    .or_else(|| props.evidences.first())
                    .expect("evidences is non-empty");

                let mut ev_list = div()
                    .id("artifact-ev-list-scroll")
                    .w(px(320.0))
                    .h_full()
                    .flex_shrink_0()
                    .overflow_y_scrollbar()
                    .p_2()
                    .bg(theme::bg_sidebar())
                    .border_r_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap_1p5();

                for (idx, ev) in props.evidences.iter().enumerate() {
                    let is_sel = ev.id == selected_ev.id;
                    let ev_id = ev.id.clone();
                    let cb = actions.on_select_evidence.clone();
                    let origin_label = origin_badge_label(ev);
                    let (verify_status, _) = audit_evidence_record(ev);
                    let has_exp = props.explanations.contains_key(&ev.id);
                    let formatted_val = format_evidence_value(ev);

                    ev_list = ev_list.child(
                        div()
                            .id(("ev-card", idx))
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .px_2p5()
                            .py_2()
                            .rounded_lg()
                            .cursor_pointer()
                            .bg(if is_sel {
                                theme::accent_bg()
                            } else {
                                theme::bg_surface()
                            })
                            .border_1()
                            .border_color(if is_sel {
                                theme::border_focus()
                            } else {
                                theme::border_subtle()
                            })
                            .hover(move |s| {
                                s.bg(if is_sel {
                                    theme::accent_bg()
                                } else {
                                    theme::bg_hover()
                                })
                            })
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
                                                    .py(px(1.0))
                                                    .rounded_full()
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
                                    .child(formatted_val),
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
                                        ev.period.as_deref().unwrap_or(theme::EMPTY_VALUE)
                                    )),
                            )
                            .when_some(ev.formula.clone(), |el, formula| {
                                el.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .truncate()
                                        .child(format!("公式: {formula}")),
                                )
                            }),
                    );
                }

                let ev_detail = div()
                    .id("artifact-ev-detail-scroll")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p_4()
                    .bg(theme::bg_root())
                    .child(theme::section_reveal_transition(
                        format!("artifact-ev-audit-{}", selected_ev.id),
                        render_selected_evidence_audit_card(
                            selected_ev,
                            props.explanations.get(&selected_ev.id),
                            props.explaining_evidence_id == Some(selected_ev.id.as_str()),
                            props.fast_model_label,
                            actions.on_explain_evidence,
                            actions.on_jump_to_source,
                            actions.on_ask_agent,
                        ),
                    ));

                div()
                    .size_full()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .child(ev_list)
                    .child(ev_detail)
                    .into_any_element()
            }
        }
    };

    div()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(theme::bg_root())
        .flex()
        .flex_col()
        .child(header_bar)
        .child(sub_tab_bar)
        .when_some(props.action_notice, |el, notice| {
            let notice_box = div()
                .flex_shrink_0()
                .mx_4()
                .mt_2p5()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .text_color(theme::text_secondary())
                .child(theme::icon_xs(IconName::Info, theme::accent_text()))
                .child(div().flex_1().min_w_0().child(notice.to_string()));
            el.child(theme::section_reveal_transition(
                format!("artifact-notice-{}", notice),
                notice_box,
            ))
        })
        .child(
            div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(theme::tab_switch_transition(
                    format!("artifact-subtab-panel-{}-{:?}", art.id, props.active_sub_tab),
                    main_content,
                )),
        )
}

fn render_artifact_doc_body(
    displayed_art: &ArtifactRecord,
    json_view: &JsonViewState,
    series_hover: &SeriesChartHoverState,
    on_json_action: JsonActionCb,
    on_series_hover: SeriesHoverCb,
) -> gpui_kit::AnyElement {
    let body_text = displayed_art
        .markdown_body
        .clone()
        .unwrap_or_else(|| format!("```json\n{}\n```", displayed_art.content_json));

    let quant_parsed = (displayed_art.kind == "quant_analysis")
        .then(|| serde_json::from_str::<QuantArtifactContent>(&displayed_art.content_json).ok())
        .flatten();
    let watchlist_scan_parsed = quant_parsed
        .is_none()
        .then(|| {
            serde_json::from_str::<WatchlistScanArtifactContent>(&displayed_art.content_json)
                .ok()
                .filter(|scan| scan.kind == "watchlist_fast_scan" && !scan.items.is_empty())
        })
        .flatten();
    let parsed_json_for_viewer = if quant_parsed.is_none()
        && watchlist_scan_parsed.is_none()
        && is_json_only_artifact(displayed_art)
    {
        json_view.prepared_json(&displayed_art.id, &displayed_art.content_json)
    } else {
        None
    };

    if let Some(prepared_json) = parsed_json_for_viewer {
        // JSON 查看器直接撑满剩余全部高度，所有滚动均发生在 JSON 预览窗口内部
        div()
            .flex_1()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .p_3()
            .flex()
            .flex_col()
            .child(render_json_viewer(
                format!("artifact-json-{}", displayed_art.id),
                prepared_json,
                &displayed_art.content_json,
                json_view,
                on_json_action,
            ))
            .into_any_element()
    } else {
        let mut body_container = div()
            .id("artifact-doc-scroll")
            .flex_1()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scrollbar()
            .p_4()
            .pr(px(16.0 + theme::SCROLLBAR_GUTTER_PX))
            .flex()
            .flex_col()
            .gap_3();
        if let Some(quant) = quant_parsed {
            body_container = body_container.child(render_quant_summary_strip(&quant));
            for m in &quant.metrics {
                body_container = body_container.child(render_quant_metrics_card(m));
            }
            for (s_idx, s) in quant.series.iter().enumerate() {
                body_container = body_container.child(render_series_chart(
                    format!("{}-s-{s_idx}", displayed_art.id),
                    s,
                    series_hover,
                    on_series_hover.clone(),
                ));
            }
            for (t_idx, t) in quant.tables.iter().enumerate() {
                body_container = body_container.child(render_quant_table(t_idx, t));
            }
            if !quant.stdout.trim().is_empty() || !quant.code.trim().is_empty() {
                body_container = body_container.child(theme::markdown_view(
                    gpui_kit::SharedString::from(format!("art-md-{}", displayed_art.id)),
                    body_text,
                ));
            }
        } else if let Some(scan) = watchlist_scan_parsed {
            body_container = body_container.child(render_watchlist_scan_body(&scan));
        } else {
            body_container = body_container.child(theme::markdown_view(
                gpui_kit::SharedString::from(format!("art-md-{}", displayed_art.id)),
                body_text,
            ));
        }
        body_container.into_any_element()
    }
}

fn render_selected_evidence_audit_card(
    ev: &EvidenceRefRecord,
    exp: Option<&EvidenceExplanationRecord>,
    is_explaining: bool,
    fast_model_label: &str,
    on_explain: ExplainEvidenceCb,
    on_jump: JumpToSourceCb,
    on_ask_agent: AskAgentCb,
) -> gpui_kit::AnyElement {
    let (status, note) = audit_evidence_record(ev);
    let ev_id_gen = ev.id.clone();
    let ev_id_regen = ev.id.clone();
    let sym_jump = ev.symbol.clone();
    let ep_jump = ev.endpoint.clone();
    let formatted_val = format_evidence_value(ev);
    let ask_prompt = format!(
        "请深度核查 {} 的证据「{}」（数值 {}，周期 {}，来源 {} / {}），分析其在当前研究结论中的关键假设与敏感性。",
        ev.symbol,
        ev.metric,
        formatted_val,
        ev.period.as_deref().unwrap_or(theme::EMPTY_VALUE),
        ev.source,
        ev.endpoint
    );

    let mut card = div()
        .w_full()
        .p_4()
        .rounded_xl()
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
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .min_w_0()
                                .child(theme::icon_xs(IconName::ShieldCheck, theme::accent_text()))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .truncate()
                                        .child(ev.metric.clone()),
                                ),
                        )
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::BOLD)
                                .font_family(theme::mono_font())
                                .text_color(theme::text_primary())
                                .child(formatted_val),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(theme::bg_elevated())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(verification_color(status))
                        .child(status.label_zh()),
                ),
        )
        .child(
            div()
                .p_3()
                .rounded_lg()
                .bg(theme::bg_root())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child(note),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x_4()
                        .gap_y_1()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(div().text_color(theme::text_muted()).child("标的"))
                                .child(div().text_color(theme::text_primary()).child(ev.symbol.clone())),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(div().text_color(theme::text_muted()).child("来源"))
                                .child(
                                    div()
                                        .text_color(theme::text_secondary())
                                        .child(format!("{} / {}", ev.source, ev.endpoint)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(div().text_color(theme::text_muted()).child("周期"))
                                .child(
                                    div()
                                        .text_color(theme::text_secondary())
                                        .child(ev.period.as_deref().unwrap_or(theme::EMPTY_VALUE).to_string()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(div().text_color(theme::text_muted()).child("采集"))
                                .child(
                                    div()
                                        .text_color(theme::text_secondary())
                                        .child(ev.retrieved_at.chars().take(19).collect::<String>()),
                                ),
                        ),
                )
                .when_some(ev.formula.clone(), |el, formula| {
                    el.child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(theme::bg_elevated())
                            .text_xs()
                            .font_family(theme::mono_font())
                            .text_color(theme::text_secondary())
                            .child(format!("公式: {formula}")),
                    )
                })
                .child(
                    div()
                        .pt_0p5()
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
    let model_name = exp
        .map(|e| e.model_id.as_str())
        .unwrap_or(fast_model_label)
        .to_string();
    let mut ai_layer = div()
        .pt_2()
        .border_t_1()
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
                        .flex_shrink_0()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .child("快速解读"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_right()
                        .text_color(theme::text_muted())
                        .truncate()
                        .child(model_name),
                ),
        );

    if is_explaining {
        ai_layer = ai_layer.child(theme::section_reveal_transition(
            format!("ev-ai-loading-{}", ev.id),
            div()
                .flex()
                .items_center()
                .gap_2()
                .py_1()
                .text_xs()
                .text_color(theme::text_muted())
                .child(Spinner::new().with_size(Size::XSmall))
                .child("正在生成解读..."),
        ));
    } else if let Some(exp_rec) = exp {
        let exp_body = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1p5()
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
                        .label("重新解读")
                        .on_click(move |_, _, cx| {
                            on_explain_fresh(ev_id_regen.clone(), true, cx);
                        }),
                ),
            );
        ai_layer = ai_layer.child(theme::section_reveal_transition(
            format!("ev-ai-result-{}-{}", ev.id, exp_rec.generated_at),
            exp_body,
        ));
    } else {
        ai_layer = ai_layer.child(
            div().flex().items_center().justify_start().pt_0p5().child(
                Button::new("btn-ev-quick-explain")
                    .compact()
                    .primary()
                    .label("快速解读该证据")
                    .on_click(move |_, _, cx| on_explain(ev_id_gen.clone(), false, cx)),
            ),
        );
    }

    card = card.child(ai_layer);
    card.into_any_element()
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
            .rounded_lg()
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
        let row_region = MarketRegion::detect(&item.symbol, None, None);
        let (signal_label, signal_color, signal_bg) = match item.sentiment.as_str() {
            "positive" => ("偏多", theme::status_ok(), theme::gain_bg()),
            "caution" => ("留意", theme::status_err(), theme::loss_bg()),
            _ => ("中性", theme::text_muted(), theme::bg_elevated()),
        };
        let change_color = match item.change_pct {
            Some(pct) if pct > 0.0 => theme::market_gain_color(row_region),
            Some(pct) if pct < 0.0 => theme::market_loss_color(row_region),
            _ => theme::text_secondary(),
        };
        let change_disp =
            if item.change_pct_text.starts_with('▲') || item.change_pct_text.starts_with('▼') {
                item.change_pct_text.clone()
            } else {
                match item.change_pct {
                    Some(pct) if pct >= 0.0 => format!("▲ {}", item.change_pct_text),
                    Some(_) => format!("▼ {}", item.change_pct_text),
                    None => item.change_pct_text.clone(),
                }
            };

        container = container.child(
            div()
                .id(("wl-scan-row", idx))
                .w_full()
                .min_w_0()
                .px_3()
                .py_2p5()
                .rounded_lg()
                .bg(theme::bg_surface())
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
                                        .text_right()
                                        .text_color(theme::text_primary())
                                        .child(item.price_text.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .font_family(theme::mono_font())
                                        .text_right()
                                        .text_color(change_color)
                                        .child(change_disp),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(signal_bg)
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

fn format_evidence_value(ev: &EvidenceRefRecord) -> String {
    let raw = ev.value_text.trim();
    if raw.is_empty() {
        return theme::EMPTY_VALUE.to_string();
    }
    let is_plain_number = raw
        .chars()
        .all(|c| c.is_ascii_digit() || c == '.' || c == '-');
    if is_plain_number && let Ok(v) = raw.parse::<f64>() {
        let abs = v.abs();
        let cur = ev.currency.as_deref().map(currency_symbol).unwrap_or("");
        if abs >= 1e12 {
            return format!("{cur}{:.2}T", v / 1e12);
        } else if abs >= 1e9 {
            return format!("{cur}{:.2}B", v / 1e9);
        } else if abs >= 1e6 {
            return format!("{cur}{:.2}M", v / 1e6);
        }
    }
    raw.to_string()
}

fn render_quant_summary_strip(quant: &QuantArtifactContent) -> impl IntoElement {
    div()
        .px_3()
        .py_1p5()
        .rounded_lg()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_wrap()
        .items_center()
        .gap_3()
        .text_xs()
        .font_family(theme::mono_font())
        .text_color(theme::text_secondary())
        .child(format!("耗时 {} ms", quant.duration_ms))
        .child(format!("RPC {} 次", quant.rpc_calls_used))
        .child(format!("证据 {} 条", quant.evidence_count))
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
                .min_w(px(136.0))
                .max_w_full()
                .overflow_hidden()
                .px_2p5()
                .py_1p5()
                .rounded_lg()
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
                        .text_right()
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
        .p_3()
        .rounded_xl()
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
        serde_json::Value::Null => theme::EMPTY_VALUE.to_string(),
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
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let container = div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .p_3()
        .rounded_xl()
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
                            "{} 行 (展示 {})",
                            t.total_rows,
                            t.rows.len().min(60)
                        )),
                ),
        );

    let col_count = t
        .columns
        .len()
        .max(t.rows.iter().map(|r| r.len()).max().unwrap_or(0));
    let mut rows = Vec::with_capacity(t.rows.len().min(60) + 1);

    let header_cells: Vec<crate::report_table::ReportTableCell> = (0..col_count)
        .map(|c_idx| {
            let text = t.columns.get(c_idx).cloned().unwrap_or_default();
            crate::report_table::ReportTableCell::header(text)
        })
        .collect();
    rows.push(header_cells);

    for row in t.rows.iter().take(60) {
        let cells: Vec<crate::report_table::ReportTableCell> = (0..col_count)
            .map(|c_idx| {
                let text = row
                    .get(c_idx)
                    .map(format_quant_cell)
                    .unwrap_or_else(|| theme::EMPTY_VALUE.to_string());
                crate::report_table::ReportTableCell::plain(text)
            })
            .collect();
        rows.push(cells);
    }

    let mut hasher = DefaultHasher::new();
    "quant-table".hash(&mut hasher);
    table_idx.hash(&mut hasher);
    t.title.hash(&mut hasher);
    rows.len().hash(&mut hasher);
    col_count.hash(&mut hasher);
    if let Some(first_row) = rows.first() {
        for c in first_row {
            c.text.hash(&mut hasher);
        }
    }
    if rows.len() > 1
        && let Some(last_row) = rows.last()
    {
        for c in last_row {
            c.text.hash(&mut hasher);
        }
    }
    let table_id = hasher.finish();

    let table_data = crate::report_table::ReportTableData::new(table_id, Vec::new(), rows);
    container.child(crate::report_table::ReportTableElement::new(table_data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_evidence_value_compacts_large_plain_numbers() {
        let make_ev = |val: &str, cur: Option<&str>| EvidenceRefRecord {
            id: "e1".to_string(),
            artifact_id: "a1".to_string(),
            symbol: "NVDA".to_string(),
            metric: "fcf".to_string(),
            value_text: val.to_string(),
            currency: cur.map(ToString::to_string),
            period: None,
            fiscal_year: None,
            formula: None,
            source: "DCF".to_string(),
            endpoint: "calc".to_string(),
            retrieved_at: String::new(),
        };

        assert_eq!(
            format_evidence_value(&make_ev("72000000000", Some("USD"))),
            "$72.00B"
        );
        assert_eq!(
            format_evidence_value(&make_ev("1500000", Some("CNY"))),
            "¥1.50M"
        );
        assert_eq!(
            format_evidence_value(&make_ev("74.91", Some("USD"))),
            "74.91"
        );
        assert_eq!(
            format_evidence_value(&make_ev("$158.37 (+2.03%)", Some("USD"))),
            "$158.37 (+2.03%)"
        );
        assert_eq!(
            format_evidence_value(&make_ev("", None)),
            theme::EMPTY_VALUE
        );
    }
}
