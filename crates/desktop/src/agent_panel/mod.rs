pub mod auto_scroll;

pub use auto_scroll::ChatAutoScroll;

use gpui_kit::{
    App, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, ScrollEvent,
    ScrollHandle, StatefulInteractiveElement, Styled, Window,
    assets::IconName,
    base::ScrollBounce,
    component::InteractiveElementExt as _,
    component::button::{Button, ButtonVariants as _},
    component::checkbox::Checkbox,
    component::input::{Input, InputState},
    component::scroll::ScrollableElement,
    component::spinner::Spinner,
    component::tooltip::Tooltip,
    component::{Disableable as _, Sizable as _, Size},
    div,
    prelude::FluentBuilder as _,
    px, relative,
};

use folio_agent::{
    AgentEvent, ApprovalDecision, ApprovalRequest, ArtifactSummary, LlmProviderProfile,
    PlanStepStatus, ResearchPlan, TokenUsage,
};
use folio_storage::{AgentEventRecord, SessionRecord, SessionStatus, WorkspaceFileRecord};

use crate::theme;

#[derive(Debug, Clone)]
pub struct ToolCardItem {
    pub call_id: String,
    pub tool_name: String,
    pub args_preview: String,
    pub status_text: String,
    pub succeeded: Option<bool>,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone)]
pub enum TimelineSegment {
    Thinking {
        id: usize,
        text: String,
        collapsed: bool,
        finished: bool,
    },
    Text {
        id: usize,
        text: String,
        streaming: bool,
    },
    ToolGroup {
        id: usize,
        calls: Vec<ToolCardItem>,
        expanded: bool,
    },
    Status {
        stage: String,
        message: String,
        retry_attempt: Option<u32>,
        retry_max_attempts: Option<u32>,
    },
}

#[derive(Debug, Clone)]
pub struct AssistantTurnState {
    pub turn_id: usize,
    pub is_running: bool,
    pub segments: Vec<TimelineSegment>,
    pub artifacts: Vec<ArtifactSummary>,
    pub error: Option<String>,
    pub error_code: Option<String>,
    pub error_retryable: bool,
    pub cancelled: bool,
}

#[derive(Debug, Clone)]
pub enum ChatEntry {
    User { text: String },
    System { text: String },
    AssistantTurn(AssistantTurnState),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentPanelLayoutMode {
    #[default]
    Sidebar,
    AgentView,
}

pub struct AgentPanelViewProps<'a> {
    pub active_symbol: &'a str,
    pub provider_label: &'a str,
    pub llm_profiles: &'a [LlmProviderProfile],
    pub active_primary_profile_id: &'a str,
    pub active_primary_model: &'a str,
    pub fast_model_label: &'a str,
    pub show_model_picker: bool,
    pub show_history_drawer: bool,
    pub show_usage_popover: bool,
    pub recent_sessions: &'a [SessionRecord],
    pub active_session_id: Option<&'a str>,
    pub is_running: bool,
    pub plan: Option<&'a ResearchPlan>,
    pub plan_expanded: bool,
    pub entries: &'a [ChatEntry],
    pub usage: &'a TokenUsage,
    pub prompt_input: &'a Entity<InputState>,
    pub include_active_context: bool,
    pub follow_agent_trace: bool,
    pub workspace_files: &'a [WorkspaceFileRecord],
    pub pending_approvals: &'a [ApprovalRequest],
    pub scroll_handle: &'a ScrollHandle,
    pub show_jump_to_bottom: bool,
    pub layout_mode: AgentPanelLayoutMode,
    pub active_stage_call_id: Option<&'a str>,
    pub thinking_scroll_handles: &'a std::collections::HashMap<(usize, usize), ScrollHandle>,
}

pub type QuickPromptCb = Box<dyn Fn(String, Option<String>, &mut App)>;
pub type SendPromptCb = Box<dyn Fn(&mut Window, &mut App)>;
pub type OpenArtifactCb = std::rc::Rc<Box<dyn Fn(String, &mut Window, &mut App)>>;
pub type ResolveApprovalCb = std::rc::Rc<Box<dyn Fn(String, ApprovalDecision, &mut App)>>;
pub type ToggleSegmentCb = std::rc::Rc<Box<dyn Fn(usize, usize, &mut App)>>;
pub type SelectToolCallCb = std::rc::Rc<Box<dyn Fn(String, &mut App)>>;
pub type ScrollWheelCb = Box<dyn Fn(&ScrollEvent, &mut Window, &mut App)>;
pub type SwitchModelCb = std::rc::Rc<Box<dyn Fn(String, String, &mut App)>>;
pub type SelectSessionCb = std::rc::Rc<Box<dyn Fn(String, &mut App)>>;
pub type ImportFilesCb = std::rc::Rc<Box<dyn Fn(&mut Window, &mut App)>>;
pub type RemoveFileCb = std::rc::Rc<Box<dyn Fn(String, &mut App)>>;
pub type RetryLastCb = std::rc::Rc<Box<dyn Fn(&mut App)>>;
pub type ToggleBoolCb = Box<dyn Fn(bool, &mut App)>;

pub struct AgentPanelActions {
    pub on_toggle_context: Box<dyn Fn(&mut App)>,
    pub on_toggle_follow_trace: ToggleBoolCb,
    pub on_import_files: ImportFilesCb,
    pub on_remove_file: RemoveFileCb,
    pub on_quick_prompt: QuickPromptCb,
    pub on_toggle_plan: Box<dyn Fn(&mut App)>,
    pub on_toggle_segment: ToggleSegmentCb,
    pub on_select_tool_call: Option<SelectToolCallCb>,
    pub on_clear_chat: Box<dyn Fn(&mut App)>,
    pub on_toggle_model_picker: Box<dyn Fn(&mut App)>,
    pub on_switch_primary_model: SwitchModelCb,
    pub on_open_model_settings: SendPromptCb,
    pub on_toggle_history: Box<dyn Fn(&mut App)>,
    pub on_select_history_session: SelectSessionCb,
    pub on_retry_last: RetryLastCb,
    pub on_send: SendPromptCb,
    pub on_cancel: Box<dyn Fn(&mut App)>,
    pub on_open_artifact: OpenArtifactCb,
    pub on_resolve_approval: ResolveApprovalCb,
    pub on_scroll_wheel: ScrollWheelCb,
    pub on_jump_to_bottom: Box<dyn Fn(&mut App)>,
    pub on_hover_usage: ToggleBoolCb,
}

#[allow(dead_code)]
pub fn skill_display_name<'a>(id: &str, fallback: &'a str) -> &'a str {
    match id {
        "dcf-valuation" => "DCF 估值",
        "earnings-analysis" => "业绩拆解",
        "fundamental-analysis" => "基本面深挖",
        "investment-memo" => "投研备忘录",
        "portfolio-analysis" => "组合体检",
        "quant-analysis" => "定量建模",
        "sector-research" => "行业对标",
        "technical-analysis" => "技术形态",
        _ => fallback,
    }
}

#[allow(dead_code)]
pub fn skill_tooltip_text(id: Option<&str>) -> &'static str {
    match id {
        None => "根据提问自动匹配分析方法论与步骤清单",
        Some("fundamental-analysis") => {
            "深度拆解利润表、资产负债表与现金流，排查财务质量与潜在风险"
        }
        Some("technical-analysis") => "结合 K 线趋势、均线排列与 RSI/MACD 指标分析量价动能与关键位",
        Some("dcf-valuation") => "搭建两阶段自由现金流折现模型，测算内在价值与 WACC 敏感性区间",
        Some("earnings-analysis") => "围绕最新期财报拆解营收、利润率、现金流兑现与预期偏差",
        Some("sector-research") => "筛选同业可比公司，横向比较估值倍数、盈利能力与竞争位次",
        Some("portfolio-analysis") => "评估自选股或持仓组合的收益风险、相关性矩阵与集中度暴露",
        Some("investment-memo") => {
            "串联财报、同业对标与 DCF 估值，生成带可追溯证据链的完整投研报告"
        }
        Some("quant-analysis") => "在 Python Wasm 沙箱中运行蒙特卡洛模拟、统计回归与多标的量化分析",
        Some(_) => "自动加载该投研方法论指导智能体的分析步骤与输出格式",
    }
}

