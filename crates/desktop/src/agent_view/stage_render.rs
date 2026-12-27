use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, ParentElement, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Window,
    assets::IconName,
    component::InteractiveElementExt as _,
    component::button::{Button, ButtonVariants as _},
    component::scroll::ScrollableElement,
    component::spinner::Spinner,
    component::tooltip::Tooltip,
    component::{Sizable as _, Size},
    div,
    prelude::FluentBuilder as _,
    px, relative,
};
use rust_decimal::prelude::ToPrimitive;

use folio_agent::{
    ApprovalDecision, ApprovalRequest, ArtifactSummary, PlanStepStatus, ResearchPlan,
    ResearchSkill, TokenUsage,
};
use folio_finance::{
    Candle, EvidenceRef, MarketRegion, Quote, TechnicalIndicatorsSnapshot, currency_symbol,
    localized_display_name,
};
use folio_sandbox::KernelStateSnapshot;
use folio_storage::{ArtifactRecord, SessionRecord, SessionStatus, WorkspaceFileRecord};

use crate::theme;
use crate::workspace::artifact_view::{
    ArtifactViewActions, ArtifactViewProps, artifact_kind_full_label, artifact_kind_icon,
    artifact_kind_short_label, render_artifact_view,
};
use crate::workspace::json_view::{JsonActionCb, JsonViewAction, JsonViewState, render_json_viewer};

use super::stage_state::{
    AgentStageKind, AgentStageState, AgentStageStep, AgentStageStepStatus, LoadedStageArtifact,
    format_bytes_human, format_token_count, skill_default_prompt, skill_icon, skill_zh_name,
    stage_step_status_label, tool_display_name, tool_icon,
};

pub type SelectStepCb = Rc<Box<dyn Fn(String, &mut App)>>;
pub type OpenSymbolInTerminalCb = Rc<Box<dyn Fn(String, &mut Window, &mut App)>>;
pub type OpenStageArtifactCb = Rc<Box<dyn Fn(String, String, String, Option<String>, &mut App)>>;
pub type RetryArtifactCb = Rc<Box<dyn Fn(String, &mut App)>>;
pub type SelectStageSessionCb = Rc<Box<dyn Fn(String, &mut App)>>;
pub type TriggerSkillCb = Rc<Box<dyn Fn(String, String, &mut App)>>;
pub type ToolJsonActionCb = Rc<Box<dyn Fn(String, JsonViewAction, &mut App)>>;
pub type ResolveStageApprovalCb = Rc<Box<dyn Fn(String, ApprovalDecision, &mut App)>>;

/// Stage 行情预览步骤使用的标的行情快照。
pub struct StageChartSnapshot<'a> {
    pub symbol: &'a str,
    pub quote: Option<&'a Quote>,
    pub indicators: Option<&'a TechnicalIndicatorsSnapshot>,
    pub candles: &'a [Candle],
}

/// `render_agent_stage` 渲染所需的全部只读视图属性。
pub struct AgentStageViewProps<'a> {
    pub stage: &'a AgentStageState,
    pub is_running: bool,
    pub active_symbol: Option<&'a str>,
    pub provider_label: &'a str,
    pub active_primary_model: &'a str,
    pub fast_model_label: &'a str,
    pub budget_tool_calls_limit: u32,
    pub budget_tokens_limit: u64,
    pub kernel_state: Option<&'a KernelStateSnapshot>,
    pub workspace_files: &'a [WorkspaceFileRecord],
    pub skills: &'a [ResearchSkill],
    pub recent_sessions: &'a [SessionRecord],
    pub recent_artifacts: &'a [ArtifactRecord],
    pub chart_snapshot: Option<StageChartSnapshot<'a>>,
    pub stepper_scroll_handle: &'a ScrollHandle,
}

/// `render_agent_stage` 交互回调集合。
pub struct AgentStageActions {
    pub on_select_step: SelectStepCb,
    pub on_resume_live: Box<dyn Fn(&mut App)>,
    pub on_open_in_terminal: Option<OpenSymbolInTerminalCb>,
    pub on_open_artifact: OpenStageArtifactCb,
    pub on_retry_artifact: RetryArtifactCb,
    pub on_select_session: SelectStageSessionCb,
    pub on_trigger_skill: TriggerSkillCb,
    pub on_tool_json_action: ToolJsonActionCb,
    pub on_tool_args_json_action: ToolJsonActionCb,
    pub on_resolve_approval: ResolveStageApprovalCb,
    pub artifact_actions: ArtifactViewActions,
}

/// 渲染 Folio Agent 视图的右侧信息呈现侧边栏（Agent Stage）。
pub fn render_agent_stage(
    props: AgentStageViewProps<'_>,
    actions: AgentStageActions,
) -> impl IntoElement + use<> {
    let AgentStageActions {
        on_select_step,
        on_resume_live,
        on_open_in_terminal,
        on_open_artifact,
        on_retry_artifact,
        on_select_session,
        on_trigger_skill,
        on_tool_json_action,
        on_tool_args_json_action,
        on_resolve_approval,
        artifact_actions,
    } = actions;

    let mut root = div()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(theme::bg_root())
        .flex()
        .flex_col();

    if props.stage.steps.is_empty() {
        root = root
            .child(render_idle_header(&props))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(theme::stage_switch_transition(
                        "stage-body-anim-idle",
                        render_idle_workbench(
                            &props,
                            on_trigger_skill,
                            on_select_session,
                            on_open_artifact,
                        ),
                    )),
            );
        return root;
    }

    let Some(active_step) = props.stage.active_step() else {
        return root;
    };

    root = root.child(render_stage_header(
        active_step,
        props.stage.step_count(),
        props.stage.follow_live,
        props.is_running,
        props.active_symbol,
        on_resume_live,
        on_open_in_terminal.clone(),
    ));

    root = root.child(render_stepper(
        props.stage.steps(),
        active_step.id.as_str(),
        props.stepper_scroll_handle,
        on_select_step,
    ));

    let body = match &active_step.kind {
        AgentStageKind::Plan { plan } => render_plan_body(plan, active_step.status),
        AgentStageKind::Thinking { text, finished } => render_thinking_body(text, *finished),
        AgentStageKind::ToolExecution {
            tool_name,
            args,
            args_raw,
            args_json_view,
            summary,
            succeeded,
            duration_ms,
            evidence,
            artifact_ids,
            structured_data_raw,
            json_view,
            ..
        } => render_tool_execution_body(
            &active_step.id,
            active_step.status,
            tool_name,
            args,
            args_raw.as_deref(),
            args_json_view,
            summary.as_deref(),
            *succeeded,
            *duration_ms,
            evidence,
            artifact_ids,
            structured_data_raw.as_deref(),
            json_view,
            props.kernel_state,
            on_tool_json_action,
            on_tool_args_json_action,
            on_open_artifact,
        ),
        AgentStageKind::Artifact {
            artifact_id,
            title,
            kind,
            symbol,
            evidence_count,
        } => render_artifact_body(
            props.stage,
            props.fast_model_label,
            artifact_id,
            title,
            kind,
            symbol.as_deref(),
            *evidence_count,
            on_retry_artifact,
            artifact_actions,
        ),
        AgentStageKind::ChartPreview { symbol, indicators } => render_chart_preview_body(
            symbol,
            indicators,
            props.chart_snapshot.as_ref(),
            on_open_in_terminal,
        ),
        AgentStageKind::Approval { request, decision } => render_approval_body(
            request,
            *decision,
            on_resolve_approval,
        ),
        AgentStageKind::Status {
            stage,
            message,
            retry_attempt,
            retry_max_attempts,
        } => render_status_body(
            stage,
            message,
            *retry_attempt,
            *retry_max_attempts,
            active_step.status,
        ),
        AgentStageKind::Synthesis {
            text,
            streaming,
            error,
            error_code,
            error_retryable,
            cancelled,
            artifacts,
            usage,
        } => render_synthesis_body(
            &active_step.id,
            text,
            *streaming,
            error.as_deref(),
            error_code.as_deref(),
            *error_retryable,
            *cancelled,
            artifacts,
            usage,
            on_open_artifact,
        ),
    };

    root.child(
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(theme::stage_switch_transition(
                SharedString::from(format!("stage-body-anim-{}", active_step.id)),
                body,
            )),
    )
}