pub fn render_agent_panel(
    props: AgentPanelViewProps<'_>,
    actions: AgentPanelActions,
) -> impl IntoElement + use<> {
    let AgentPanelActions {
        on_toggle_context,
        on_toggle_follow_trace,
        on_import_files,
        on_remove_file,
        on_quick_prompt,
        on_toggle_plan,
        on_toggle_segment,
        on_select_tool_call,
        on_clear_chat,
        on_toggle_model_picker,
        on_switch_primary_model,
        on_open_model_settings,
        on_toggle_history,
        on_select_history_session,
        on_retry_last,
        on_send,
        on_cancel,
        on_open_artifact,
        on_resolve_approval,
        on_scroll_wheel,
        on_jump_to_bottom,
        on_hover_usage,
    } = actions;

    let on_quick_prompt = std::rc::Rc::new(on_quick_prompt);
    let is_agent_view = props.layout_mode == AgentPanelLayoutMode::AgentView;
    let panel_bg = if is_agent_view {
        theme::bg_root()
    } else {
        theme::bg_sidebar()
    };

    let mut panel = div()
        .w_full()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .bg(panel_bg)
        .when(!is_agent_view, |el| {
            el.border_l_1().border_color(theme::border_subtle())
        })
        .flex()
        .flex_col();

    // 1. 极简单行顶部控制栏（左侧「对话」标题 + 右侧历史与新对话）
    panel = panel.child(
        div()
            .px_3()
            .py_1p5()
            .border_b_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .justify_between()
            .gap_1p5()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_primary())
                    .child("对话"),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("agent-history-btn")
                            .whitespace_nowrap()
                            .px_2()
                            .py_1()
                            .rounded_lg()
                            .cursor_pointer()
                            .bg(if props.show_history_drawer {
                                theme::accent_bg()
                            } else {
                                theme::bg_surface()
                            })
                            .border_1()
                            .border_color(if props.show_history_drawer {
                                theme::border_focus()
                            } else {
                                theme::border_subtle()
                            })
                            .hover(|s| {
                                if props.show_history_drawer {
                                    s.bg(theme::accent_bg()).border_color(theme::border_focus())
                                } else {
                                    s.bg(theme::bg_hover()).border_color(theme::border_strong())
                                }
                            })
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .flex()
                            .items_center()
                            .gap_1()
                            .on_click(move |_, _, cx| on_toggle_history(cx))
                            .tooltip(|window, cx| {
                                Tooltip::new("浏览并恢复历史研究会话时间线").build(window, cx)
                            })
                            .child(theme::icon_xs(
                                IconName::BookOpen,
                                if props.show_history_drawer {
                                    theme::accent_text()
                                } else {
                                    theme::text_secondary()
                                },
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if props.show_history_drawer {
                                        theme::accent_text()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .child("历史"),
                            ),
                    )
                    .child(
                        div()
                            .id("agent-clear-chat")
                            .whitespace_nowrap()
                            .px_2()
                            .py_1()
                            .rounded_lg()
                            .cursor_pointer()
                            .bg(theme::bg_surface())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong()))
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .flex()
                            .items_center()
                            .gap_1()
                            .on_click(move |_, _, cx| on_clear_chat(cx))
                            .tooltip(|window, cx| {
                                Tooltip::new(
                                    "清空当前对话时间线并释放本会话 Python 沙箱内核，开启新研究",
                                )
                                .build(window, cx)
                            })
                            .child(theme::icon_xs(IconName::RefreshCw, theme::text_secondary()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child("新对话"),
                            ),
                    ),
            ),
    );

    // 1.5 工作轨迹追踪栏（仅在 Sidebar 模式显示；Agent 视图由右侧信息呈现侧边栏原生承担实时步骤跟随）
    if !is_agent_view {
        let trace_badge_text = if props.follow_agent_trace && props.is_running {
            "自动跳转中"
        } else if props.follow_agent_trace {
            "自动打开页面"
        } else {
            "静默保存"
        };
        let trace_active = props.follow_agent_trace;
        let trace_running = props.follow_agent_trace && props.is_running;
        panel = panel.child(
            div()
                .px_3()
                .py_1p5()
                .border_b_1()
                .border_color(theme::border_subtle())
                .bg(theme::bg_sidebar())
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    Checkbox::new("agent-follow-trace")
                        .small()
                        .checked(trace_active)
                        .label("跟随 Agent 轨迹")
                        .tooltip("开启后，Agent 生成研报、图表、估值或运行 Python 脚本时自动打开对应页面；关闭则静默保存产物不打断当前视图")
                        .on_click(move |checked, _, cx| on_toggle_follow_trace(*checked, cx)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(if trace_running {
                            theme::accent_bg()
                        } else {
                            theme::bg_surface()
                        })
                        .border_1()
                        .border_color(if trace_running {
                            theme::border_focus()
                        } else {
                            theme::border_subtle()
                        })
                        .text_xs()
                        .text_color(if trace_running {
                            theme::accent_text()
                        } else if trace_active {
                            theme::text_secondary()
                        } else {
                            theme::text_muted()
                        })
                        .child(trace_badge_text),
                ),
        );
    }

    if props.show_history_drawer {
        let mut drawer = div()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme::border_subtle())
            .bg(theme::bg_elevated())
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_primary())
                    .child(format!(
                        "历史研究会话（最近 {} 条）",
                        props.recent_sessions.len()
                    )),
            );

        if props.recent_sessions.is_empty() {
            drawer = drawer.child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("暂无历史研究会话记录。"),
            );
        } else {
            let mut list = div()
                .id("history-sessions-scroll")
                .w_full()
                .min_w_0()
                .max_h(px(220.0))
                .overflow_y_scrollbar()
                .pr(px(theme::SCROLLBAR_GUTTER_PX))
                .flex()
                .flex_col()
                .gap_1p5();
            for (idx, sess) in props.recent_sessions.iter().enumerate() {
                let is_curr = props.active_session_id == Some(sess.id.as_str());
                let sid = sess.id.clone();
                let cb = on_select_history_session.clone();
                let status_label = match SessionStatus::parse(&sess.status) {
                    SessionStatus::Completed => "已完成",
                    SessionStatus::Running => "运行中",
                    SessionStatus::Failed => "失败",
                    SessionStatus::Cancelled => "已取消",
                    SessionStatus::Interrupted => "已中断",
                    SessionStatus::Idle => "空闲",
                };
                list = list.child(
                    div()
                        .id(("hist-sess-row", idx))
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .cursor_pointer()
                        .bg(if is_curr {
                            theme::accent_bg()
                        } else {
                            theme::bg_surface()
                        })
                        .border_1()
                        .border_color(if is_curr {
                            theme::border_focus()
                        } else {
                            theme::border_subtle()
                        })
                        .hover(move |s| {
                            if is_curr {
                                s.bg(theme::accent_bg()).border_color(theme::border_focus())
                            } else {
                                s.bg(theme::bg_hover()).border_color(theme::border_strong())
                            }
                        })
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .on_click(move |_, _, cx| cb(sid.clone(), cx))
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if is_curr {
                                    theme::accent_text()
                                } else {
                                    theme::text_primary()
                                })
                                .truncate()
                                .child(sess.title.clone()),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child(
                                    div().min_w_0().truncate().child(format!(
                                        "{} · {}",
                                        sess.symbol.as_deref().unwrap_or("-"),
                                        status_label,
                                    )),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .font_family(theme::mono_font())
                                        .child(format!(
                                            "{} tok · {}",
                                            format_compact_tokens(sess.tokens_used.max(0) as u64),
                                            sess.updated_at.chars().take(16).collect::<String>()
                                        )),
                                ),
                        ),
                );
            }
            drawer = drawer.child(list);
        }
        panel = panel.child(theme::panel_reveal_transition(
            "history-drawer-reveal",
            -6.0,
            160,
            drawer,
        ));
    }

    // 2. 顶部紧凑可折叠 Todo List（自动按任务匹配方法论并默认折叠展示当前进度）
    if let Some(plan) = props.plan {
        panel = panel.child(render_sticky_todo_bar(
            plan,
            props.plan_expanded,
            on_toggle_plan,
        ));
    }

    // 4. 时间线主体滚动区（受控 ScrollHandle 支持流式自动沉底与滚动脱离判断）
    let mut content_div = div()
        .id("agent-panel-scroll-content")
        .flex_none()
        .w_full()
        .min_w_0()
        .h_auto()
        .min_h_full()
        .px_3()
        .pt_3()
        .pb(px(20.0))
        .pr(px(theme::SCROLLBAR_GUTTER_PX))
        .flex()
        .flex_col()
        .gap_3();

    if props.entries.is_empty() && props.plan.is_none() {
        if is_agent_view {
            content_div = content_div.child(render_agent_view_starter_cards(on_quick_prompt));
        } else {
            content_div = content_div.child(render_empty_starter_cards(
                props.active_symbol,
                on_quick_prompt,
            ));
        }
    }

    for (entry_idx, entry) in props.entries.iter().enumerate() {
        match entry {
            ChatEntry::User { text } => {
                content_div = content_div.child(
                    div().w_full().min_w_0().flex().justify_end().child(
                        div()
                            .max_w(relative(0.88))
                            .min_w_0()
                            .overflow_hidden()
                            .px_3()
                            .py_2()
                            .rounded_xl()
                            .bg(theme::bg_elevated())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .text_sm()
                            .text_color(theme::text_primary())
                            .child(text.clone()),
                    ),
                );
            }
            ChatEntry::System { text } => {
                content_div = content_div.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .p_3()
                        .rounded_xl()
                        .bg(theme::bg_sidebar())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_muted())
                                .child("内核提示"),
                        )
                        .child(theme::markdown_view(("sys-md", entry_idx), text.clone())),
                );
            }
            ChatEntry::AssistantTurn(turn) => {
                content_div = content_div.child(render_assistant_turn_timeline(
                    turn,
                    props.active_stage_call_id,
                    props.thinking_scroll_handles,
                    on_toggle_segment.clone(),
                    on_select_tool_call.clone(),
                    on_open_artifact.clone(),
                    on_retry_last.clone(),
                ));
            }
        }
    }

    let scroll_area = div()
        .id("agent-panel-scroll-area")
        .size_full()
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(props.scroll_handle)
        .lock_scroll_axis()
        .on_scroll(move |evt, window, cx| on_scroll_wheel(evt, window, cx))
        .child(content_div);

    let mut scroll_shell = div()
        .id("agent-panel-scroll-shell")
        .w_full()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .relative()
        .flex()
        .flex_col()
        .child(ScrollBounce::new(
            "agent-panel-scroll-bounce",
            props.scroll_handle,
            scroll_area,
        ))
        .vertical_scrollbar(props.scroll_handle);

    if props.show_jump_to_bottom {
        let jump_btn = div()
            .id("agent-jump-to-bottom")
            .px_2p5()
            .py_1()
            .rounded_full()
            .cursor_pointer()
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::border_focus())
            .hover(|s| s.bg(theme::bg_hover()))
            .active(|s| s.bg(theme::bg_active_tab()))
            .flex()
            .items_center()
            .gap_1()
            .on_click(move |_, _, cx| on_jump_to_bottom(cx))
            .tooltip(|window, cx| {
                Tooltip::new("滚动到最新对话并恢复自动沉底跟随").build(window, cx)
            })
            .child(theme::icon_xs(IconName::ChevronDown, theme::accent_text()))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_primary())
                    .child(if props.is_running {
                        "跟随最新输出"
                    } else {
                        "回到底部"
                    }),
            );
        scroll_shell = scroll_shell.child(
            div()
                .absolute()
                .bottom(px(12.0))
                .right(px(theme::SCROLLBAR_GUTTER_PX + 4.0))
                .child(theme::popover_reveal_transition(
                    "jump-bottom-reveal",
                    6.0,
                    jump_btn,
                )),
        );
    }

    panel = panel.child(scroll_shell);

    // 4. 底部审批条与可折叠指令输入区
    if !props.pending_approvals.is_empty() {
        let mut ap_box = div()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(theme::border_strong())
            .bg(theme::bg_elevated())
            .flex()
            .flex_col()
            .gap_2();
        for (idx, req) in props.pending_approvals.iter().enumerate() {
            let aid_ok = req.approval_id.clone();
            let aid_no = req.approval_id.clone();
            let cb_ok = on_resolve_approval.clone();
            let cb_no = on_resolve_approval.clone();
            ap_box = ap_box.child(
                div()
                    .id(("pending-approval", idx))
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .rounded_xl()
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(theme::border_focus())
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
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text_primary())
                                    .child(theme::icon_xs(
                                        IconName::ShieldCheck,
                                        theme::accent_text(),
                                    ))
                                    .child("等待确认执行"),
                            )
                            .child(
                                div()
                                    .max_w(px(180.0))
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(theme::accent_bg())
                                    .font_family(theme::mono_font())
                                    .text_color(theme::accent_text())
                                    .truncate()
                                    .child(req.tool_name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(req.reason.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new(("btn-ap-allow", idx))
                                    .compact()
                                    .primary()
                                    .label("允许执行")
                                    .on_click(move |_, _, cx| {
                                        cb_ok(aid_ok.clone(), ApprovalDecision::Approve, cx);
                                    }),
                            )
                            .child(
                                Button::new(("btn-ap-deny", idx))
                                    .compact()
                                    .danger()
                                    .label("拒绝")
                                    .on_click(move |_, _, cx| {
                                        cb_no(aid_no.clone(), ApprovalDecision::Deny, cx);
                                    }),
                            ),
                    ),
            );
        }
        panel = panel.child(theme::section_reveal_transition(
            "pending-approvals-reveal",
            ap_box,
        ));
    }

    // 5. 底部常驻指令输入区（模型选择器在输入区工具栏左侧，面板在输入区正上方弹出）
    if props.show_model_picker {
        let mut picker = div()
            .w_full()
            .min_w_0()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(theme::border_subtle())
            .bg(theme::bg_elevated())
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .text_xs()
                    .child(
                        div()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child("快捷切换主力模型 (Primary)"),
                    )
                    .child(
                        div()
                            .id("btn-picker-open-settings")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px_1p5()
                            .py_0p5()
                            .rounded_full()
                            .cursor_pointer()
                            .text_color(theme::accent_text())
                            .hover(|s| s.underline().bg(theme::bg_hover()))
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .on_click(move |_, window, cx| on_open_model_settings(window, cx))
                            .child("配置更多模型"),
                    ),
            );

        let mut list = div()
            .id("model-picker-scroll")
            .w_full()
            .min_w_0()
            .max_h(px(200.0))
            .overflow_y_scrollbar()
            .pr(px(theme::SCROLLBAR_GUTTER_PX))
            .flex()
            .flex_col()
            .gap_1p5();

        let mut row_idx = 0usize;
        for prof in props.llm_profiles {
            for model in &prof.models {
                let is_curr = prof.id == props.active_primary_profile_id
                    && model == props.active_primary_model;
                let pid = prof.id.clone();
                let m = model.clone();
                let cb = on_switch_primary_model.clone();
                let idx = row_idx;
                row_idx += 1;
                list = list.child(
                    div()
                        .id(("quick-model-opt", idx))
                        .w_full()
                        .min_w_0()
                        .px_2p5()
                        .py_1p5()
                        .rounded_lg()
                        .cursor_pointer()
                        .bg(if is_curr {
                            theme::accent_bg()
                        } else {
                            theme::bg_surface()
                        })
                        .border_1()
                        .border_color(if is_curr {
                            theme::border_focus()
                        } else {
                            theme::border_subtle()
                        })
                        .hover(move |s| {
                            if is_curr {
                                s.bg(theme::accent_bg()).border_color(theme::border_focus())
                            } else {
                                s.bg(theme::bg_hover()).border_color(theme::border_strong())
                            }
                        })
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .text_xs()
                        .on_click(move |_, _, cx| cb(pid.clone(), m.clone(), cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(theme::mono_font())
                                .font_weight(if is_curr {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if is_curr {
                                    theme::accent_text()
                                } else {
                                    theme::text_primary()
                                })
                                .truncate()
                                .child(model.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(theme::text_muted())
                                .child(prof.display_name.clone()),
                        ),
                );
            }
        }
        picker = picker.child(list).child(
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .truncate()
                .child(format!(
                    "当前高速旁路模型 (Fast): {}",
                    props.fast_model_label
                )),
        );
        panel = panel.child(theme::popover_reveal_transition(
            "model-picker-reveal",
            6.0,
            picker,
        ));
    }

    let model_btn_label = if !props.active_primary_model.trim().is_empty() {
        props.active_primary_model.to_string()
    } else {
        props.provider_label.to_string()
    };

    let ctx_label = if is_agent_view {
        if props.include_active_context {
            format!("参考标的: {}", props.active_symbol)
        } else {
            "独立 Agent 模式".to_string()
        }
    } else if props.include_active_context {
        format!("上下文: {}", props.active_symbol)
    } else {
        "上下文: 关闭".to_string()
    };
    let ctx_tooltip = if is_agent_view {
        "默认独立运行且不绑定标的，可按需开启当前标的与自选股上下文或随时解绑"
    } else {
        "开启时自动将当前标的与自选股清单注入智能体上下文，点击可切换开关"
    };

    let composer_toolbar_left = div()
        .min_w_0()
        .max_w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .child(
            div()
                .id("agent-model-picker-btn")
                .max_w(px(176.0))
                .min_w_0()
                .px_2()
                .py_1()
                .rounded_full()
                .cursor_pointer()
                .bg(if props.show_model_picker {
                    theme::accent_bg()
                } else {
                    theme::bg_elevated()
                })
                .border_1()
                .border_color(if props.show_model_picker {
                    theme::border_focus()
                } else {
                    theme::border_subtle()
                })
                .hover(|s| {
                    if props.show_model_picker {
                        s.bg(theme::accent_bg()).border_color(theme::border_focus())
                    } else {
                        s.bg(theme::bg_hover()).border_color(theme::border_strong())
                    }
                })
                .active(|s| s.bg(theme::bg_active_tab()))
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if props.show_model_picker {
                    theme::accent_text()
                } else {
                    theme::text_secondary()
                })
                .on_click(move |_, _, cx| on_toggle_model_picker(cx))
                .tooltip(|window, cx| {
                    Tooltip::new("快捷切换主力投研模型或打开模型配置").build(window, cx)
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .child(theme::icon_xs(IconName::Cpu, theme::accent_text())),
                )
                .child(div().min_w_0().truncate().child(model_btn_label))
                .child(div().flex_shrink_0().child(theme::icon_xs(
                    if props.show_model_picker {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronUp
                    },
                    theme::text_muted(),
                ))),
        )
        .child(
            div()
                .id("btn-toggle-ctx")
                .min_w_0()
                .max_w_full()
                .px_2()
                .py_1()
                .rounded_full()
                .cursor_pointer()
                .border_1()
                .border_color(if props.include_active_context {
                    theme::border_focus()
                } else {
                    theme::border_subtle()
                })
                .bg(if props.include_active_context {
                    theme::accent_bg()
                } else {
                    theme::bg_elevated()
                })
                .hover(|s| {
                    if props.include_active_context {
                        s.bg(theme::accent_bg()).border_color(theme::border_focus())
                    } else {
                        s.bg(theme::bg_hover()).border_color(theme::border_strong())
                    }
                })
                .active(|s| s.bg(theme::bg_active_tab()))
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .font_weight(if props.include_active_context {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if props.include_active_context {
                    theme::accent_text()
                } else {
                    theme::text_muted()
                })
                .on_click(move |_, _, cx| on_toggle_context(cx))
                .tooltip(move |window, cx| Tooltip::new(ctx_tooltip).build(window, cx))
                .child(
                    div().flex_shrink_0().child(theme::icon_xs(
                        IconName::Database,
                        if props.include_active_context {
                            theme::accent_text()
                        } else {
                            theme::text_muted()
                        },
                    )),
                )
                .child(div().min_w_0().truncate().child(ctx_label)),
        )
        .child({
            let on_imp = std::rc::Rc::clone(&on_import_files);
            div()
                .id("btn-import-files-expanded")
                .flex_shrink_0()
                .whitespace_nowrap()
                .px_2()
                .py_1()
                .rounded_full()
                .cursor_pointer()
                .border_1()
                .border_color(theme::border_subtle())
                .bg(theme::bg_elevated())
                .hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong()))
                .active(|s| s.bg(theme::bg_active_tab()))
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(theme::text_secondary())
                .on_click(move |_, window, cx| on_imp(window, cx))
                .tooltip(|window, cx| {
                    Tooltip::new("选择并导入本地文件（支持拖入窗口，供智能体与沙箱读取）")
                        .build(window, cx)
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .child(theme::icon_xs(IconName::Plus, theme::text_muted())),
                )
                .child("资料")
        });

    let usage_summary = format_usage_summary(props.usage);
    let usage_badge_wrap = div()
        .relative()
        .flex_shrink_0()
        .child(
            div()
                .id("composer-usage-badge")
                .whitespace_nowrap()
                .px_1p5()
                .py_0p5()
                .rounded_md()
                .cursor_pointer()
                .font_family(theme::mono_font())
                .text_xs()
                .text_color(if props.show_usage_popover {
                    theme::text_primary()
                } else {
                    theme::text_muted()
                })
                .bg(if props.show_usage_popover {
                    theme::bg_hover()
                } else {
                    theme::bg_surface()
                })
                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_secondary()))
                .on_hover(move |hovered, _, cx| on_hover_usage(*hovered, cx))
                .child(usage_summary),
        )
        .when(props.show_usage_popover, |el| {
            let cache_read_val = if props.usage.input_tokens > 0 {
                let pct = ((props.usage.cached_input_tokens as f64
                    / props.usage.input_tokens as f64)
                    * 100.0)
                    .clamp(0.0, 100.0);
                format!(
                    "{} ({pct:.0}%)",
                    format_thousands(props.usage.cached_input_tokens)
                )
            } else {
                format_thousands(props.usage.cached_input_tokens)
            };
            let usage_row = |label: &'static str, value: String, strong: bool| {
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .text_xs()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(if strong {
                                theme::text_primary()
                            } else {
                                theme::text_muted()
                            })
                            .font_weight(if strong {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(label),
                    )
                    .child(
                        div()
                            .font_family(theme::mono_font())
                            .font_weight(if strong {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if strong {
                                theme::accent_text()
                            } else {
                                theme::text_primary()
                            })
                            .child(value),
                    )
            };
            let usage_card = div()
                .w(px(252.0))
                .p_2p5()
                .rounded_xl()
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::border_strong())
                .shadow_lg()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .pb_1()
                        .border_b_1()
                        .border_color(theme::border_subtle())
                        .child("Token 用量明细"),
                )
                .child(usage_row(
                    "输入 (In)",
                    format_thousands(props.usage.input_tokens),
                    false,
                ))
                .child(usage_row(
                    "输出 (Out)",
                    format_thousands(props.usage.output_tokens),
                    false,
                ))
                .child(usage_row("缓存命中 (Cache Read)", cache_read_val, false))
                .child(usage_row(
                    "缓存写入 (Cache Write)",
                    format_thousands(props.usage.cache_creation_input_tokens),
                    false,
                ))
                .child(div().w_full().h(px(1.0)).my_0p5().bg(theme::border_subtle()))
                .child(usage_row(
                    "合计 (Total)",
                    format_thousands(props.usage.total_tokens),
                    true,
                ))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .text_xs()
                        .child(div().text_color(theme::text_muted()).child("工具调用"))
                        .child(
                            div()
                                .font_family(theme::mono_font())
                                .text_color(theme::text_secondary())
                                .child(format!("{} 次", props.usage.tool_calls_used)),
                        ),
                );
            el.child(
                div()
                    .absolute()
                    .bottom(px(30.0))
                    .right_0()
                    .child(theme::popover_reveal_transition(
                        "usage-popover-reveal",
                        4.0,
                        usage_card,
                    )),
            )
        });

    let composer_toolbar_right = div()
        .flex_shrink_0()
        .max_w_full()
        .ml_auto()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_1p5()
        .child(usage_badge_wrap)
        .when(props.is_running, |el| {
            let on_stop = on_cancel;
            el.child(
                div().flex_shrink_0().child(
                    Button::new("agent-stop")
                        .compact()
                        .danger()
                        .label("停止")
                        .on_click(move |_, _, cx| on_stop(cx)),
                ),
            )
        })
        .child(
            div()
                .flex_shrink_0()
                .when(props.is_running, |d| d.cursor_not_allowed())
                .child(
                    Button::new("agent-send")
                        .compact()
                        .primary()
                        .disabled(props.is_running)
                        .label(if props.is_running {
                            "推演中..."
                        } else {
                            "发送"
                        })
                        .on_click(move |_, window, cx| on_send(window, cx)),
                ),
        );

    let mut composer_box = div()
        .w_full()
        .min_w_0()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .p_2p5()
        .flex()
        .flex_col()
        .gap_2();

    if !props.workspace_files.is_empty() {
        let mut chips = div().w_full().flex().flex_wrap().gap_1();
        for (idx, file) in props.workspace_files.iter().take(6).enumerate() {
            let fid = file.id.clone();
            let on_rm = std::rc::Rc::clone(&on_remove_file);
            let tip = format!(
                "{} · {} ({})",
                file.id,
                file.summary,
                format_compact_bytes(file.size_bytes)
            );
            chips = chips.child(
                div()
                    .id(("composer-file-chip", idx))
                    .max_w(px(180.0))
                    .px_1p5()
                    .py_0p5()
                    .rounded_full()
                    .bg(theme::bg_elevated())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(theme::icon_xs(IconName::FileText, theme::accent_text()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(theme::text_secondary())
                            .truncate()
                            .child(file.name.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(theme::mono_font())
                            .text_color(theme::text_muted())
                            .child(format_compact_bytes(file.size_bytes)),
                    )
                    .child(
                        div()
                            .id(("composer-file-rm", idx))
                            .flex_shrink_0()
                            .p_0p5()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_hover()))
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .on_click(move |_, _, cx| on_rm(fid.clone(), cx))
                            .child(theme::icon_xs(IconName::X, theme::text_muted())),
                    ),
            );
        }
        composer_box = composer_box.child(chips);
    }

    composer_box = composer_box
        .child(
            div()
                .w_full()
                .min_w_0()
                .rounded_lg()
                .child(Input::new(props.prompt_input).cleanable(true)),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_x_2()
                .gap_y_1p5()
                .child(composer_toolbar_left)
                .child(composer_toolbar_right),
        );

    panel = panel.child(
        div()
            .px_2p5()
            .py_2()
            .border_t_1()
            .border_color(theme::border_subtle())
            .bg(panel_bg)
            .child(composer_box),
    );

    panel
}

fn render_sticky_todo_bar(
    plan: &ResearchPlan,
    expanded: bool,
    on_toggle_plan: Box<dyn Fn(&mut App)>,
) -> impl IntoElement {
    let total_steps = plan.steps.len().max(1);
    let done_steps = plan
        .steps
        .iter()
        .filter(|s| matches!(s.status, PlanStepStatus::Done | PlanStepStatus::Skipped))
        .count();
    let all_done = done_steps == plan.steps.len() && !plan.steps.is_empty();
    let in_progress_step = plan
        .steps
        .iter()
        .find(|s| matches!(s.status, PlanStepStatus::InProgress));
    let progress_ratio = (done_steps as f32 / total_steps as f32).clamp(0.0, 1.0);

    let current_hint = in_progress_step
        .map(|s| format!("进行中: {}", s.title))
        .or_else(|| {
            if all_done {
                Some("任务已完成".to_string())
            } else {
                plan.steps.first().map(|s| s.title.clone())
            }
        })
        .unwrap_or_else(|| "待分配".to_string());

    let mut box_el = div()
        .w_full()
        .min_w_0()
        .border_b_1()
        .border_color(theme::border_subtle())
        .bg(theme::bg_surface())
        .flex()
        .flex_col();

    let status_icon = if !expanded && in_progress_step.is_some() {
        Spinner::new()
            .with_size(Size::XSmall)
            .color(theme::accent_text())
            .into_any_element()
    } else if all_done {
        theme::icon_xs(IconName::Check, theme::status_ok()).into_any_element()
    } else {
        theme::icon_xs(IconName::Layers, theme::accent_text()).into_any_element()
    };

    let mut header_left = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap_1p5()
        .child(status_icon);

    if let Some(task_type) = &plan.task_type {
        header_left = header_left.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px_1p5()
                .py_0p5()
                .rounded_full()
                .bg(theme::accent_bg())
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::accent_text())
                .child(task_type.clone()),
        );
    }

    header_left = header_left.child(
        div()
            .flex_1()
            .min_w_0()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::text_primary())
            .truncate()
            .child(if expanded {
                "任务清单".to_string()
            } else {
                current_hint
            }),
    );

    box_el = box_el
        .child(
            div()
                .id("toggle-sticky-todo")
                .w_full()
                .min_w_0()
                .px_2p5()
                .py_1p5()
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_hover()))
                .active(|s| s.bg(theme::bg_active_tab()))
                .on_click(move |_, _, cx| on_toggle_plan(cx))
                .tooltip(|window, cx| {
                    Tooltip::new("点击展开或收起任务清单（自动按任务匹配投研方法论并动态更新）")
                        .build(window, cx)
                })
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(header_left)
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_family(theme::mono_font())
                                .text_color(if all_done {
                                    theme::status_ok()
                                } else {
                                    theme::text_secondary()
                                })
                                .child(format!("已完成 {done_steps}/{}", plan.steps.len())),
                        )
                        .child(theme::icon_xs(
                            if expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            },
                            theme::text_muted(),
                        )),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(2.0))
                .bg(theme::bg_root())
                .overflow_hidden()
                .child(div().h_full().w(relative(progress_ratio)).bg(if all_done {
                    theme::status_ok()
                } else {
                    theme::accent_primary()
                })),
        );

    if expanded {
        let mut steps_list = div()
            .id("sticky-todo-steps")
            .w_full()
            .min_w_0()
            .max_h(px(176.0))
            .overflow_y_scrollbar()
            .px_3()
            .py_2()
            .pr(px(theme::SCROLLBAR_GUTTER_PX))
            .bg(theme::bg_root())
            .flex()
            .flex_col()
            .gap_1p5();

        for step in &plan.steps {
            let status_indicator = match step.status {
                PlanStepStatus::Pending => div()
                    .size(px(12.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(5.0)).rounded_full().bg(theme::text_muted()))
                    .into_any_element(),
                PlanStepStatus::InProgress => Spinner::new()
                    .with_size(Size::XSmall)
                    .color(theme::accent_text())
                    .into_any_element(),
                PlanStepStatus::Done => {
                    theme::icon_xs(IconName::Check, theme::status_ok()).into_any_element()
                }
                PlanStepStatus::Skipped => div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px_1()
                    .rounded_full()
                    .bg(theme::bg_elevated())
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("跳过")
                    .into_any_element(),
                PlanStepStatus::Failed => {
                    theme::icon_xs(IconName::X, theme::status_err()).into_any_element()
                }
            };

            let mut step_body = div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xs()
                        .font_weight(if matches!(step.status, PlanStepStatus::InProgress) {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(match step.status {
                            PlanStepStatus::Done => theme::text_secondary(),
                            PlanStepStatus::InProgress => theme::text_primary(),
                            PlanStepStatus::Pending | PlanStepStatus::Skipped => {
                                theme::text_muted()
                            }
                            PlanStepStatus::Failed => theme::status_err(),
                        })
                        .child(step.title.clone()),
                );

            if let Some(detail) = &step.detail
                && !detail.trim().is_empty()
            {
                step_body = step_body.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(detail.clone()),
                );
            }

            steps_list = steps_list.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(div().pt(px(2.0)).child(status_indicator))
                    .child(step_body),
            );
        }
        box_el = box_el.child(theme::panel_reveal_transition(
            "sticky-todo-reveal",
            -4.0,
            150,
            steps_list,
        ));
    }

    box_el
}