fn render_idle_header(props: &AgentStageViewProps<'_>) -> AnyElement {
    let idle_model_label = if props.provider_label.contains(props.active_primary_model) {
        props.provider_label.to_string()
    } else {
        format!("{} · {}", props.provider_label, props.active_primary_model)
    };
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .px_4()
        .py_2p5()
        .bg(theme::bg_surface())
        .border_b_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(theme::icon_sm(IconName::Cpu, theme::accent_text()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .truncate()
                        .child("Agent 投研工作台"),
                )
                .child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(theme::bg_elevated())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .whitespace_nowrap()
                        .child(if props.is_running {
                            "任务启动中"
                        } else {
                            "待命"
                        }),
                ),
        )
        .child(
            div()
                .min_w_0()
                .text_xs()
                .font_family(theme::mono_font())
                .text_color(theme::text_muted())
                .truncate()
                .child(idle_model_label),
        )
        .into_any_element()
}

fn render_idle_workbench(
    props: &AgentStageViewProps<'_>,
    on_trigger_skill: TriggerSkillCb,
    on_select_session: SelectStageSessionCb,
    on_open_artifact: OpenStageArtifactCb,
) -> AnyElement {
    let tool_used = props.stage.usage.tool_calls_used;
    let tool_limit = props.budget_tool_calls_limit;
    let tok_used = props.stage.usage.total_tokens;
    let tok_limit = props.budget_tokens_limit;

    let kernel_label = match props.kernel_state {
        Some(ks) if ks.busy => "运行中".to_string(),
        Some(ks) if ks.alive => format!(
            "就绪 · Cell #{} · {} 个变量",
            ks.cell_index,
            ks.variables.len()
        ),
        Some(_) => "未启动 (按需拉起)".to_string(),
        None => "按需启动".to_string(),
    };

    let kernel_mem = match props.kernel_state {
        Some(ks) if ks.alive => format!(
            "{} / {} MB",
            format_bytes_human(ks.memory_bytes as u64),
            ks.memory_limit_mb
        ),
        Some(ks) => format!("上限 {} MB", ks.memory_limit_mb),
        None => "Wasm 隔离沙箱".to_string(),
    };

    let status_grid = div()
        .w_full()
        .flex()
        .flex_wrap()
        .gap_2p5()
        .child(render_status_tile(
            IconName::Cpu,
            "主力投研模型",
            props.active_primary_model.to_string(),
            format!("快速模型: {}", props.fast_model_label),
            theme::accent_text(),
        ))
        .child(render_status_tile(
            IconName::SlidersHorizontal,
            "单会话预算配额",
            format!("{tool_used}/{tool_limit} 工具调用"),
            format!(
                "Token: {} / {}",
                format_token_count(tok_used),
                format_token_count(tok_limit)
            ),
            theme::text_primary(),
        ))
        .child(render_status_tile(
            IconName::Terminal,
            "Python 沙箱内核",
            kernel_label,
            kernel_mem,
            if props.kernel_state.is_some_and(|ks| ks.alive) {
                theme::status_ok()
            } else {
                theme::text_secondary()
            },
        ))
        .child(render_status_tile(
            IconName::Database,
            "已导入工作区资料",
            format!("{} 个文件", props.workspace_files.len()),
            if props.workspace_files.is_empty() {
                "支持拖入 CSV / PDF / JSON / MD".to_string()
            } else {
                let total: u64 = props
                    .workspace_files
                    .iter()
                    .map(|f| f.size_bytes.max(0) as u64)
                    .sum();
                format!("合计大小 {}", format_bytes_human(total))
            },
            theme::text_primary(),
        ));

    // 已加载投研技能卡片网格
    let skills_section = if props.skills.is_empty() {
        div().into_any_element()
    } else {
        let mut grid = div().w_full().flex().flex_wrap().gap_2p5();
        for skill in props.skills {
            let sid = skill.id.clone();
            let sname = skill_zh_name(&skill.id, &skill.name).to_string();
            let sdesc = skill.description.clone();
            let prompt = skill_default_prompt(&skill.id, &sname);
            let trigger_cb = on_trigger_skill.clone();
            let tip = format!("点击发起「{sname}」任务");
            grid = grid.child(
                div()
                    .id(format!("stage-skill-{}", sid))
                    .flex_1()
                    .min_w(px(210.0))
                    .min_h(px(96.0))
                    .p_3()
                    .rounded_xl()
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_elevated()).border_color(theme::border_focus()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_click(move |_, _, cx| trigger_cb(sid.clone(), prompt.clone(), cx))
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
                                    .gap_2()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .w(px(22.0))
                                            .h(px(22.0))
                                            .rounded_md()
                                            .bg(theme::bg_elevated())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(theme::icon_xs(
                                                skill_icon(&skill.id),
                                                theme::accent_text(),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .truncate()
                                            .child(sname),
                                    ),
                            )
                            .child(theme::icon_xs(IconName::ChevronRight, theme::text_muted())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .line_height(px(17.0))
                            .child(sdesc),
                    ),
            );
        }
        render_section_block(
            IconName::BookOpen,
            &format!("已加载投研技能 ({})", props.skills.len()),
            Some("点击任意卡片即可在左侧对话栏发起对应研究任务"),
            grid.into_any_element(),
        )
    };

    // 最近会话与最近产物双栏
    let sessions_col = {
        let mut list = div().w_full().flex().flex_col().gap_1p5();
        if props.recent_sessions.is_empty() {
            list = list.child(render_muted_empty("暂无历史研究会话，发送首条消息即可开始"));
        } else {
            for sess in props.recent_sessions.iter().take(6) {
                let sid = sess.id.clone();
                let select_cb = on_select_session.clone();
                let status = SessionStatus::parse(&sess.status);
                let (status_label, status_color) = match status {
                    SessionStatus::Idle => ("空闲", theme::text_muted()),
                    SessionStatus::Running => ("运行中", theme::accent_text()),
                    SessionStatus::Completed => ("已完成", theme::status_ok()),
                    SessionStatus::Failed => ("失败", theme::status_err()),
                    SessionStatus::Cancelled => ("已取消", theme::text_muted()),
                    SessionStatus::Interrupted => ("已中断", theme::status_err()),
                };
                list = list.child(
                    div()
                        .id(format!("stage-recent-sess-{}", sid))
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_xl()
                        .bg(theme::bg_surface())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_elevated()).border_color(theme::border_strong()))
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .on_click(move |_, _, cx| select_cb(sid.clone(), cx))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .truncate()
                                        .child(sess.title.clone()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_xs()
                                        .font_family(theme::mono_font())
                                        .text_color(theme::text_muted())
                                        .truncate()
                                        .child(format!(
                                            "{} 工具 · {} tok",
                                            sess.tool_calls_used,
                                            format_token_count(sess.tokens_used.max(0) as u64)
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .bg(theme::bg_elevated())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .text_xs()
                                .text_color(status_color)
                                .whitespace_nowrap()
                                .child(status_label),
                        ),
                );
            }
        }
        render_section_block(
            IconName::Layers,
            "最近研究会话",
            None,
            list.into_any_element(),
        )
    };

    let artifacts_col = {
        let mut list = div().w_full().flex().flex_col().gap_1p5();
        if props.recent_artifacts.is_empty() {
            list = list.child(render_muted_empty("暂无已落盘研究产物，运行分析后自动归档"));
        } else {
            for art in props.recent_artifacts.iter().take(6) {
                let art_id = art.id.clone();
                let art_title = art.title.clone();
                let art_kind = art.kind.clone();
                let art_sym = art.symbol.clone();
                let open_cb = on_open_artifact.clone();
                list = list.child(
                    div()
                        .id(format!("stage-recent-art-{}", art_id))
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_xl()
                        .bg(theme::bg_surface())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_elevated()).border_color(theme::border_strong()))
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .on_click(move |_, _, cx| {
                            open_cb(
                                art_id.clone(),
                                art_title.clone(),
                                art_kind.clone(),
                                art_sym.clone(),
                                cx,
                            );
                        })
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .child(theme::icon_xs(
                                            artifact_kind_icon(&art.kind),
                                            theme::accent_text(),
                                        )),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .overflow_hidden()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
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
                                                    "{}{}",
                                                    artifact_kind_full_label(&art.kind),
                                                    art.symbol
                                                        .as_deref()
                                                        .map(|s| format!(" · {s}"))
                                                        .unwrap_or_default()
                                                )),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .child(theme::icon_xs(IconName::ChevronRight, theme::text_muted())),
                        ),
                );
            }
        }
        render_section_block(
            IconName::Bookmark,
            "最近研究产物",
            None,
            list.into_any_element(),
        )
    };

    let bottom_columns = div()
        .w_full()
        .flex()
        .flex_wrap()
        .gap_3()
        .child(div().flex_1().min_w(px(260.0)).overflow_hidden().child(sessions_col))
        .child(div().flex_1().min_w(px(260.0)).overflow_hidden().child(artifacts_col));

    div()
        .id("agent-stage-idle-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .p_4()
        .pr(px(16.0 + theme::SCROLLBAR_GUTTER_PX))
        .flex()
        .flex_col()
        .gap_4()
        .child(status_grid)
        .child(skills_section)
        .child(bottom_columns)
        .into_any_element()
}