fn agent_error_title(code: Option<&str>) -> &'static str {
    match code {
        Some("rate_limited") => "模型请求被限流",
        Some("provider_error") => "模型服务连接中断",
        Some("authentication_failed") | Some("missing_credential") => "模型凭证无效",
        Some("model_not_found") => "模型不可用",
        Some("timed_out") => "模型响应超时",
        Some("budget_or_context_exceeded") => "已达到上下文或预算上限",
        Some("invalid_model_payload") => "模型返回格式异常",
        Some("data_error") => "数据源请求失败",
        Some("storage_error") => "本地存储异常",
        _ => "研究任务中断",
    }
}

fn agent_error_hint(code: Option<&str>) -> &'static str {
    match code {
        Some("rate_limited") => "请稍后重试，或在顶部切换到其他可用模型。",
        Some("provider_error") => {
            "上游模型线路波动或供应商网关异常，可直接重试，或切换备用模型与 API 线路。"
        }
        Some("authentication_failed") | Some("missing_credential") => {
            "请前往「设置 → AI 模型配置」核对 API Key 与模型权限。"
        }
        Some("model_not_found") => "请在「设置 → AI 模型配置」确认模型 ID 是否受当前供应商支持。",
        Some("timed_out") => "请检查网络连通性，或降低单次任务复杂度后重试。",
        Some("budget_or_context_exceeded") => {
            "可新开对话，或在「设置 → Agent」调高 Token 预算与工具调用上限。"
        }
        Some("invalid_model_payload") => "建议重试，或切换支持严格 Tool Calling 的模型。",
        Some("data_error") => "请检查行情数据源与 FMP API Key 状态后重试。",
        Some("storage_error") => "请检查本地存储状态与磁盘空间后重试。",
        _ => "可直接重试，或切换到其他可用模型。",
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in s.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

fn friendly_agent_error(raw: &str, code: Option<&str>, retryable: bool) -> String {
    let cleaned = raw.trim();
    let lower = cleaned.to_ascii_lowercase();
    if lower.contains("502") || lower.contains("bad gateway") {
        return if retryable {
            "上游模型网关返回 502 Bad Gateway，供应商线路暂时不可用；已自动重试多次仍未恢复。"
                .to_string()
        } else {
            "上游模型网关返回 502 Bad Gateway，供应商线路暂时不可用。".to_string()
        };
    }
    if lower.contains("429")
        || lower.contains("rate limit")
        || lower.contains("too many requests")
        || code == Some("rate_limited")
    {
        return "供应商返回 429，当前请求过于频繁，请稍后重试或切换备用模型。".to_string();
    }
    if lower.contains("401")
        || lower.contains("403")
        || lower.contains("unauthorized")
        || lower.contains("invalid_api_key")
        || lower.contains("authentication")
        || matches!(
            code,
            Some("authentication_failed") | Some("missing_credential")
        )
    {
        return "供应商拒绝访问，请核对 API Key、账户额度与模型权限。".to_string();
    }
    if lower.contains("timed out") || lower.contains("timeout") || code == Some("timed_out") {
        return "模型请求超时，可能是网络抖动或上游响应过慢。".to_string();
    }
    if lower.contains("model not found")
        || lower.contains("model_not_found")
        || code == Some("model_not_found")
    {
        return "当前模型在该供应商下不可用，请重新选择模型或刷新模型列表。".to_string();
    }
    if lower.contains("context length")
        || lower.contains("maximum context")
        || lower.contains("too many tokens")
        || code == Some("budget_or_context_exceeded")
    {
        return "上下文或 Token 预算已超出上限，请新开对话或调高预算。".to_string();
    }
    let stripped = cleaned
        .strip_prefix("network or upstream provider error: ")
        .unwrap_or(cleaned);
    let stripped = stripped
        .strip_prefix("ProviderResponseError: ")
        .unwrap_or(stripped);
    truncate_chars(stripped, 320)
}

fn single_line_summary(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn render_assistant_turn_timeline(
    turn: &AssistantTurnState,
    active_stage_call_id: Option<&str>,
    thinking_scroll_handles: &std::collections::HashMap<(usize, usize), ScrollHandle>,
    on_toggle_segment: ToggleSegmentCb,
    on_select_tool_call: Option<SelectToolCallCb>,
    on_open_artifact: OpenArtifactCb,
    on_retry_last: RetryLastCb,
) -> impl IntoElement {
    let mut card = div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap_1p5();

    if turn.segments.is_empty() && turn.is_running && turn.error.is_none() && !turn.cancelled {
        card = card.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .text_xs()
                .text_color(theme::text_muted())
                .child(
                    Spinner::new()
                        .with_size(Size::XSmall)
                        .color(theme::accent_text()),
                )
                .child("正在规划与调取工具..."),
        );
    }

    for seg in turn.segments.iter() {
        let seg_content = match seg {
            TimelineSegment::Thinking {
                id,
                text,
                collapsed,
                finished,
            } => {
                let seg_id = *id;
                let turn_id = turn.turn_id;
                let toggle_cb = on_toggle_segment.clone();
                let char_count = text.chars().count();
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id(("seg-think", turn_id * 10_000 + seg_id))
                            .w_full()
                            .min_w_0()
                            .px_2()
                            .py_1()
                            .rounded_lg()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_hover()))
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .on_click(move |_, _, cx| toggle_cb(turn_id, seg_id, cx))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(if !finished {
                                Spinner::new()
                                    .with_size(Size::XSmall)
                                    .color(theme::accent_text())
                                    .into_any_element()
                            } else {
                                theme::icon_xs(IconName::Brain, theme::text_muted())
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if !finished {
                                        theme::text_primary()
                                    } else {
                                        theme::text_muted()
                                    })
                                    .child(if !finished { "思考中" } else { "思考" }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .text_color(theme::text_muted())
                                    .child(format!("{char_count} 字")),
                            )
                            .child(div().flex_1())
                            .child(theme::icon_xs(
                                if *collapsed {
                                    IconName::ChevronRight
                                } else {
                                    IconName::ChevronDown
                                },
                                theme::text_muted(),
                            )),
                    )
                    .when(!*collapsed, |el| {
                        let body = if !*finished {
                            if let Some(handle) = thinking_scroll_handles.get(&(turn_id, seg_id)) {
                                let scroll_area = div()
                                    .id(("seg-think-scroll", turn_id * 10_000 + seg_id))
                                    .w_full()
                                    .h_full()
                                    .min_w_0()
                                    .overflow_y_scroll()
                                    .track_scroll(handle)
                                    .pr(px(theme::SCROLLBAR_GUTTER_PX))
                                    .child(
                                        div()
                                            .flex_none()
                                            .w_full()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(text.clone()),
                                    );
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .h(px(120.0))
                                    .overflow_hidden()
                                    .relative()
                                    .child(scroll_area)
                                    .vertical_scrollbar(handle)
                                    .into_any_element()
                            } else {
                                div()
                                    .id(("seg-think-scroll", turn_id * 10_000 + seg_id))
                                    .w_full()
                                    .min_w_0()
                                    .h(px(120.0))
                                    .overflow_y_scrollbar()
                                    .pr(px(theme::SCROLLBAR_GUTTER_PX))
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(text.clone())
                                    .into_any_element()
                            }
                        } else {
                            div()
                                .id(("seg-think-scroll", turn_id * 10_000 + seg_id))
                                .w_full()
                                .min_w_0()
                                .max_h(px(260.0))
                                .overflow_y_scrollbar()
                                .pr(px(theme::SCROLLBAR_GUTTER_PX))
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child(text.clone())
                                .into_any_element()
                        };

                        el.child(theme::panel_reveal_transition(
                            ("seg-think-reveal", turn_id * 10_000 + seg_id),
                            -4.0,
                            150,
                            div().w_full().min_w_0().mt_1().pl_2().child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .pl_3()
                                    .border_l_1()
                                    .border_color(theme::border_subtle())
                                    .py_1()
                                    .child(body),
                            ),
                        ))
                    })
                    .into_any_element()
            }
            TimelineSegment::Text {
                id,
                text,
                streaming,
            } => {
                let md_source = if *streaming {
                    format!("{text} ▌")
                } else {
                    text.clone()
                };
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .px_1()
                    .child(theme::markdown_view_chat(
                        ("seg-md", turn.turn_id * 10_000 + *id),
                        md_source,
                    ))
                    .into_any_element()
            }
            TimelineSegment::ToolGroup {
                id,
                calls,
                expanded,
            } => {
                let seg_id = *id;
                let turn_id = turn.turn_id;
                let toggle_cb = on_toggle_segment.clone();
                let total_tools = calls.len();
                let any_running = calls.iter().any(|c| c.succeeded.is_none());
                let failed_count = calls.iter().filter(|c| c.succeeded == Some(false)).count();
                let total_ms: u64 = calls.iter().filter_map(|c| c.duration_ms).sum();

                let single_completed = if total_tools == 1 && !*expanded {
                    calls[0].succeeded.is_some().then_some(&calls[0])
                } else {
                    None
                };

                let (header_title, header_summary, header_meta) = if let Some(c) = single_completed {
                    let meta = if c.succeeded == Some(false) {
                        "异常".to_string()
                    } else {
                        c.duration_ms
                            .map(|ms| format!("{ms}ms"))
                            .unwrap_or_else(|| "完成".to_string())
                    };
                    (
                        c.tool_name.clone(),
                        single_line_summary(&c.status_text),
                        meta,
                    )
                } else if total_tools == 1 {
                    let c = &calls[0];
                    if c.succeeded.is_none() {
                        (format!("调用 {}", c.tool_name), String::new(), String::new())
                    } else if c.succeeded == Some(false) {
                        (
                            format!("调用 {}", c.tool_name),
                            String::new(),
                            "异常".to_string(),
                        )
                    } else {
                        (
                            format!("调用 {}", c.tool_name),
                            String::new(),
                            format!("{}ms", c.duration_ms.unwrap_or(0)),
                        )
                    }
                } else if any_running {
                    ("工具调用中".to_string(), String::new(), format!("{total_tools} 项"))
                } else if failed_count > 0 {
                    (
                        "工具调用".to_string(),
                        String::new(),
                        format!("{total_tools} 项 · {failed_count} 异常 · {total_ms}ms"),
                    )
                } else {
                    (
                        "工具调用".to_string(),
                        String::new(),
                        format!("{total_tools} 项 · {total_ms}ms"),
                    )
                };

                let tool_icon = if any_running && !*expanded {
                    Spinner::new()
                        .with_size(Size::XSmall)
                        .color(theme::accent_text())
                        .into_any_element()
                } else if failed_count > 0 {
                    theme::icon_xs(IconName::CircleAlert, theme::status_err()).into_any_element()
                } else if !any_running && total_tools > 0 {
                    theme::icon_xs(IconName::Check, theme::status_ok()).into_any_element()
                } else {
                    theme::icon_xs(IconName::Wrench, theme::text_muted()).into_any_element()
                };

                let mut header_btn = div()
                    .id(("seg-tool", turn_id * 10_000 + seg_id))
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .px_2()
                    .py_1()
                    .rounded_lg()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_hover()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .on_click(move |_, _, cx| toggle_cb(turn_id, seg_id, cx))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_shrink_0().child(tool_icon));

                if single_completed.is_some() {
                    header_btn = header_btn.child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(170.0))
                            .font_family(theme::mono_font())
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if failed_count > 0 {
                                theme::status_err()
                            } else {
                                theme::text_secondary()
                            })
                            .truncate()
                            .child(header_title),
                    );
                    if !header_summary.is_empty() {
                        header_btn = header_btn.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .truncate()
                                .child(header_summary),
                        );
                    } else {
                        header_btn = header_btn.child(div().flex_1());
                    }
                } else {
                    header_btn = header_btn.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(theme::mono_font())
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if failed_count > 0 {
                                theme::status_err()
                            } else {
                                theme::text_secondary()
                            })
                            .truncate()
                            .child(header_title),
                    );
                }

                header_btn = header_btn
                    .when(!header_meta.is_empty(), |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_xs()
                                .font_family(theme::mono_font())
                                .text_color(if failed_count > 0 {
                                    theme::status_err()
                                } else {
                                    theme::text_muted()
                                })
                                .child(header_meta),
                        )
                    })
                    .child(
                        div().flex_shrink_0().child(theme::icon_xs(
                            if *expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            },
                            theme::text_muted(),
                        )),
                    );

                let mut group_box = div().w_full().min_w_0().flex().flex_col().child(header_btn);

                if *expanded {
                    let mut list = div()
                        .w_full()
                        .min_w_0()
                        .pl_3()
                        .border_l_1()
                        .border_color(theme::border_subtle())
                        .py_1()
                        .flex()
                        .flex_col()
                        .gap_1p5();
                    for (tc_idx, tc) in calls.iter().enumerate() {
                        let is_selected = active_stage_call_id == Some(tc.call_id.as_str());
                        let is_completed = tc.succeeded.is_some();

                        let item_el = if is_completed {
                            let ok = tc.succeeded == Some(true);
                            let status_icon = if ok {
                                theme::icon_xs(IconName::Check, theme::status_ok())
                            } else {
                                theme::icon_xs(IconName::CircleAlert, theme::status_err())
                            };
                            let summary = single_line_summary(&tc.status_text);
                            let badge = div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_xs()
                                .font_family(theme::mono_font())
                                .text_color(if ok {
                                    theme::status_ok()
                                } else {
                                    theme::status_err()
                                })
                                .child(if ok {
                                    tc.duration_ms
                                        .map(|ms| format!("{ms}ms"))
                                        .unwrap_or_else(|| "完成".to_string())
                                } else {
                                    "异常".to_string()
                                });
                            let name_el = div()
                                .flex_shrink_0()
                                .max_w(px(170.0))
                                .font_family(theme::mono_font())
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if is_selected && on_select_tool_call.is_some() {
                                    theme::accent_text()
                                } else {
                                    theme::text_primary()
                                })
                                .truncate()
                                .child(tc.tool_name.clone());
                            let summary_el = if !summary.is_empty() {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .truncate()
                                    .child(summary)
                                    .into_any_element()
                            } else {
                                div().flex_1().into_any_element()
                            };

                            if let Some(select_cb) = &on_select_tool_call {
                                let call_id = tc.call_id.clone();
                                let cb = select_cb.clone();
                                div()
                                    .id((
                                        "seg-tool-call",
                                        turn_id * 1_000_000 + seg_id * 1_000 + tc_idx,
                                    ))
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .px_2()
                                    .py_1()
                                    .rounded_lg()
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(if is_selected {
                                        theme::border_focus()
                                    } else {
                                        theme::border_subtle()
                                    })
                                    .bg(if is_selected {
                                        theme::accent_bg()
                                    } else {
                                        theme::bg_surface()
                                    })
                                    .hover(move |s| {
                                        if is_selected {
                                            s.bg(theme::accent_bg())
                                                .border_color(theme::border_focus())
                                        } else {
                                            s.bg(theme::bg_hover())
                                                .border_color(theme::border_strong())
                                        }
                                    })
                                    .active(|s| s.bg(theme::bg_active_tab()))
                                    .on_click(move |_, _, cx| cb(call_id.clone(), cx))
                                    .tooltip(|window, cx| {
                                        Tooltip::new("点击在右侧侧边栏查看该工具步骤详情与结构化数据")
                                            .build(window, cx)
                                    })
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_shrink_0().child(status_icon))
                                    .child(name_el)
                                    .child(summary_el)
                                    .child(badge)
                                    .into_any_element()
                            } else {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .py_0p5()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_shrink_0().child(status_icon))
                                    .child(name_el)
                                    .child(summary_el)
                                    .child(badge)
                                    .into_any_element()
                            }
                        } else {
                            let header_row = div()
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
                                        .font_family(theme::mono_font())
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if is_selected && on_select_tool_call.is_some()
                                        {
                                            theme::accent_text()
                                        } else {
                                            theme::text_primary()
                                        })
                                        .truncate()
                                        .child(tc.tool_name.clone()),
                                )
                                .child(
                                    Spinner::new()
                                        .with_size(Size::XSmall)
                                        .color(theme::accent_text()),
                                );

                            let args_row = (!tc.args_preview.is_empty()).then(|| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .font_family(theme::mono_font())
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .truncate()
                                    .child(tc.args_preview.clone())
                            });

                            let status_row = div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child(tc.status_text.clone());

                            if let Some(select_cb) = &on_select_tool_call {
                                let call_id = tc.call_id.clone();
                                let cb = select_cb.clone();
                                div()
                                    .id((
                                        "seg-tool-call",
                                        turn_id * 1_000_000 + seg_id * 1_000 + tc_idx,
                                    ))
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .px_2()
                                    .py_1p5()
                                    .rounded_lg()
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(if is_selected {
                                        theme::border_focus()
                                    } else {
                                        theme::border_subtle()
                                    })
                                    .bg(if is_selected {
                                        theme::accent_bg()
                                    } else {
                                        theme::bg_surface()
                                    })
                                    .hover(move |s| {
                                        if is_selected {
                                            s.bg(theme::accent_bg())
                                                .border_color(theme::border_focus())
                                        } else {
                                            s.bg(theme::bg_hover())
                                                .border_color(theme::border_strong())
                                        }
                                    })
                                    .active(|s| s.bg(theme::bg_active_tab()))
                                    .on_click(move |_, _, cx| cb(call_id.clone(), cx))
                                    .tooltip(|window, cx| {
                                        Tooltip::new("点击在右侧侧边栏查看该工具步骤详情与结构化数据")
                                            .build(window, cx)
                                    })
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(header_row)
                                    .when_some(args_row, |el, row| el.child(row))
                                    .child(status_row)
                                    .into_any_element()
                            } else {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(header_row)
                                    .when_some(args_row, |el, row| el.child(row))
                                    .child(status_row)
                                    .into_any_element()
                            }
                        };

                        list = list.child(item_el);
                    }
                    group_box = group_box.child(theme::panel_reveal_transition(
                        ("seg-tool-reveal", turn_id * 10_000 + seg_id),
                        -4.0,
                        150,
                        div().w_full().min_w_0().mt_1().pl_2().child(list),
                    ));
                }

                group_box.into_any_element()
            }
            TimelineSegment::Status { stage, message, .. } => {
                let status_icon = if stage == "retrying" {
                    Spinner::new()
                        .with_size(Size::XSmall)
                        .color(theme::accent_text())
                        .into_any_element()
                } else {
                    theme::icon_xs(IconName::Info, theme::text_muted()).into_any_element()
                };
                div()
                    .w_full()
                    .min_w_0()
                    .px_2()
                    .py_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(status_icon)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(message.clone()),
                    )
                    .into_any_element()
            }
        };

        card = card.child(seg_content);
    }

    if !turn.artifacts.is_empty() {
        let mut arts_box = div().w_full().min_w_0().pt_1().flex().flex_col().gap_1();
        for (idx, art) in turn.artifacts.iter().enumerate() {
            let aid = art.id.clone();
            let cb = on_open_artifact.clone();
            arts_box = arts_box.child(
                div()
                    .id(("panel-art", turn.turn_id * 100 + idx))
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .px_2p5()
                    .py_1p5()
                    .rounded_lg()
                    .cursor_pointer()
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .on_click(move |_, window, cx| cb(aid.clone(), window, cx))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(theme::icon_xs(IconName::Bookmark, theme::accent_text()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .truncate()
                                    .child(art.title.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px_1p5()
                            .py_0p5()
                            .rounded_full()
                            .font_family(theme::mono_font())
                            .bg(theme::bg_elevated())
                            .text_color(theme::accent_text())
                            .child(format!("{} 证据", art.evidence_count)),
                    ),
            );
        }
        card = card.child(arts_box);
    }

    if let Some(err) = &turn.error {
        let code = turn.error_code.as_deref();
        let title = agent_error_title(code);
        let body = friendly_agent_error(err, code, turn.error_retryable);
        let hint = agent_error_hint(code);
        let raw_tip = err.clone();
        let mut err_card = div()
            .w_full()
            .min_w_0()
            .rounded_xl()
            .bg(theme::bg_surface())
            .border_1()
            .border_color(theme::status_err())
            .p_3()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(theme::icon_xs(IconName::CircleAlert, theme::status_err()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child(title),
                    )
                    .when(turn.error_retryable, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(theme::bg_elevated())
                                .text_xs()
                                .text_color(theme::status_err())
                                .child("可重试"),
                        )
                    }),
            )
            .child(
                div()
                    .id(("agent-error-body", turn.turn_id))
                    .w_full()
                    .min_w_0()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .tooltip(move |window, cx| {
                        Tooltip::new(format!("原始错误：{raw_tip}")).build(window, cx)
                    })
                    .child(body),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(hint),
            );
        if turn.error_retryable {
            let retry_cb = on_retry_last.clone();
            err_card = err_card.child(
                div().flex().items_center().gap_2().pt_0p5().child(
                    Button::new("agent-retry-last")
                        .compact()
                        .primary()
                        .label("重试上一条")
                        .on_click(move |_, _, cx| retry_cb(cx)),
                ),
            );
        }
        card = card.child(theme::section_reveal_transition(
            ("agent-err-reveal", turn.turn_id),
            err_card,
        ));
    } else if turn.cancelled {
        card = card.child(
            div()
                .w_full()
                .min_w_0()
                .px_2()
                .py_1()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .text_color(theme::text_muted())
                .child(theme::icon_xs(IconName::CircleX, theme::text_muted()))
                .child("已停止本次运行"),
        );
    }

    card
}

type QuickPromptHandler = std::rc::Rc<Box<dyn Fn(String, Option<String>, &mut App)>>;

fn render_agent_view_starter_cards(on_quick_prompt: QuickPromptHandler) -> impl IntoElement {
    let mut box_el = div().flex().flex_col().gap_2p5();

    box_el = box_el.child(
        div()
            .px_1()
            .pt_1()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_primary())
                    .child("从一项研究任务开始"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("默认独立运行，按需挂载标的上下文，所有结论附带可追溯证据链。"),
            ),
    );

    let starters = [
        (
            IconName::FileText,
            "深度公司研究",
            "研究报告",
            "拉取目标公司报价、三大报表与估值假设，串联基本面拆解和 DCF 测算，生成可追溯投资备忘录。",
            "请开展一次深度公司研究：先与我确认目标公司（或从自选股中挑选待研标的），再串联报价、三大财务报表、同业对标与 DCF 估值，生成带完整证据链的投资备忘录产物。",
            Some("investment-memo"),
        ),
        (
            IconName::Terminal,
            "Python 沙箱量化建模",
            "Wasm 沙箱",
            "在本地隔离 Python 内核中执行收益统计、相关性检验、回归分析与蒙特卡洛模拟，输出图表与数据表。",
            "请使用 run_python_analysis 在本地 Python Wasm 沙箱中开展量化建模，基于可用行情与自选股日 K 线计算收益率、波动率与相关性矩阵，并通过 folio.emit_metrics / folio.emit_table / folio.emit_series 输出结构化结果。",
            Some("quant-analysis"),
        ),
        (
            IconName::Layers,
            "多标的行业对标",
            "横向比较",
            "对比同业或自选股中多家公司的估值倍数、盈利能力、成长性与现金流质量，定位相对优势与预期差。",
            "请执行多标的行业对标分析：筛选当前自选股或指定赛道内的可比公司，横向对比估值倍数、毛利率、净利率、ROE 与自由现金流，并落盘可追溯的行业对标产物。",
            Some("sector-research"),
        ),
        (
            IconName::BookOpen,
            "本地资料与自选股综合分析",
            "资料与组合",
            "结合已导入的本地研报、财报文件与自选股清单，交叉核验关键指标并梳理风险敞口与后续研究清单。",
            "请盘点工作区已导入的本地资料与当前自选股清单，提炼核心论点、交叉核验关键财务与行情数据，分析组合集中度与风险暴露，并给出下一步研究建议。",
            Some("portfolio-analysis"),
        ),
    ];

    let mut cards = div().flex().flex_col().gap_2();
    for (idx, (icon, title, tag, desc, prompt, skill)) in starters.into_iter().enumerate() {
        let cb = on_quick_prompt.clone();
        let prompt_owned = prompt.to_string();
        let sk = skill.map(ToString::to_string);
        cards = cards.child(
            div()
                .id(("agent-starter-card", idx))
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .p_3()
                .rounded_xl()
                .cursor_pointer()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(if idx == 0 {
                    theme::border_strong()
                } else {
                    theme::border_subtle()
                })
                .hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_focus()))
                .active(|s| s.bg(theme::bg_active_tab()))
                .on_click(move |_, _, cx| cb(prompt_owned.clone(), sk.clone(), cx))
                .flex()
                .items_start()
                .gap_2p5()
                .child(
                    div()
                        .flex_shrink_0()
                        .mt_0p5()
                        .size(px(28.0))
                        .rounded_lg()
                        .bg(theme::accent_bg())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(theme::icon_xs(icon, theme::accent_text())),
                )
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
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .truncate()
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(theme::bg_elevated())
                                        .text_xs()
                                        .text_color(if idx == 0 {
                                            theme::accent_text()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child(tag),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child(desc),
                        ),
                ),
        );
    }

    box_el = box_el.child(cards);
    box_el
}