fn render_status_tile(
    icon: IconName,
    label: &str,
    value: String,
    sub: String,
    value_color: gpui_kit::Hsla,
) -> AnyElement {
    div()
        .flex_1()
        .min_w(px(190.0))
        .p_3p5()
        .rounded_xl()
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
                .gap_1p5()
                .child(theme::icon_xs(icon, theme::text_muted()))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .truncate()
                        .child(label.to_string()),
                ),
        )
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .font_family(theme::mono_font())
                .text_color(value_color)
                .truncate()
                .child(value),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme::text_secondary())
                .truncate()
                .child(sub),
        )
        .into_any_element()
}

fn render_stage_header(
    step: &AgentStageStep,
    total_steps: usize,
    follow_live: bool,
    is_running: bool,
    fallback_symbol: Option<&str>,
    on_resume_live: Box<dyn Fn(&mut App)>,
    on_open_in_terminal: Option<OpenSymbolInTerminalCb>,
) -> AnyElement {
    let status_badge = render_status_badge(step.status);
    let terminal_symbol = match &step.kind {
        AgentStageKind::Artifact { symbol, .. } => symbol.as_deref().or(fallback_symbol),
        AgentStageKind::ChartPreview { symbol, .. } => Some(symbol.as_str()),
        _ => None,
    }
    .map(|s| s.to_string());

    let mut right = div().flex().items_center().gap_2().flex_shrink_0();

    if let (Some(sym), Some(open_cb)) = (terminal_symbol, on_open_in_terminal) {
        let sym_btn = sym.clone();
        right = right.child(
            Button::new("stage-open-in-terminal")
                .compact()
                .secondary()
                .label("在行情终端打开")
                .on_click(move |_, window, cx| open_cb(sym_btn.clone(), window, cx)),
        );
    }

    if follow_live {
        right = right.child(
            div()
                .px_2p5()
                .py_1()
                .rounded_full()
                .bg(theme::accent_bg())
                .border_1()
                .border_color(theme::border_focus())
                .flex()
                .items_center()
                .gap_1p5()
                .child(if is_running {
                    Spinner::new()
                        .with_size(Size::XSmall)
                        .color(theme::accent_text())
                        .into_any_element()
                } else {
                    theme::icon_xs(IconName::Activity, theme::accent_text()).into_any_element()
                })
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::accent_text())
                        .whitespace_nowrap()
                        .child("实时跟随"),
                ),
        );
    } else {
        right = right.child(
            Button::new("stage-resume-live")
                .compact()
                .primary()
                .label("回到最新 (Live)")
                .on_click(move |_, _, cx| on_resume_live(cx)),
        );
    }

    div()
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
                .flex()
                .items_center()
                .gap_2()
                .child(theme::icon_sm(step.step_icon(), theme::accent_text()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .truncate()
                        .child(step.title.clone()),
                )
                .child(status_badge)
                .child(
                    div()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_muted())
                        .whitespace_nowrap()
                        .child(format!("{}/{total_steps}", step.index)),
                ),
        )
        .child(right)
        .into_any_element()
}

fn render_status_badge(status: AgentStageStepStatus) -> AnyElement {
    let label = stage_step_status_label(status);
    let (fg, bg) = match status {
        AgentStageStepStatus::Running => (theme::accent_text(), theme::accent_bg()),
        AgentStageStepStatus::Succeeded => (theme::status_ok(), theme::bg_elevated()),
        AgentStageStepStatus::Failed => (theme::status_err(), theme::bg_elevated()),
        AgentStageStepStatus::Cancelled | AgentStageStepStatus::Pending => {
            (theme::text_muted(), theme::bg_elevated())
        }
    };
    div()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(bg)
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .when(status == AgentStageStepStatus::Running, |el| {
            el.child(
                Spinner::new()
                    .with_size(Size::XSmall)
                    .color(theme::accent_text()),
            )
        })
        .child(
            div()
                .text_xs()
                .text_color(fg)
                .whitespace_nowrap()
                .child(label),
        )
        .into_any_element()
}

fn render_stepper(
    steps: &[AgentStageStep],
    active_step_id: &str,
    scroll_handle: &ScrollHandle,
    on_select_step: SelectStepCb,
) -> AnyElement {
    let mut row = div()
        .id("agent-stage-stepper")
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .px_3()
        .py_2()
        .bg(theme::bg_sidebar())
        .border_b_1()
        .border_color(theme::border_subtle())
        .overflow_x_scroll()
        .lock_scroll_axis()
        .track_scroll(scroll_handle)
        .flex()
        .items_center()
        .gap_1p5();

    for step in steps {
        let is_active = step.id == active_step_id;
        let step_id = step.id.clone();
        let cb = on_select_step.clone();
        let indicator = match step.status {
            AgentStageStepStatus::Running => Spinner::new()
                .with_size(Size::XSmall)
                .color(theme::accent_text())
                .into_any_element(),
            AgentStageStepStatus::Succeeded => {
                theme::icon_xs(IconName::Check, theme::status_ok()).into_any_element()
            }
            AgentStageStepStatus::Failed => {
                theme::icon_xs(IconName::CircleAlert, theme::status_err()).into_any_element()
            }
            AgentStageStepStatus::Cancelled => {
                theme::icon_xs(IconName::CircleX, theme::text_muted()).into_any_element()
            }
            AgentStageStepStatus::Pending => {
                theme::icon_xs(step.step_icon(), theme::text_muted()).into_any_element()
            }
        };
        let tip = format!("{}. {} ({})", step.index, step.title, stage_step_status_label(step.status));
        // Identity Motif #1: 统一 border_1()，选中态用 accent_bg + border_focus，避免宽度跳动
        row = row.child(
            div()
                .id(format!("stage-pill-{}", step.id))
                .flex_shrink_0()
                .h(px(28.0))
                .px_2p5()
                .rounded_lg()
                .border_1()
                .bg(if is_active {
                    theme::accent_bg()
                } else {
                    theme::bg_surface()
                })
                .border_color(if is_active {
                    theme::border_focus()
                } else {
                    theme::border_subtle()
                })
                .cursor_pointer()
                .hover(|s| {
                    if is_active {
                        s
                    } else {
                        s.bg(theme::bg_hover()).border_color(theme::border_strong())
                    }
                })
                .active(|s| s.bg(theme::bg_active_tab()))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .flex()
                .items_center()
                .gap_1p5()
                .on_click(move |_, _, cx| cb(step_id.clone(), cx))
                .child(indicator)
                .child(
                    div()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(if is_active {
                            theme::accent_text()
                        } else {
                            theme::text_muted()
                        })
                        .child(format!("{}.", step.index)),
                )
                .child(
                    div()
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
                        .whitespace_nowrap()
                        .child(step.short_label.clone()),
                ),
        );
    }

    row.into_any_element()
}