fn render_empty_starter_cards(
    active_symbol: &str,
    on_quick_prompt: QuickPromptHandler,
) -> impl IntoElement {
    let mut box_el = div().flex().flex_col().gap_2p5();

    box_el = box_el.child(
        div()
            .px_1()
            .pt_1()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_primary())
                    .child(format!("围绕 {active_symbol} 开展研究")),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("预设流程与自定义指令均附原始证据链。"),
            ),
    );

    // 主推荐任务卡片
    let cb_primary = on_quick_prompt.clone();
    let prompt_primary = format!(
        "请为 {active_symbol} 撰写一份结构化投资备忘录 (Investment Memo)，结合财报数据与 DCF 估值给出核心论点与风险边界，并落盘为可追溯研究产物。"
    );
    box_el = box_el.child(
        div()
            .id("starter-card-primary")
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .p_3()
            .rounded_xl()
            .cursor_pointer()
            .bg(theme::bg_surface())
            .border_1()
            .border_color(theme::border_strong())
            .hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_focus()))
            .active(|s| s.bg(theme::bg_active_tab()))
            .on_click(move |_, _, cx| {
                cb_primary(
                    prompt_primary.clone(),
                    Some("investment-memo".to_string()),
                    cx,
                )
            })
            .flex()
            .items_start()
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
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text_primary())
                                    .truncate()
                                    .child("撰写完整投资备忘录"),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::accent_text())
                                    .child("主流程"),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child("串联基本面财报、同业对标与 DCF 安全边际，输出可追溯研报产物。"),
                    ),
            ),
    );

    let secondary_starters = [
        (
            "DCF 内在价值测算",
            "估值模型",
            format!(
                "请对 {active_symbol} 执行 DCF 内在价值测算，给出核心财务假设、隐含上涨空间与 WACC 敏感性分析。"
            ),
            Some("dcf-valuation"),
        ),
        (
            "三大报表深度体检",
            "基本面",
            format!(
                "请对 {active_symbol} 最新利润表、资产负债表与现金流量表进行深度体检，指出核心亮点与潜在风险。"
            ),
            Some("fundamental-analysis"),
        ),
        (
            "Python 蒙特卡洛量化模拟",
            "Wasm 沙箱",
            format!(
                "请使用 run_python_analysis 结合当前自选股与 {active_symbol} 过去一年日 K 线运行蒙特卡洛估值模拟与收益率相关性检验，通过 folio.emit_metrics / folio.emit_table / folio.emit_series 输出可视化结果。"
            ),
            Some("quant-analysis"),
        ),
    ];

    let mut list_box = div()
        .p_1()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_0p5();

    for (idx, (title, tag, prompt, skill)) in secondary_starters.into_iter().enumerate() {
        let cb = on_quick_prompt.clone();
        let sk = skill.map(ToString::to_string);
        list_box = list_box.child(
            div()
                .id(("starter-row", idx))
                .px_2p5()
                .py_1p5()
                .rounded_lg()
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_hover()))
                .active(|s| s.bg(theme::bg_active_tab()))
                .on_click(move |_, _, cx| cb(prompt.clone(), sk.clone(), cx))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .min_w_0()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(tag),
                ),
        );
    }

    box_el = box_el.child(list_box);
    box_el
}

/// 从持久化 `agent_events` 重放并还原历史研究会话时间线。
pub(crate) fn format_compact_bytes(size_bytes: i64) -> String {
    let b = size_bytes.max(0) as f64;
    if b < 1024.0 {
        format!("{}B", size_bytes.max(0))
    } else if b < 1024.0 * 1024.0 {
        format!("{:.1}KB", b / 1024.0)
    } else {
        format!("{:.1}MB", b / (1024.0 * 1024.0))
    }
}

fn format_compact_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.2}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}K", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().enumerate() {
        if idx > 0 && (s.len() - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn format_usage_summary(usage: &TokenUsage) -> String {
    if usage.total_tokens == 0 {
        return "0 tok".to_string();
    }
    let in_s = format_compact_tokens(usage.input_tokens);
    let out_s = format_compact_tokens(usage.output_tokens);
    if usage.cached_input_tokens > 0 {
        let cache_s = format_compact_tokens(usage.cached_input_tokens);
        format!("In {in_s} · Out {out_s} · Cache {cache_s}")
    } else if usage.input_tokens == 0 && usage.output_tokens == 0 {
        format!("{} tok", format_compact_tokens(usage.total_tokens))
    } else {
        format!("In {in_s} · Out {out_s}")
    }
}

pub fn replay_session_events_to_entries(
    session: &SessionRecord,
    events: &[AgentEventRecord],
) -> Vec<ChatEntry> {
    let mut entries = vec![ChatEntry::User {
        text: session.title.clone(),
    }];
    let mut turn = AssistantTurnState {
        turn_id: 1,
        is_running: false,
        segments: Vec::new(),
        artifacts: Vec::new(),
        error: session.error_message.clone(),
        error_code: None,
        error_retryable: false,
        cancelled: SessionStatus::parse(&session.status) == SessionStatus::Cancelled,
    };
    let mut next_seg_id: usize = 1;

    for row in events {
        let Ok(evt) = serde_json::from_str::<AgentEvent>(&row.payload_json) else {
            continue;
        };
        match evt {
            AgentEvent::ReasoningDelta(delta) => {
                while matches!(turn.segments.last(), Some(TimelineSegment::Status { .. })) {
                    turn.segments.pop();
                }
                if let Some(TimelineSegment::Thinking { text, .. }) = turn.segments.last_mut() {
                    text.push_str(&delta);
                } else {
                    let id = next_seg_id;
                    next_seg_id += 1;
                    turn.segments.push(TimelineSegment::Thinking {
                        id,
                        text: delta,
                        collapsed: true,
                        finished: true,
                    });
                }
            }
            AgentEvent::TextDelta(delta) => {
                while matches!(turn.segments.last(), Some(TimelineSegment::Status { .. })) {
                    turn.segments.pop();
                }
                if let Some(TimelineSegment::Text { text, .. }) = turn.segments.last_mut() {
                    text.push_str(&delta);
                } else {
                    let id = next_seg_id;
                    next_seg_id += 1;
                    turn.segments.push(TimelineSegment::Text {
                        id,
                        text: delta,
                        streaming: false,
                    });
                }
            }
            AgentEvent::ToolCallStarted(tc) => {
                while matches!(turn.segments.last(), Some(TimelineSegment::Status { .. })) {
                    turn.segments.pop();
                }
                let item = ToolCardItem {
                    call_id: tc.call_id,
                    tool_name: tc.tool_name,
                    args_preview: tc.redacted_args.to_string(),
                    status_text: "执行中".to_string(),
                    succeeded: None,
                    duration_ms: None,
                };
                if let Some(TimelineSegment::ToolGroup { calls, .. }) = turn.segments.last_mut() {
                    calls.push(item);
                } else {
                    let id = next_seg_id;
                    next_seg_id += 1;
                    turn.segments.push(TimelineSegment::ToolGroup {
                        id,
                        calls: vec![item],
                        expanded: false,
                    });
                }
            }
            AgentEvent::ToolCallCompleted(tr) => {
                for seg in &mut turn.segments {
                    if let TimelineSegment::ToolGroup { calls, .. } = seg
                        && let Some(call) = calls.iter_mut().find(|c| c.call_id == tr.call_id)
                    {
                        call.succeeded = Some(tr.succeeded);
                        call.duration_ms = Some(tr.duration_ms);
                        call.status_text = tr.summary.clone();
                    }
                }
            }
            AgentEvent::ArtifactCreated(art) => {
                if !turn.artifacts.iter().any(|a| a.id == art.id) {
                    turn.artifacts.push(art);
                }
            }
            AgentEvent::RunCompleted { final_text, .. } => {
                while matches!(turn.segments.last(), Some(TimelineSegment::Status { .. })) {
                    turn.segments.pop();
                }
                let has_text = turn.segments.iter().any(
                    |s| matches!(s, TimelineSegment::Text { text, .. } if !text.trim().is_empty()),
                );
                if !has_text && !final_text.trim().is_empty() {
                    let id = next_seg_id;
                    next_seg_id += 1;
                    turn.segments.push(TimelineSegment::Text {
                        id,
                        text: final_text,
                        streaming: false,
                    });
                }
                turn.error = None;
            }
            AgentEvent::StatusNotice(notice) => {
                if let Some(TimelineSegment::Status {
                    stage,
                    message,
                    retry_attempt,
                    retry_max_attempts,
                    ..
                }) = turn.segments.last_mut()
                {
                    *stage = notice.stage;
                    *message = notice.message;
                    *retry_attempt = notice.retry_attempt;
                    *retry_max_attempts = notice.retry_max_attempts;
                } else {
                    turn.segments.push(TimelineSegment::Status {
                        stage: notice.stage,
                        message: notice.message,
                        retry_attempt: notice.retry_attempt,
                        retry_max_attempts: notice.retry_max_attempts,
                    });
                }
            }
            AgentEvent::RunFailed {
                error,
                error_code,
                retryable,
                ..
            } => {
                while matches!(turn.segments.last(), Some(TimelineSegment::Status { .. })) {
                    turn.segments.pop();
                }
                turn.error = Some(error);
                turn.error_code = error_code;
                turn.error_retryable = retryable;
            }
            AgentEvent::Cancelled { .. } => {
                while matches!(turn.segments.last(), Some(TimelineSegment::Status { .. })) {
                    turn.segments.pop();
                }
                turn.cancelled = true;
            }
            _ => {}
        }
    }

    if !turn.segments.is_empty()
        || !turn.artifacts.is_empty()
        || turn.error.is_some()
        || turn.cancelled
    {
        entries.push(ChatEntry::AssistantTurn(turn));
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::{
        ChatEntry, TimelineSegment, friendly_agent_error, replay_session_events_to_entries,
        skill_display_name, skill_tooltip_text,
    };
    use folio_agent::{AgentEvent, ArtifactSummary, ToolCallEvent, ToolResultEvent};
    use folio_storage::{AgentEventRecord, SessionRecord};

    #[test]
    fn all_workspace_skills_have_localized_names_and_tooltips() {
        let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let skills_dir = manifest_dir.join("../../skills");
        let entries = std::fs::read_dir(&skills_dir).expect("read skills directory");
        let mut count = 0usize;
        for entry in entries.flatten() {
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                let id = entry.file_name().to_string_lossy().to_string();
                let mapped = skill_display_name(&id, "FALLBACK");
                assert_ne!(
                    mapped, "FALLBACK",
                    "skill directory `{id}` is missing Chinese display mapping"
                );
                let tip = skill_tooltip_text(Some(&id));
                assert_ne!(
                    tip, "启用该投研方法论指导智能体的分析步骤与输出格式",
                    "skill directory `{id}` is missing specific Chinese tooltip"
                );
                count += 1;
            }
        }
        assert!(count >= 7, "expected at least 7 skills, got {count}");
    }

    #[test]
    fn replay_session_events_restores_timeline_cleanly() {
        let session = SessionRecord {
            id: "sess-replay-1".to_string(),
            workspace_id: None,
            title: "NVDA 估值复盘".to_string(),
            symbol: Some("NVDA".to_string()),
            skill_name: Some("dcf-valuation".to_string()),
            provider_id: Some("mock-demo".to_string()),
            status: "completed".to_string(),
            token_budget: 400_000,
            tool_call_budget: 32,
            tokens_used: 1200,
            tool_calls_used: 1,
            error_message: None,
            created_at: "2026-12-09T00:00:00Z".to_string(),
            updated_at: "2026-12-09T00:01:00Z".to_string(),
        };
        let events = vec![
            AgentEventRecord {
                id: 1,
                session_id: "sess-replay-1".to_string(),
                seq: 1,
                event_type: "reasoning_delta".to_string(),
                payload_json: serde_json::to_string(&AgentEvent::ReasoningDelta(
                    "核对最新报价".to_string(),
                ))
                .unwrap(),
                created_at: String::new(),
            },
            AgentEventRecord {
                id: 2,
                session_id: "sess-replay-1".to_string(),
                seq: 2,
                event_type: "tool_call_started".to_string(),
                payload_json: serde_json::to_string(&AgentEvent::ToolCallStarted(ToolCallEvent {
                    call_id: "c1".to_string(),
                    tool_name: "get_quote".to_string(),
                    redacted_args: serde_json::json!({ "symbol": "NVDA" }),
                    started_at: chrono::Utc::now(),
                }))
                .unwrap(),
                created_at: String::new(),
            },
            AgentEventRecord {
                id: 3,
                session_id: "sess-replay-1".to_string(),
                seq: 3,
                event_type: "tool_call_completed".to_string(),
                payload_json: serde_json::to_string(&AgentEvent::ToolCallCompleted(
                    ToolResultEvent {
                        call_id: "c1".to_string(),
                        tool_name: "get_quote".to_string(),
                        succeeded: true,
                        summary: "NVDA $140.50".to_string(),
                        artifact_ids: vec![],
                        evidence: vec![],
                        structured_data: None,
                        duration_ms: 15,
                    },
                ))
                .unwrap(),
                created_at: String::new(),
            },
            AgentEventRecord {
                id: 4,
                session_id: "sess-replay-1".to_string(),
                seq: 4,
                event_type: "artifact_created".to_string(),
                payload_json: serde_json::to_string(&AgentEvent::ArtifactCreated(
                    ArtifactSummary {
                        id: "art-1".to_string(),
                        symbol: Some("NVDA".to_string()),
                        kind: "research_report".to_string(),
                        title: "NVDA Memo".to_string(),
                        evidence_count: 3,
                    },
                ))
                .unwrap(),
                created_at: String::new(),
            },
            AgentEventRecord {
                id: 5,
                session_id: "sess-replay-1".to_string(),
                seq: 5,
                event_type: "run_completed".to_string(),
                payload_json: serde_json::to_string(&AgentEvent::RunCompleted {
                    session_id: "sess-replay-1".to_string(),
                    final_text: "结论：估值处于合理区间。".to_string(),
                })
                .unwrap(),
                created_at: String::new(),
            },
        ];

        let entries = replay_session_events_to_entries(&session, &events);
        assert_eq!(entries.len(), 2);
        match &entries[1] {
            ChatEntry::AssistantTurn(turn) => {
                assert_eq!(turn.artifacts.len(), 1);
                assert!(turn.segments.iter().any(
                    |s| matches!(s, TimelineSegment::Text { text, .. } if text.contains("结论"))
                ));
                assert!(turn.segments.iter().any(|s| matches!(s, TimelineSegment::ToolGroup { calls, .. } if calls[0].succeeded == Some(true))));
            }
            other => panic!("expected AssistantTurn, got {other:?}"),
        }
    }

    #[test]
    fn replay_handles_status_notice_and_structured_run_failed() {
        let session = SessionRecord {
            id: "sess-replay-err".to_string(),
            workspace_id: None,
            title: "失败重放".to_string(),
            symbol: Some("NVDA".to_string()),
            skill_name: None,
            provider_id: Some("openai".to_string()),
            status: "failed".to_string(),
            token_budget: 400_000,
            tool_call_budget: 32,
            tokens_used: 100,
            tool_calls_used: 0,
            error_message: None,
            created_at: "2026-12-09T00:00:00Z".to_string(),
            updated_at: "2026-12-09T00:01:00Z".to_string(),
        };
        let events = vec![
            AgentEventRecord {
                id: 1,
                session_id: "sess-replay-err".to_string(),
                seq: 1,
                event_type: "status_notice".to_string(),
                payload_json: serde_json::to_string(&AgentEvent::StatusNotice(
                    folio_agent::StatusNoticeEvent {
                        stage: "retrying".to_string(),
                        message: "触发限流，正在重试".to_string(),
                        retry_attempt: Some(1),
                        retry_max_attempts: Some(3),
                    },
                ))
                .unwrap(),
                created_at: String::new(),
            },
            AgentEventRecord {
                id: 2,
                session_id: "sess-replay-err".to_string(),
                seq: 2,
                event_type: "run_failed".to_string(),
                payload_json: serde_json::to_string(&AgentEvent::RunFailed {
                    session_id: "sess-replay-err".to_string(),
                    error: "429 Too Many Requests".to_string(),
                    error_code: Some("rate_limited".to_string()),
                    retryable: true,
                })
                .unwrap(),
                created_at: String::new(),
            },
        ];

        let entries = replay_session_events_to_entries(&session, &events);
        assert_eq!(entries.len(), 2);
        match &entries[1] {
            ChatEntry::AssistantTurn(turn) => {
                assert!(
                    !turn.segments.iter().any(
                        |s| matches!(s, TimelineSegment::Text { text, .. } if text.contains("retrying"))
                    ),
                    "重试提示不应写入正文 Markdown 文本段"
                );
                assert!(
                    !turn
                        .segments
                        .iter()
                        .any(|s| matches!(s, TimelineSegment::Status { .. })),
                    "失败后应清掉尾部临时重试状态"
                );
                assert_eq!(turn.error.as_deref(), Some("429 Too Many Requests"));
                assert_eq!(turn.error_code.as_deref(), Some("rate_limited"));
                assert!(turn.error_retryable);
            }
            other => panic!("expected AssistantTurn, got {other:?}"),
        }
    }

    #[test]
    fn friendly_error_summarizes_upstream_502_without_raw_debug_text() {
        let msg = friendly_agent_error(
            "network or upstream provider error: ProviderResponseError: status 502 Bad Gateway: {\"error\": \"upstream connection error\"}",
            Some("provider_error"),
            true,
        );
        assert!(msg.contains("502 Bad Gateway"));
        assert!(!msg.contains("ProviderResponseError"));
        assert!(!msg.contains("upstream connection error"));
    }

    #[test]
    fn replay_collapses_retry_status_and_clears_on_text() {
        let session = SessionRecord {
            id: "sess-replay-retry".to_string(),
            workspace_id: None,
            title: "限流重试".to_string(),
            symbol: Some("NVDA".to_string()),
            skill_name: None,
            provider_id: Some("openai".to_string()),
            status: "completed".to_string(),
            token_budget: 400_000,
            tool_call_budget: 32,
            tokens_used: 100,
            tool_calls_used: 0,
            error_message: None,
            created_at: "2026-12-09T00:00:00Z".to_string(),
            updated_at: "2026-12-09T00:01:00Z".to_string(),
        };
        let events = vec![
            AgentEventRecord {
                id: 1,
                session_id: "sess-replay-retry".to_string(),
                seq: 1,
                event_type: "status_notice".to_string(),
                payload_json: serde_json::to_string(&AgentEvent::StatusNotice(
                    folio_agent::StatusNoticeEvent {
                        stage: "retrying".to_string(),
                        message: "正在进行第 2/4 次重试...".to_string(),
                        retry_attempt: Some(2),
                        retry_max_attempts: Some(4),
                    },
                ))
                .unwrap(),
                created_at: String::new(),
            },
            AgentEventRecord {
                id: 2,
                session_id: "sess-replay-retry".to_string(),
                seq: 2,
                event_type: "status_notice".to_string(),
                payload_json: serde_json::to_string(&AgentEvent::StatusNotice(
                    folio_agent::StatusNoticeEvent {
                        stage: "retrying".to_string(),
                        message: "正在进行第 3/4 次重试...".to_string(),
                        retry_attempt: Some(3),
                        retry_max_attempts: Some(4),
                    },
                ))
                .unwrap(),
                created_at: String::new(),
            },
            AgentEventRecord {
                id: 3,
                session_id: "sess-replay-retry".to_string(),
                seq: 3,
                event_type: "text_delta".to_string(),
                payload_json: serde_json::to_string(&AgentEvent::TextDelta(
                    "重试成功后开始输出。".to_string(),
                ))
                .unwrap(),
                created_at: String::new(),
            },
        ];

        let entries = replay_session_events_to_entries(&session, &events);
        match &entries[1] {
            ChatEntry::AssistantTurn(turn) => {
                assert!(
                    !turn
                        .segments
                        .iter()
                        .any(|s| matches!(s, TimelineSegment::Status { .. })),
                    "正文开始输出后临时重试状态应被移除"
                );
                assert!(turn.segments.iter().any(
                    |s| matches!(s, TimelineSegment::Text { text, .. } if text.contains("重试成功"))
                ));
            }
            other => panic!("expected AssistantTurn, got {other:?}"),
        }
    }
}