fn render_plan_body(plan: &ResearchPlan, overall_status: AgentStageStepStatus) -> AnyElement {
    let total = plan.steps.len();
    let done_count = plan
        .steps
        .iter()
        .filter(|s| matches!(s.status, PlanStepStatus::Done | PlanStepStatus::Skipped))
        .count();
    let ratio = if total == 0 {
        0.0
    } else {
        (done_count as f32 / total as f32).clamp(0.0, 1.0)
    };

    let mut steps_list = div().w_full().flex().flex_col().gap_2();
    for (idx, step) in plan.steps.iter().enumerate() {
        let (icon_el, status_text, status_color) = match step.status {
            PlanStepStatus::InProgress => (
                Spinner::new()
                    .with_size(Size::XSmall)
                    .color(theme::accent_text())
                    .into_any_element(),
                "进行中",
                theme::accent_text(),
            ),
            PlanStepStatus::Done => (
                theme::icon_xs(IconName::Check, theme::status_ok()).into_any_element(),
                "已完成",
                theme::status_ok(),
            ),
            PlanStepStatus::Failed => (
                theme::icon_xs(IconName::CircleAlert, theme::status_err()).into_any_element(),
                "失败",
                theme::status_err(),
            ),
            PlanStepStatus::Skipped => (
                theme::icon_xs(IconName::ChevronRight, theme::text_muted()).into_any_element(),
                "已跳过",
                theme::text_muted(),
            ),
            PlanStepStatus::Pending => (
                theme::icon_xs(IconName::Square, theme::text_muted()).into_any_element(),
                "待执行",
                theme::text_muted(),
            ),
        };
        let is_active = step.status == PlanStepStatus::InProgress;
        steps_list = steps_list.child(
            div()
                .w_full()
                .p_3()
                .rounded_xl()
                .border_1()
                .bg(if is_active {
                    theme::accent_bg()
                } else {
                    theme::bg_surface()
                })
                .border_color(if is_active {
                    theme::border_focus()
                } else {
                    theme::border_subtle()
                })
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(icon_el)
                                .child(
                                    div()
                                        .text_xs()
                                        .font_family(theme::mono_font())
                                        .text_color(theme::text_muted())
                                        .child(format!("{:02}", idx + 1)),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .truncate()
                                        .child(step.title.clone()),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(status_color)
                                .whitespace_nowrap()
                                .child(status_text),
                        ),
                )
                .when_some(step.detail.as_ref(), |el, detail| {
                    el.child(
                        div()
                            .pl_6()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .line_height(px(18.0))
                            .child(detail.clone()),
                    )
                }),
        );
    }

    let summary_card = div()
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
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(theme::icon_xs(IconName::Layers, theme::accent_text()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(if plan.goal.trim().is_empty() {
                                    "研究任务执行计划".to_string()
                                } else {
                                    plan.goal.clone()
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when_some(plan.task_type.as_ref(), |el, tt| {
                            el.child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .text_xs()
                                    .text_color(theme::accent_text())
                                    .child(skill_zh_name(tt, tt).to_string()),
                            )
                        })
                        .child(
                            div()
                                .text_xs()
                                .font_family(theme::mono_font())
                                .text_color(theme::text_secondary())
                                .child(format!(
                                    "{done_count}/{total} · {}",
                                    stage_step_status_label(overall_status)
                                )),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(6.0))
                .rounded_full()
                .bg(theme::bg_elevated())
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(ratio))
                        .rounded_full()
                        .bg(if overall_status == AgentStageStepStatus::Failed {
                            theme::status_err()
                        } else {
                            theme::accent_primary()
                        }),
                ),
        );

    wrap_scroll_body(
        "stage-plan-scroll",
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(summary_card)
            .child(steps_list),
    )
}

fn render_thinking_body(text: &str, finished: bool) -> AnyElement {
    let char_count = text.chars().count();
    let header = div()
        .w_full()
        .px_3p5()
        .py_2p5()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(if finished {
                    theme::icon_xs(IconName::Brain, theme::text_muted()).into_any_element()
                } else {
                    Spinner::new()
                        .with_size(Size::XSmall)
                        .color(theme::accent_text())
                        .into_any_element()
                })
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(if finished {
                            "模型推理过程已完成"
                        } else {
                            "正在流式输出推理过程"
                        }),
                ),
        )
        .child(
            div()
                .text_xs()
                .font_family(theme::mono_font())
                .text_color(theme::text_muted())
                .child(format!("{char_count} 字")),
        );

    let body = div()
        .w_full()
        .p_4()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .text_sm()
        .text_color(theme::text_secondary())
        .line_height(px(22.0))
        .child(if text.trim().is_empty() {
            "等待推理内容...".to_string()
        } else {
            text.to_string()
        });

    wrap_scroll_body(
        "stage-thinking-scroll",
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(header)
            .child(body),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_tool_execution_body(
    step_id: &str,
    status: AgentStageStepStatus,
    tool_name: &str,
    args: &serde_json::Value,
    args_raw: Option<&str>,
    args_json_view: &JsonViewState,
    summary: Option<&str>,
    succeeded: Option<bool>,
    duration_ms: Option<u64>,
    evidence: &[EvidenceRef],
    artifact_ids: &[String],
    structured_data_raw: Option<&str>,
    json_view: &JsonViewState,
    kernel_state: Option<&KernelStateSnapshot>,
    on_tool_json_action: ToolJsonActionCb,
    on_tool_args_json_action: ToolJsonActionCb,
    on_open_artifact: OpenStageArtifactCb,
) -> AnyElement {
    let duration_label = duration_ms
        .map(|ms| {
            if ms >= 1000 {
                format!("{:.2}s", ms as f64 / 1000.0)
            } else {
                format!("{ms}ms")
            }
        })
        .unwrap_or_else(|| "执行中".to_string());

    let meta_card = div()
        .w_full()
        .p_3()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(theme::icon_sm(tool_icon(tool_name), theme::accent_text()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(tool_display_name(tool_name).to_string()),
                )
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded_md()
                        .bg(theme::bg_elevated())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_muted())
                        .child(tool_name.to_string()),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(render_status_badge(status))
                .child(
                    div()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_secondary())
                        .text_right()
                        .child(duration_label),
                ),
        );

    let has_tall_upper = !evidence.is_empty()
        || (tool_name == "run_python_analysis" && kernel_state.is_some())
        || !artifact_ids.is_empty();
    let owned_args_raw = if args_raw.is_none() && !args.is_null() {
        serde_json::to_string_pretty(args).ok()
    } else {
        None
    };
    let effective_args_raw = args_raw.or(owned_args_raw.as_deref());
    let output_prepared = structured_data_raw.and_then(|raw| json_view.prepared_json(step_id, raw));
    let args_cache_id = format!("{step_id}-args");
    let args_prepared =
        effective_args_raw.and_then(|raw| args_json_view.prepared_json(&args_cache_id, raw));
    let has_both_json = output_prepared.is_some() && args_prepared.is_some();
    // 仅在无长上方块（证据表/内核变量/关联产物）且存在 JSON 查看器时启用非滚动定高布局，
    // 确保 Taffy 给 `uniform_list` 传递确定高度并自动撑满剩余视口；否则外层滚动、内层定高防坍塌。
    let use_fill_layout = !has_tall_upper && (output_prepared.is_some() || args_prepared.is_some());

    let mut content = if use_fill_layout {
        div()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
    } else {
        div()
            .w_full()
            .p_4()
            .pr(px(16.0 + theme::SCROLLBAR_GUTTER_PX))
            .flex()
            .flex_col()
            .gap_3()
    }
    .child(div().w_full().flex_shrink_0().child(meta_card));

    if let Some(sum) = summary.filter(|s| !s.trim().is_empty()) {
        let is_err = succeeded == Some(false);
        content = content.child(
            div().w_full().flex_shrink_0().child(
                div()
                    .w_full()
                    .p_3()
                    .rounded_xl()
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(if is_err {
                        theme::status_err()
                    } else {
                        theme::border_subtle()
                    })
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_err {
                                theme::status_err()
                            } else {
                                theme::text_muted()
                            })
                            .child(if is_err { "执行错误信息" } else { "执行摘要" }),
                    )
                    .child(if use_fill_layout {
                        div()
                            .id(format!("stage-tool-summary-{step_id}"))
                            .w_full()
                            .max_h(px(140.0))
                            .overflow_y_scrollbar()
                            .text_xs()
                            .text_color(theme::text_primary())
                            .line_height(px(19.0))
                            .child(sum.to_string())
                            .into_any_element()
                    } else {
                        div()
                            .w_full()
                            .text_xs()
                            .text_color(theme::text_primary())
                            .line_height(px(19.0))
                            .child(sum.to_string())
                            .into_any_element()
                    }),
            ),
        );
    }

    // 证据指标表（tabular mono 数值右对齐，同心圆角避免直角背景刺穿）
    if !evidence.is_empty() {
        let inner_r = theme::concentric_inner_radius_px(theme::RADIUS_CARD_PX, 1.0);
        let ev_count = evidence.len();
        let mut table = div()
            .w_full()
            .rounded_xl()
            .bg(theme::bg_surface())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .flex_col()
            .child(
                theme::apply_grouped_row_radius(
                    div()
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .bg(theme::bg_elevated())
                        .border_b_1()
                        .border_color(theme::border_subtle()),
                    true,
                    false,
                    inner_r,
                )
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_muted())
                .child(div().flex_1().min_w(px(120.0)).child("指标"))
                .child(div().w(px(80.0)).child("标的"))
                .child(div().w(px(120.0)).text_right().child("数值"))
                .child(div().w(px(86.0)).text_right().child("期间"))
                .child(div().w(px(88.0)).text_right().child("来源")),
            );
        for (i, ev) in evidence.iter().enumerate() {
            let val_display = match ev.currency.as_deref() {
                Some(cur) if !cur.is_empty() => format!("{} {}", ev.value_text, cur),
                _ => ev.value_text.clone(),
            };
            table = table.child(
                theme::apply_grouped_row_radius(
                    div()
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .when(i > 0, |el| {
                            el.border_t_1().border_color(theme::border_subtle())
                        }),
                    false,
                    i + 1 == ev_count,
                    inner_r,
                )
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(120.0))
                            .text_color(theme::text_primary())
                            .truncate()
                            .child(ev.metric.clone()),
                    )
                    .child(
                        div()
                            .w(px(80.0))
                            .font_family(theme::mono_font())
                            .text_color(theme::accent_text())
                            .truncate()
                            .child(ev.symbol.clone()),
                    )
                    .child(
                        div()
                            .w(px(120.0))
                            .font_family(theme::mono_font())
                            .text_color(theme::text_primary())
                            .text_right()
                            .truncate()
                            .child(val_display),
                    )
                    .child(
                        div()
                            .w(px(86.0))
                            .font_family(theme::mono_font())
                            .text_color(theme::text_secondary())
                            .text_right()
                            .truncate()
                            .child(ev.period.clone().unwrap_or_else(|| theme::EMPTY_VALUE.to_string())),
                    )
                    .child(
                        div()
                            .w(px(88.0))
                            .text_color(theme::text_muted())
                            .text_right()
                            .truncate()
                            .child(ev.source.clone()),
                    ),
            );
        }
        content = content.child(div().w_full().flex_shrink_0().child(render_section_block(
            IconName::ShieldCheck,
            &format!("提取的证据指标 ({})", evidence.len()),
            None,
            table.into_any_element(),
        )));
    }

    // Python 沙箱内核变量与内存状态
    if tool_name == "run_python_analysis"
        && let Some(ks) = kernel_state
    {
        content = content.child(div().w_full().flex_shrink_0().child(render_kernel_state_card(ks)));
    }

    // 关联产物直达卡
    if !artifact_ids.is_empty() {
        let mut links = div().w_full().flex().flex_wrap().gap_2();
        for art_id in artifact_ids {
            let aid = art_id.clone();
            let cb = on_open_artifact.clone();
            links = links.child(
                div()
                    .id(format!("stage-tool-art-{step_id}-{aid}"))
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_focus()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .flex()
                    .items_center()
                    .gap_2()
                    .on_click(move |_, _, cx| {
                        cb(
                            aid.clone(),
                            format!("产物 {aid}"),
                            String::new(),
                            None,
                            cx,
                        );
                    })
                    .child(theme::icon_xs(IconName::Bookmark, theme::accent_text()))
                    .child(
                        div()
                            .text_xs()
                            .font_family(theme::mono_font())
                            .text_color(theme::text_primary())
                            .child(art_id.clone()),
                    )
                    .child(theme::icon_xs(IconName::ChevronRight, theme::text_muted())),
            );
        }
        content = content.child(div().w_full().flex_shrink_0().child(render_section_block(
            IconName::Bookmark,
            &format!("关联研究产物 ({})", artifact_ids.len()),
            None,
            links.into_any_element(),
        )));
    }

    // 结构化返回数据（复用 crate::workspace::json_view::render_json_viewer）
    if let (Some(raw_json), Some(prepared)) = (structured_data_raw, output_prepared) {
        let sid = step_id.to_string();
        let json_cb: JsonActionCb = Rc::new(Box::new(move |action, cx| {
            on_tool_json_action(sid.clone(), action, cx);
        }));
        if use_fill_layout {
            let viewer = div()
                .flex_1()
                .w_full()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .child(render_json_viewer(
                    format!("stage-tool-json-{step_id}"),
                    prepared,
                    raw_json,
                    json_view,
                    json_cb,
                ));
            content = content.child(render_fill_section_block(
                IconName::Table,
                "结构化工具输出",
                Some("支持在表格、树形与原始 JSON 视图间切换"),
                px(180.0),
                viewer.into_any_element(),
            ));
        } else {
            let fixed_h = if has_both_json { 340.0 } else { 460.0 };
            let viewer = div()
                .w_full()
                .h(px(fixed_h))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .child(render_json_viewer(
                    format!("stage-tool-json-{step_id}"),
                    prepared,
                    raw_json,
                    json_view,
                    json_cb,
                ));
            content = content.child(div().w_full().flex_shrink_0().child(render_section_block(
                IconName::Table,
                "结构化工具输出",
                Some("支持在表格、树形与原始 JSON 视图间切换"),
                viewer.into_any_element(),
            )));
        }
    }

    // 请求参数（可视化 JSON）
    if let Some(raw_args) = effective_args_raw {
        if let Some(prepared) = args_prepared {
            let sid = step_id.to_string();
            let args_cb: JsonActionCb = Rc::new(Box::new(move |action, cx| {
                on_tool_args_json_action(sid.clone(), action, cx);
            }));
            if use_fill_layout {
                let args_body = div()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(render_json_viewer(
                        format!("stage-tool-args-json-{step_id}"),
                        prepared,
                        raw_args,
                        args_json_view,
                        args_cb,
                    ))
                    .into_any_element();
                content = content.child(render_fill_section_block(
                    IconName::Code,
                    "请求参数",
                    Some("支持在表格、树形与原始 JSON 视图间切换"),
                    px(180.0),
                    args_body,
                ));
            } else {
                let fixed_h = if has_both_json { 320.0 } else { 440.0 };
                let args_body = div()
                    .w_full()
                    .h(px(fixed_h))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .child(render_json_viewer(
                        format!("stage-tool-args-json-{step_id}"),
                        prepared,
                        raw_args,
                        args_json_view,
                        args_cb,
                    ))
                    .into_any_element();
                content = content.child(div().w_full().flex_shrink_0().child(render_section_block(
                    IconName::Code,
                    "请求参数",
                    Some("支持在表格、树形与原始 JSON 视图间切换"),
                    args_body,
                )));
            }
        } else {
            let args_body = div()
                .w_full()
                .p_3()
                .rounded_lg()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .text_xs()
                .font_family(theme::mono_font())
                .text_color(theme::text_secondary())
                .child(raw_args.to_string())
                .into_any_element();
            content = content.child(div().w_full().flex_shrink_0().child(render_section_block(
                IconName::Code,
                "请求参数",
                Some("支持在表格、树形与原始 JSON 视图间切换"),
                args_body,
            )));
        }
    }

    if use_fill_layout {
        content.into_any_element()
    } else {
        div()
            .id(format!("stage-tool-scroll-{step_id}"))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .child(content)
            .into_any_element()
    }
}

fn render_kernel_state_card(ks: &KernelStateSnapshot) -> AnyElement {
    let limit_bytes = (ks.memory_limit_mb as f64 * 1024.0 * 1024.0).max(1.0);
    let mem_ratio = (ks.memory_bytes as f32 / limit_bytes as f32).clamp(0.0, 1.0);
    let state_label = if ks.busy {
        "执行中"
    } else if ks.alive {
        "内核驻留"
    } else {
        "未启动"
    };

    let mut card = div()
        .w_full()
        .p_3p5()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_2p5()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(if ks.busy {
                            Spinner::new()
                                .with_size(Size::XSmall)
                                .color(theme::accent_text())
                                .into_any_element()
                        } else {
                            theme::icon_xs(IconName::Terminal, theme::accent_text())
                                .into_any_element()
                        })
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(format!("{state_label} · Cell #{}", ks.cell_index)),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_secondary())
                        .child(format!(
                            "{} / {} MB ({:.0}%)",
                            format_bytes_human(ks.memory_bytes as u64),
                            ks.memory_limit_mb,
                            mem_ratio * 100.0
                        )),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(5.0))
                .rounded_full()
                .bg(theme::bg_elevated())
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(mem_ratio))
                        .rounded_full()
                        .bg(if mem_ratio > 0.85 {
                            theme::status_err()
                        } else {
                            theme::accent_primary()
                        }),
                ),
        );

    if let Some(warn) = ks.warning.as_ref() {
        card = card.child(
            div()
                .px_2p5()
                .py_1p5()
                .rounded_md()
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::status_err())
                .text_xs()
                .text_color(theme::status_err())
                .child(warn.clone()),
        );
    }

    if let Some(release) = ks.last_release.as_ref() {
        card = card.child(
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .child(format!(
                    "最近重置: {} ({})",
                    release.reason.label_zh(),
                    release.detail
                )),
        );
    }

    if !ks.variables.is_empty() {
        let inner_r = theme::concentric_inner_radius_px(theme::RADIUS_ROW_PX, 1.0);
        let shown_vars = ks.variables.len().min(24);
        let mut var_table = div()
            .w_full()
            .rounded_lg()
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .flex_col()
            .child(
                theme::apply_grouped_row_radius(
                    div()
                        .w_full()
                        .px_2p5()
                        .py_1()
                        .bg(theme::bg_elevated())
                        .border_b_1()
                        .border_color(theme::border_subtle()),
                    true,
                    false,
                    inner_r,
                )
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_muted())
                .child(div().flex_1().child("变量名"))
                .child(div().w(px(110.0)).child("类型"))
                .child(div().w(px(100.0)).text_right().child("形状"))
                .child(div().w(px(88.0)).text_right().child("估算内存")),
            );
        for (idx, var) in ks.variables.iter().take(24).enumerate() {
            var_table = var_table.child(
                theme::apply_grouped_row_radius(
                    div()
                        .w_full()
                        .px_2p5()
                        .py_1()
                        .when(idx > 0, |el| {
                            el.border_t_1().border_color(theme::border_subtle())
                        }),
                    false,
                    idx + 1 == shown_vars,
                    inner_r,
                )
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .font_family(theme::mono_font())
                    .child(
                        div()
                            .flex_1()
                            .text_color(theme::accent_text())
                            .truncate()
                            .child(var.name.clone()),
                    )
                    .child(
                        div()
                            .w(px(110.0))
                            .text_color(theme::text_secondary())
                            .truncate()
                            .child(var.type_name.clone()),
                    )
                    .child(
                        div()
                            .w(px(100.0))
                            .text_color(theme::text_muted())
                            .text_right()
                            .truncate()
                            .child(var.shape.clone().unwrap_or_else(|| theme::EMPTY_VALUE.to_string())),
                    )
                    .child(
                        div()
                            .w(px(88.0))
                            .text_color(theme::text_primary())
                            .text_right()
                            .child(
                                var.approx_bytes
                                    .map(format_bytes_human)
                                    .unwrap_or_else(|| theme::EMPTY_VALUE.to_string()),
                            ),
                    ),
            );
        }
        card = card.child(var_table);
    } else {
        card = card.child(
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .child("当前命名空间暂无持久化变量"),
        );
    }

    theme::section_reveal_transition(
        "stage-kernel-card-reveal",
        render_section_block(
            IconName::Terminal,
            "Python 沙箱内核状态",
            None,
            card.into_any_element(),
        ),
    )
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_artifact_body(
    stage: &AgentStageState,
    fast_model_label: &str,
    artifact_id: &str,
    title: &str,
    kind: &str,
    symbol: Option<&str>,
    evidence_count: usize,
    on_retry_artifact: RetryArtifactCb,
    artifact_actions: ArtifactViewActions,
) -> AnyElement {
    match stage.get_loaded_artifact(artifact_id) {
        Some(LoadedStageArtifact::Ready {
            artifact,
            supporting_artifacts,
            evidences,
            explanations,
        }) => {
            let props = ArtifactViewProps {
                artifact: Some(artifact),
                supporting_artifacts,
                active_supporting_id: stage.artifact_supporting_id.as_deref(),
                active_sub_tab: stage.artifact_sub_tab,
                json_view: &stage.artifact_json_view,
                series_hover: &stage.artifact_series_hover,
                evidences,
                selected_evidence_id: stage.artifact_selected_evidence_id.as_deref(),
                explanations,
                explaining_evidence_id: stage.artifact_explaining_evidence_id.as_deref(),
                batch_explaining: stage.artifact_batch_explaining,
                action_notice: stage.artifact_action_notice.as_deref(),
                fast_model_label,
            };
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(render_artifact_view(props, artifact_actions))
                .into_any_element()
        }
        Some(LoadedStageArtifact::Failed { error, .. }) => {
            let retry_id = artifact_id.to_string();
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .p_6()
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
                        .border_color(theme::status_err())
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_3()
                        .child(theme::icon_md(IconName::CircleAlert, theme::status_err()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child("研究产物加载失败"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child(error.clone()),
                        )
                        .child(
                            Button::new("stage-artifact-retry")
                                .compact()
                                .primary()
                                .label("重试加载")
                                .on_click(move |_, _, cx| on_retry_artifact(retry_id.clone(), cx)),
                        ),
                )
                .into_any_element()
        }
        None | Some(LoadedStageArtifact::Loading { .. }) => div()
            .flex_1()
            .min_h_0()
            .w_full()
            .p_6()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .max_w(px(440.0))
                    .p_6()
                    .rounded_xl()
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2p5()
                    .child(
                        Spinner::new()
                            .with_size(Size::Medium)
                            .color(theme::accent_text()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child(format!("正在加载{}", artifact_kind_short_label(kind))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(format!(
                                "{}{}{}",
                                title,
                                symbol.map(|s| format!(" ({s})")).unwrap_or_default(),
                                if evidence_count > 0 {
                                    format!(" · {evidence_count} 条证据")
                                } else {
                                    String::new()
                                }
                            )),
                    ),
            )
            .into_any_element(),
    }
}

fn render_chart_preview_body(
    symbol: &str,
    indicators: &[String],
    snapshot: Option<&StageChartSnapshot<'_>>,
    on_open_in_terminal: Option<OpenSymbolInTerminalCb>,
) -> AnyElement {
    let matched_snap = snapshot.filter(|s| s.symbol.eq_ignore_ascii_case(symbol));
    let quote = matched_snap.and_then(|s| s.quote);
    let tech = matched_snap.and_then(|s| s.indicators);
    let candles = matched_snap.map(|s| s.candles).unwrap_or(&[]);

    let region = MarketRegion::detect(
        symbol,
        quote.and_then(|q| q.exchange.as_deref()),
        quote.map(|q| q.currency.as_str()),
    );
    let cur_sym = quote
        .map(|q| currency_symbol(&q.currency))
        .unwrap_or_else(|| region.default_currency_symbol());

    let display_name = quote
        .and_then(|q| q.name.as_deref())
        .or_else(|| localized_display_name(symbol))
        .unwrap_or(symbol);

    let mut content = div().w_full().flex().flex_col().gap_3();

    // 标的行情快照头卡
    let mut header_card = div()
        .w_full()
        .p_4()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .font_family(theme::mono_font())
                                .text_color(theme::text_primary())
                                .child(symbol.to_string()),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_md()
                                .bg(theme::bg_elevated())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child(region.label_zh()),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child(display_name.to_string()),
                ),
        );

    if let Some(q) = quote {
        let price_val = q.price.to_f64().unwrap_or(0.0);
        let pct = q.change_percent.unwrap_or(0.0);
        let chg = q.change.and_then(|d| d.to_f64()).unwrap_or(0.0);
        let delta_color = if pct > 0.0 || chg > 0.0 {
            theme::market_gain_color(region)
        } else if pct < 0.0 || chg < 0.0 {
            theme::market_loss_color(region)
        } else {
            theme::text_secondary()
        };
        let sign = if chg > 0.0 { "+" } else { "" };
        header_card = header_card.child(
            div()
                .flex()
                .flex_col()
                .items_end()
                .gap_0p5()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .font_family(theme::mono_font())
                        .text_color(theme::text_primary())
                        .child(format!("{cur_sym}{price_val:.2}")),
                )
                .child(
                    div()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(delta_color)
                        .child(format!("{sign}{chg:.2} ({sign}{pct:.2}%)")),
                ),
        );
    } else {
        header_card = header_card.child(
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .child("行情快照尚未加载"),
        );
    }

    content = content.child(header_card);

    if !indicators.is_empty() {
        let mut tags = div().flex().flex_wrap().items_center().gap_1p5();
        for ind in indicators {
            tags = tags.child(
                div()
                    .px_2p5()
                    .py_0p5()
                    .rounded_full()
                    .bg(theme::accent_bg())
                    .border_1()
                    .border_color(theme::border_focus())
                    .text_xs()
                    .font_family(theme::mono_font())
                    .text_color(theme::accent_text())
                    .child(ind.clone()),
            );
        }
        content = content.child(render_section_block(
            IconName::Activity,
            "请求叠加指标",
            None,
            tags.into_any_element(),
        ));
    }

    // 技术指标摘要（SMA / RSI / MACD）
    if let Some(ind) = tech {
        let s = &ind.latest_summary;
        let fmt_opt = |v: Option<f64>| {
            v.map(|x| format!("{x:.2}"))
                .unwrap_or_else(|| theme::EMPTY_VALUE.to_string())
        };
        let grid = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(render_metric_pill("SMA 5", fmt_opt(s.sma_5), theme::ma_sma5()))
            .child(render_metric_pill("SMA 10", fmt_opt(s.sma_10), theme::ma_sma10()))
            .child(render_metric_pill("SMA 20", fmt_opt(s.sma_20), theme::ma_sma20()))
            .child(render_metric_pill("SMA 50", fmt_opt(s.sma_50), theme::ma_sma50()))
            .child(render_metric_pill(
                "RSI (14)",
                fmt_opt(s.rsi_14),
                match s.rsi_14 {
                    Some(v) if v >= 70.0 => theme::status_err(),
                    Some(v) if v <= 30.0 => theme::status_ok(),
                    _ => theme::text_primary(),
                },
            ))
            .child(render_metric_pill("MACD DIF", fmt_opt(s.macd_line), theme::text_primary()))
            .child(render_metric_pill("MACD DEA", fmt_opt(s.macd_signal), theme::text_secondary()))
            .child(render_metric_pill(
                "MACD 柱",
                fmt_opt(s.macd_histogram),
                match s.macd_histogram {
                    Some(v) if v > 0.0 => theme::market_gain_color(region),
                    Some(v) if v < 0.0 => theme::market_loss_color(region),
                    _ => theme::text_secondary(),
                },
            ));
        content = content.child(render_section_block(
            IconName::TrendingUp,
            "核心技术指标 (SMA / RSI / MACD)",
            ind.latest_date.as_deref(),
            grid.into_any_element(),
        ));
    }

    // 近期 K 线摘要表（同心圆角避免直角背景刺穿）
    if !candles.is_empty() {
        let inner_r = theme::concentric_inner_radius_px(theme::RADIUS_CARD_PX, 1.0);
        let shown_candles = candles.len().min(10);
        let mut table = div()
            .w_full()
            .rounded_xl()
            .bg(theme::bg_surface())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .flex_col()
            .child(
                theme::apply_grouped_row_radius(
                    div()
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .bg(theme::bg_elevated())
                        .border_b_1()
                        .border_color(theme::border_subtle()),
                    true,
                    false,
                    inner_r,
                )
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_muted())
                .child(div().flex_1().child("日期"))
                .child(div().w(px(76.0)).text_right().child("开盘"))
                .child(div().w(px(76.0)).text_right().child("最高"))
                .child(div().w(px(76.0)).text_right().child("最低"))
                .child(div().w(px(76.0)).text_right().child("收盘"))
                .child(div().w(px(86.0)).text_right().child("涨跌幅")),
            );
        for (idx, c) in candles.iter().rev().take(10).enumerate() {
            let pct = c.change_percent.unwrap_or(0.0);
            let chg_color = if pct > 0.0 {
                theme::market_gain_color(region)
            } else if pct < 0.0 {
                theme::market_loss_color(region)
            } else {
                theme::text_secondary()
            };
            let sign = if pct > 0.0 { "+" } else { "" };
            table = table.child(
                theme::apply_grouped_row_radius(
                    div()
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .when(idx > 0, |el| {
                            el.border_t_1().border_color(theme::border_subtle())
                        }),
                    false,
                    idx + 1 == shown_candles,
                    inner_r,
                )
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .font_family(theme::mono_font())
                    .child(div().flex_1().text_color(theme::text_secondary()).child(c.date.clone()))
                    .child(div().w(px(76.0)).text_right().text_color(theme::text_primary()).child(format!("{:.2}", c.open.to_f64().unwrap_or(0.0))))
                    .child(div().w(px(76.0)).text_right().text_color(theme::text_primary()).child(format!("{:.2}", c.high.to_f64().unwrap_or(0.0))))
                    .child(div().w(px(76.0)).text_right().text_color(theme::text_primary()).child(format!("{:.2}", c.low.to_f64().unwrap_or(0.0))))
                    .child(div().w(px(76.0)).text_right().font_weight(FontWeight::MEDIUM).text_color(theme::text_primary()).child(format!("{:.2}", c.close.to_f64().unwrap_or(0.0))))
                    .child(
                        div()
                            .w(px(86.0))
                            .text_right()
                            .text_color(chg_color)
                            .child(format!("{sign}{pct:.2}%")),
                    ),
            );
        }
        content = content.child(render_section_block(
            IconName::ChartCandlestick,
            "近期 K 线摘要 (最新 10 根)",
            None,
            table.into_any_element(),
        ));
    }

    if let Some(open_cb) = on_open_in_terminal {
        let sym_btn = symbol.to_string();
        content = content.child(
            div().w_full().flex().justify_end().child(
                Button::new("stage-chart-goto-terminal")
                    .primary()
                    .label("在行情终端查看完整 K 线")
                    .on_click(move |_, window, cx| open_cb(sym_btn.clone(), window, cx)),
            ),
        );
    }

    wrap_scroll_body("stage-chart-preview-scroll", content)
}

fn render_metric_pill(label: &str, value: String, value_color: gpui_kit::Hsla) -> AnyElement {
    div()
        .min_w(px(110.0))
        .flex_1()
        .px_3()
        .py_2()
        .rounded_lg()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_0p5()
        .child(div().text_xs().text_color(theme::text_muted()).child(label.to_string()))
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .font_family(theme::mono_font())
                .text_color(value_color)
                .text_right()
                .child(value),
        )
        .into_any_element()
}

fn render_approval_body(
    request: &ApprovalRequest,
    decision: Option<ApprovalDecision>,
    on_resolve_approval: ResolveStageApprovalCb,
) -> AnyElement {
    let preview = serde_json::to_string_pretty(&request.preview_args)
        .unwrap_or_else(|_| request.preview_args.to_string());

    let mut card = div()
        .w_full()
        .p_5()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(match decision {
            None => theme::border_focus(),
            Some(ApprovalDecision::Approve) => theme::status_ok(),
            Some(ApprovalDecision::Deny) => theme::border_subtle(),
        })
        .flex()
        .flex_col()
        .gap_3()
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
                        .gap_2()
                        .child(theme::icon_md(IconName::ShieldCheck, theme::accent_text()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(format!("写操作审批: {}", tool_display_name(&request.tool_name))),
                        ),
                )
                .child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .bg(theme::bg_elevated())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_muted())
                        .child(request.tool_name.clone()),
                ),
        )
        .child(
            div()
                .text_sm()
                .text_color(theme::text_secondary())
                .line_height(px(20.0))
                .child(request.reason.clone()),
        )
        .child(
            div()
                .p_3()
                .rounded_lg()
                .bg(theme::bg_root())
                .border_1()
                .border_color(theme::border_subtle())
                .text_xs()
                .font_family(theme::mono_font())
                .text_color(theme::text_secondary())
                .child(preview),
        );

    card = match decision {
        None => {
            let aid_ok = request.approval_id.clone();
            let aid_deny = request.approval_id.clone();
            let cb_ok = on_resolve_approval.clone();
            let cb_deny = on_resolve_approval;
            card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new(SharedString::from(format!("stage-deny-{}", request.approval_id)))
                            .danger()
                            .label("拒绝执行")
                            .on_click(move |_, _, cx| {
                                cb_deny(aid_deny.clone(), ApprovalDecision::Deny, cx);
                            }),
                    )
                    .child(
                        Button::new(SharedString::from(format!("stage-approve-{}", request.approval_id)))
                            .primary()
                            .label("允许执行")
                            .on_click(move |_, _, cx| {
                                cb_ok(aid_ok.clone(), ApprovalDecision::Approve, cx);
                            }),
                    ),
            )
        }
        Some(ApprovalDecision::Approve) => card.child(theme::section_reveal_transition(
            SharedString::from(format!("stage-appr-ok-{}", request.approval_id)),
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .text_color(theme::status_ok())
                .child(theme::icon_xs(IconName::Check, theme::status_ok()))
                .child("已允许执行"),
        )),
        Some(ApprovalDecision::Deny) => card.child(theme::section_reveal_transition(
            SharedString::from(format!("stage-appr-deny-{}", request.approval_id)),
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .text_color(theme::text_muted())
                .child(theme::icon_xs(IconName::CircleX, theme::text_muted()))
                .child("已拒绝执行"),
        )),
    };

    wrap_scroll_body("stage-approval-scroll", div().w_full().child(card))
}

fn render_status_body(
    stage: &str,
    message: &str,
    retry_attempt: Option<u32>,
    retry_max_attempts: Option<u32>,
    status: AgentStageStepStatus,
) -> AnyElement {
    let retry_text = match (retry_attempt, retry_max_attempts) {
        (Some(cur), Some(max)) => Some(format!("重试进度: {cur}/{max}")),
        (Some(cur), None) => Some(format!("第 {cur} 次重试")),
        _ => None,
    };

    let card = div()
        .w_full()
        .p_4()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_2p5()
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
                        .gap_2()
                        .child(if status == AgentStageStepStatus::Running {
                            Spinner::new()
                                .with_size(Size::XSmall)
                                .color(theme::accent_text())
                                .into_any_element()
                        } else {
                            theme::icon_xs(IconName::Info, theme::text_muted()).into_any_element()
                        })
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_md()
                                .bg(theme::bg_elevated())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .text_xs()
                                .font_family(theme::mono_font())
                                .text_color(theme::accent_text())
                                .child(stage.to_string()),
                        ),
                )
                .when_some(retry_text, |el, txt| {
                    el.child(
                        div()
                            .text_xs()
                            .font_family(theme::mono_font())
                            .text_color(theme::text_secondary())
                            .child(txt),
                    )
                }),
        )
        .child(
            div()
                .text_sm()
                .text_color(theme::text_primary())
                .line_height(px(21.0))
                .child(message.to_string()),
        );

    wrap_scroll_body("stage-status-scroll", div().w_full().child(card))
}

#[allow(clippy::too_many_arguments)]
fn render_synthesis_body(
    step_id: &str,
    text: &str,
    streaming: bool,
    error: Option<&str>,
    error_code: Option<&str>,
    error_retryable: bool,
    cancelled: bool,
    artifacts: &[ArtifactSummary],
    usage: &TokenUsage,
    on_open_artifact: OpenStageArtifactCb,
) -> AnyElement {
    let mut content = div().w_full().flex().flex_col().gap_3();

    if let Some(err) = error {
        content = content.child(
            div()
                .w_full()
                .p_3()
                .rounded_xl()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::status_err())
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(theme::icon_xs(IconName::CircleAlert, theme::status_err()))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::status_err())
                                .child(format!(
                                    "任务执行失败{}{}",
                                    error_code.map(|c| format!(" ({c})")).unwrap_or_default(),
                                    if error_retryable { " · 可重试" } else { "" }
                                )),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_primary())
                        .child(err.to_string()),
                ),
        );
    } else if cancelled {
        content = content.child(
            div()
                .w_full()
                .px_3()
                .py_2()
                .rounded_xl()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .gap_1p5()
                .child(theme::icon_xs(IconName::CircleX, theme::text_muted()))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child("本轮研究任务已取消"),
                ),
        );
    }

    if !text.trim().is_empty() {
        content = content.child(
            div()
                .w_full()
                .p_4()
                .rounded_xl()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap_2()
                .when(streaming, |el| {
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Spinner::new()
                                    .with_size(Size::XSmall)
                                    .color(theme::accent_text()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::accent_text())
                                    .child("正在生成最终结论"),
                            ),
                    )
                })
                .child(theme::markdown_view(
                    SharedString::from(format!("stage-synthesis-md-{step_id}")),
                    text.to_string(),
                )),
        );
    } else if streaming {
        content = content.child(
            div()
                .w_full()
                .p_4()
                .rounded_xl()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Spinner::new()
                        .with_size(Size::Small)
                        .color(theme::accent_text()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child("正在汇总证据并生成结论..."),
                ),
        );
    }

    if !artifacts.is_empty() {
        let mut grid = div().w_full().flex().flex_wrap().gap_2();
        for art in artifacts {
            let aid = art.id.clone();
            let atitle = art.title.clone();
            let akind = art.kind.clone();
            let asym = art.symbol.clone();
            let cb = on_open_artifact.clone();
            grid = grid.child(
                div()
                    .id(format!("stage-syn-art-{step_id}-{aid}"))
                    .flex_1()
                    .min_w(px(220.0))
                    .p_3()
                    .rounded_xl()
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_elevated()).border_color(theme::border_focus()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .on_click(move |_, _, cx| {
                        cb(aid.clone(), atitle.clone(), akind.clone(), asym.clone(), cx);
                    })
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(theme::icon_xs(
                                artifact_kind_icon(&art.kind),
                                theme::accent_text(),
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .truncate()
                                            .child(art.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .truncate()
                                            .child(format!(
                                                "{} · {} 条证据",
                                                artifact_kind_full_label(&art.kind),
                                                art.evidence_count
                                            )),
                                    ),
                            ),
                    )
                    .child(theme::icon_xs(IconName::ChevronRight, theme::text_muted())),
            );
        }
        content = content.child(render_section_block(
            IconName::Bookmark,
            &format!("本轮生成产物 ({})", artifacts.len()),
            None,
            grid.into_any_element(),
        ));
    }

    // Token 与工具统计条（清晰展示 In / Out / Cache / Total）
    let cache_segment = if usage.cached_input_tokens > 0 || usage.cache_creation_input_tokens > 0 {
        let hit_suffix = if usage.input_tokens > 0 && usage.cached_input_tokens > 0 {
            let pct = (usage.cached_input_tokens as f64 / usage.input_tokens as f64 * 100.0)
                .clamp(0.0, 100.0);
            format!(" ({pct:.0}%)")
        } else {
            String::new()
        };
        if usage.cache_creation_input_tokens > 0 {
            format!(
                " | Cache 读 {}{hit_suffix} / 写 {}",
                format_token_count(usage.cached_input_tokens),
                format_token_count(usage.cache_creation_input_tokens)
            )
        } else {
            format!(
                " | Cache 读 {}{hit_suffix}",
                format_token_count(usage.cached_input_tokens)
            )
        }
    } else {
        String::new()
    };

    let stats_bar = div()
        .w_full()
        .px_3p5()
        .py_2p5()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .text_xs()
        .font_family(theme::mono_font())
        .text_color(theme::text_secondary())
        .child(format!(
            "In {} | Out {}{cache_segment} | 合计 {} Tokens",
            format_token_count(usage.input_tokens),
            format_token_count(usage.output_tokens),
            format_token_count(usage.total_tokens)
        ))
        .child(format!("工具调用: {} 次", usage.tool_calls_used));

    content = content.child(stats_bar);

    wrap_scroll_body(format!("stage-synthesis-scroll-{step_id}"), content)
}

fn wrap_scroll_body(id: impl Into<gpui_kit::ElementId>, inner: gpui_kit::Div) -> AnyElement {
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .p_4()
        .pr(px(16.0 + theme::SCROLLBAR_GUTTER_PX))
        .child(inner)
        .into_any_element()
}

fn render_fill_section_block(
    icon: IconName,
    title: &str,
    hint: Option<&str>,
    min_height: gpui_kit::Pixels,
    body: AnyElement,
) -> AnyElement {
    div()
        .flex_1()
        .w_full()
        .min_w_0()
        .min_h(min_height)
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(theme::icon_xs(icon, theme::text_muted()))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_secondary())
                                .child(title.to_string()),
                        ),
                )
                .when_some(hint, |el, h| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(h.to_string()),
                    )
                }),
        )
        .child(body)
        .into_any_element()
}

fn render_section_block(
    icon: IconName,
    title: &str,
    hint: Option<&str>,
    body: AnyElement,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(theme::icon_xs(icon, theme::text_muted()))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_secondary())
                                .child(title.to_string()),
                        ),
                )
                .when_some(hint, |el, h| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(h.to_string()),
                    )
                }),
        )
        .child(body)
        .into_any_element()
}

fn render_muted_empty(text: &str) -> AnyElement {
    div()
        .w_full()
        .px_3()
        .py_4()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .text_xs()
        .text_color(theme::text_muted())
        .child(text.to_string())
        .into_any_element()
}
