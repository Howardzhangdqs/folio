use gpui_kit::{
    App, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window,
    assets::IconName,
    base::Disableable as _,
    component::ThemeMode,
    component::button::{Button, ButtonVariants as _},
    component::input::{Input, InputState},
    component::scroll::ScrollableElement,
    component::spinner::Spinner,
    component::{Sizable as _, Size},
    div,
    prelude::FluentBuilder as _,
    px,
};

use folio_agent::{
    BudgetPolicy, ConnectionTestReport, LlmProviderConfig, LlmProviderKind, LlmProviderProfile,
    ModelCapabilityConfig, ModelRole, ModelTaskAssignments, ModelTaskKind, ResearchSkill,
};
use folio_credentials::{CredentialBackendMode, CredentialStatus};
use folio_finance::ProviderCapabilities;
use folio_sandbox::{RuntimeStatus, SandboxConfig};
use folio_storage::MarketCacheStats;

use crate::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsCategory {
    General,
    AiProviders,
    ModelWorkbench,
    MarketData,
    Sandbox,
    Agent,
    Privacy,
}

impl SettingsCategory {
    pub fn label(&self) -> &'static str {
        match self {
            Self::General => "通用与工作区",
            Self::AiProviders => "模型设置",
            Self::ModelWorkbench => "工作分工",
            Self::MarketData => "行情数据源",
            Self::Sandbox => "计算沙箱",
            Self::Agent => "智能体策略",
            Self::Privacy => "隐私与密钥安全",
        }
    }

    pub fn icon(&self) -> IconName {
        match self {
            Self::General => IconName::Settings,
            Self::AiProviders => IconName::SlidersHorizontal,
            Self::ModelWorkbench => IconName::Activity,
            Self::MarketData => IconName::Database,
            Self::Sandbox => IconName::Layers,
            Self::Agent => IconName::Cpu,
            Self::Privacy => IconName::ShieldCheck,
        }
    }

    pub const ALL: [Self; 7] = [
        Self::General,
        Self::AiProviders,
        Self::ModelWorkbench,
        Self::MarketData,
        Self::Sandbox,
        Self::Agent,
        Self::Privacy,
    ];
}

pub struct SettingsViewProps<'a> {
    pub category: SettingsCategory,
    pub is_dark_theme: bool,
    pub is_mock_data: bool,
    pub fmp_caps: &'a ProviderCapabilities,
    pub fmp_masked_preview: Option<&'a str>,
    pub fmp_status_msg: Option<&'a str>,
    pub fmp_key_input: &'a Entity<InputState>,
    pub llm_profiles: &'a [LlmProviderProfile],
    pub active_primary_llm: Option<&'a LlmProviderConfig>,
    pub active_fast_llm: Option<&'a LlmProviderConfig>,
    pub editing_profile_id: Option<&'a str>,
    pub selected_llm_kind: LlmProviderKind,
    pub llm_name_input: &'a Entity<InputState>,
    pub llm_model_input: &'a Entity<InputState>,
    pub llm_base_url_input: &'a Entity<InputState>,
    pub llm_key_input: &'a Entity<InputState>,
    pub llm_custom_model_input: &'a Entity<InputState>,
    pub editing_profile_models: &'a [String],
    pub fetched_remote_models: &'a [String],
    pub llm_fetching_models: bool,
    pub llm_testing: bool,
    pub llm_test_report: Option<&'a ConnectionTestReport>,
    pub llm_status_msg: Option<&'a str>,
    pub model_task_assignments: &'a ModelTaskAssignments,
    pub selected_workbench_task: ModelTaskKind,
    pub workbench_status_msg: Option<&'a str>,
    pub credential_status: &'a CredentialStatus,
    pub db_path: &'a str,
    pub sandbox_status: &'a RuntimeStatus,
    pub sandbox_config: &'a SandboxConfig,
    pub sandbox_status_msg: Option<&'a str>,
    pub sandbox_busy: bool,
    pub market_cache_stats: MarketCacheStats,
    pub agent_budget: &'a BudgetPolicy,
    pub skills: &'a [ResearchSkill],
}

pub type UpdateSandboxCfgCb = std::rc::Rc<Box<dyn Fn(SandboxConfig, &mut App)>>;
pub type UpdateBudgetCfgCb = std::rc::Rc<Box<dyn Fn(BudgetPolicy, &mut App)>>;
pub type ToggleCapabilityCb =
    std::rc::Rc<Box<dyn Fn(String, String, ModelCapabilityConfig, &mut App)>>;
pub type SelectTaskCb = std::rc::Rc<Box<dyn Fn(ModelTaskKind, &mut App)>>;
pub type AssignTaskModelCb = std::rc::Rc<Box<dyn Fn(ModelTaskKind, String, String, &mut App)>>;
pub type ClearTaskModelCb = std::rc::Rc<Box<dyn Fn(ModelTaskKind, &mut App)>>;
pub type ApplyAllLightCb = std::rc::Rc<Box<dyn Fn(String, String, &mut App)>>;
pub type WinAppCb = Box<dyn Fn(&mut Window, &mut App)>;
pub type StrWinAppRcCb = std::rc::Rc<Box<dyn Fn(String, &mut Window, &mut App)>>;
pub type KindWinAppRcCb = std::rc::Rc<Box<dyn Fn(LlmProviderKind, &mut Window, &mut App)>>;
pub type StrAppRcCb = std::rc::Rc<Box<dyn Fn(String, &mut App)>>;
pub type SaveProfileCb = Box<dyn Fn(bool, bool, &mut Window, &mut App)>;

pub struct AiSettingsCallbacks {
    pub on_new_profile: WinAppCb,
    pub on_select_profile: StrWinAppRcCb,
    pub on_select_protocol: KindWinAppRcCb,
    pub on_fetch_models: Box<dyn Fn(&mut App)>,
    pub on_add_custom_model: WinAppCb,
    pub on_add_fetched_model: StrWinAppRcCb,
    pub on_remove_model: StrAppRcCb,
    pub on_toggle_model_capability: ToggleCapabilityCb,
    pub on_open_workbench: Box<dyn Fn(&mut App)>,
    pub on_save_profile: SaveProfileCb,
    pub on_test_connection: Box<dyn Fn(&mut App)>,
    pub on_delete_profile: WinAppCb,
}

pub struct ModelWorkbenchCallbacks {
    pub on_select_task: SelectTaskCb,
    pub on_assign_task_model: AssignTaskModelCb,
    pub on_clear_task_model: ClearTaskModelCb,
    pub on_apply_all_lightweight: ApplyAllLightCb,
    pub on_open_model_settings: Box<dyn Fn(&mut App)>,
}

pub struct MarketSettingsCallbacks {
    pub on_verify_fmp: WinAppCb,
    pub on_switch_mock_data: WinAppCb,
    pub on_clear_market_cache: Box<dyn Fn(&mut App)>,
    pub on_enable_memory_mode: Box<dyn Fn(&mut App)>,
}

pub struct SandboxSettingsCallbacks {
    pub on_install: Box<dyn Fn(&mut App)>,
    pub on_verify: Box<dyn Fn(&mut App)>,
    pub on_clear_cache: Box<dyn Fn(&mut App)>,
    pub on_update_config: UpdateSandboxCfgCb,
}

pub struct AgentSettingsCallbacks {
    pub on_update_budget: UpdateBudgetCfgCb,
}

pub fn render_settings_view(
    props: SettingsViewProps<'_>,
    on_select_category: impl Fn(SettingsCategory, &mut App) + Clone + 'static,
    on_set_theme_mode: impl Fn(ThemeMode, &mut App) + Clone + 'static,
    ai_cbs: AiSettingsCallbacks,
    workbench_cbs: ModelWorkbenchCallbacks,
    market_cbs: MarketSettingsCallbacks,
    sandbox_cbs: SandboxSettingsCallbacks,
    agent_cbs: AgentSettingsCallbacks,
) -> impl IntoElement {
    let mut left_nav = div()
        .w(px(216.0))
        .h_full()
        .bg(theme::bg_sidebar())
        .border_r_1()
        .border_color(theme::border_subtle())
        .p_3()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .px_2()
                .py_1()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_muted())
                .child("系统设置 (BYOK)"),
        );

    for (idx, cat) in SettingsCategory::ALL.iter().enumerate() {
        let is_sel = *cat == props.category;
        let cb = on_select_category.clone();
        let cat_val = *cat;
        left_nav = left_nav.child(
            div()
                .id(("set-cat", idx))
                .px_3()
                .py_2()
                .rounded_lg()
                .cursor_pointer()
                .bg(if is_sel {
                    theme::accent_bg()
                } else {
                    theme::bg_sidebar()
                })
                .border_1()
                .border_color(if is_sel {
                    theme::border_focus()
                } else {
                    theme::bg_sidebar()
                })
                .when(is_sel, |el| el.hover(|s| s.bg(theme::accent_bg())))
                .when(!is_sel, |el| {
                    el.hover(|s| s.bg(theme::bg_hover()).border_color(theme::bg_hover()))
                })
                .active(|s| s.bg(theme::bg_active_tab()))
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .font_weight(if is_sel {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if is_sel {
                    theme::text_primary()
                } else {
                    theme::text_secondary()
                })
                .on_click(move |_, _, cx| cb(cat_val, cx))
                .child(theme::icon_sm(
                    cat.icon(),
                    if is_sel {
                        theme::accent_text()
                    } else {
                        theme::text_muted()
                    },
                ))
                .child(cat.label()),
        );
    }

    let (key_backend_label, key_backend_color) = match props.credential_status.active_mode {
        Some(CredentialBackendMode::OsKeyring) => ("OS Keyring 已保护", theme::status_ok()),
        Some(CredentialBackendMode::MemorySessionOnly) => {
            ("仅内存会话模式", theme::text_secondary())
        }
        None => ("等待授权初始化", theme::status_err()),
    };

    left_nav = left_nav.child(
        div()
            .mt_auto()
            .p_2p5()
            .rounded_lg()
            .bg(theme::bg_surface())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .gap_1p5()
            .text_xs()
            .text_color(theme::text_muted())
            .child(theme::icon_xs(IconName::ShieldCheck, key_backend_color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("凭据: {key_backend_label}")),
            ),
    );

    let mut content = div()
        .id(("settings-content-scroll", props.category as usize))
        .w_full()
        .min_w_0()
        .h_full()
        .overflow_y_scrollbar()
        .p_5()
        .bg(theme::bg_root())
        .flex()
        .flex_col()
        .gap_3();

    match props.category {
        SettingsCategory::General => {
            let cb_dark = on_set_theme_mode.clone();
            let cb_light = on_set_theme_mode;
            let theme_card = div()
                .p_4()
                .rounded_xl()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap_3()
                .child(field_label("外观主题"))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        .child(theme_option_card(
                            "theme-opt-dark",
                            IconName::Moon,
                            "纯黑高对比 (Pitch Black)",
                            "纯黑底板与高对比文字；主题强调色随当前市场自动联动（美股翡翠绿·绿涨红跌，A股/港股绯红·红涨绿跌）",
                            props.is_dark_theme,
                            move |cx| cb_dark(ThemeMode::Dark, cx),
                        ))
                        .child(theme_option_card(
                            "theme-opt-light",
                            IconName::Sun,
                            "浅色研报 (Editorial)",
                            "明亮纸感底色；主题强调色与涨跌配色同样随美股 / 港股 / A 股规则自动联动",
                            !props.is_dark_theme,
                            move |cx| cb_light(ThemeMode::Light, cx),
                        )),
                );

            content = content
                .child(section_header(
                    "通用工作区与本地存储",
                    "本地存储位置与外观主题配置",
                ))
                .child(theme_card)
                .child(info_card_mono(
                    "本地 SQLite WAL 数据库路径",
                    props.db_path.to_string(),
                ));
        }
        SettingsCategory::AiProviders => {
            content = content.child(render_ai_providers_section(&props, ai_cbs));
        }
        SettingsCategory::ModelWorkbench => {
            content = content.child(render_model_workbench_section(&props, workbench_cbs));
        }
        SettingsCategory::MarketData => {
            let on_verify_fmp = market_cbs.on_verify_fmp;
            let on_switch_mock_data = market_cbs.on_switch_mock_data;
            let on_clear_market_cache = market_cbs.on_clear_market_cache;
            content = content
                .child(section_header(
                    "实时行情与财务数据 (FMP Stable API)",
                    "统一通过 https://financialmodelingprep.com/stable/ 访问，apikey 仅通过 HTTP Header 安全传递。",
                ))
                .child(
                    div()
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
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(meta_pill(
                                    "当前模式",
                                    if props.is_mock_data {
                                        "离线演示数据集"
                                    } else {
                                        "FMP 实时接口"
                                    }
                                    .to_string(),
                                    false,
                                ))
                                .child(meta_pill(
                                    "权限等级",
                                    props.fmp_caps.tier.display_name().to_string(),
                                    false,
                                ))
                                .child(meta_pill(
                                    "已存密钥",
                                    props.fmp_masked_preview.unwrap_or("未配置").to_string(),
                                    true,
                                )),
                        )
                        .child(field_label("FMP API Key"))
                        .child(Input::new(props.fmp_key_input).mask_toggle())
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    Button::new("btn-verify-fmp")
                                        .compact()
                                        .primary()
                                        .label("验证密钥并探测接口权限")
                                        .on_click(move |_, window, cx| on_verify_fmp(window, cx)),
                                )
                                .child(
                                    Button::new("btn-use-mock")
                                        .compact()
                                        .secondary()
                                        .label("切换为离线演示模式")
                                        .on_click(move |_, window, cx| {
                                            on_switch_mock_data(window, cx)
                                        }),
                                ),
                        ),
                );

            if let Some(msg) = props.fmp_status_msg {
                content = content.child(theme::section_reveal_transition(
                    ("fmp-status-reveal", stable_key(msg)),
                    info_card("FMP 校验结果", msg.to_string()),
                ));
            }

            let cache_kb = props.market_cache_stats.total_bytes as f64 / 1024.0;
            let cache_size_label = if cache_kb >= 1024.0 {
                format!("{:.2} MB", cache_kb / 1024.0)
            } else {
                format!("{:.1} KB", cache_kb)
            };
            content = content.child(
                div()
                    .p_4()
                    .rounded_xl()
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(field_label("本地行情缓存 (内存 + SQLite 二级持久化)"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(
                                div()
                                    .font_family(theme::mono_font())
                                    .text_color(theme::text_primary())
                                    .child(format!(
                                        "{} 条 · {}",
                                        props.market_cache_stats.entry_count, cache_size_label
                                    )),
                            )
                            .child("· 实时报价 60s · K 线按日增量同步 · 财报 24h · 档案 7d"),
                    )
                    .child(
                        div().flex().items_center().gap_2().child(
                            Button::new("btn-clear-market-cache")
                                .compact()
                                .secondary()
                                .label("清空行情缓存")
                                .on_click(move |_, _, cx| on_clear_market_cache(cx)),
                        ),
                    ),
            );

            let avail_text = if props.fmp_caps.available_endpoints.is_empty() {
                "-".to_string()
            } else {
                props
                    .fmp_caps
                    .available_endpoints
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let unavail_text = if props.fmp_caps.unavailable_endpoints.is_empty() {
                "-".to_string()
            } else {
                props
                    .fmp_caps
                    .unavailable_endpoints
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            content = content.child(
                div()
                    .p_4()
                    .rounded_xl()
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(field_label("已探测接口能力"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div().flex().items_center().gap_2().text_xs().child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::status_ok())
                                        .child(format!(
                                            "可用 ({})",
                                            props.fmp_caps.available_endpoints.len()
                                        )),
                                ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .text_color(theme::text_secondary())
                                    .child(avail_text),
                            ),
                    )
                    .child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div().flex().items_center().gap_2().text_xs().child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_muted())
                                        .child(format!(
                                            "受限 ({})",
                                            props.fmp_caps.unavailable_endpoints.len()
                                        )),
                                ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .text_color(theme::text_muted())
                                    .child(unavail_text),
                            ),
                    ),
            );
        }
        SettingsCategory::Sandbox => {
            let status = props.sandbox_status;
            let cfg = props.sandbox_config;
            let size_mb = status.total_disk_bytes as f64 / (1024.0 * 1024.0);
            let sha_text = status
                .wasm_sha256_prefix
                .as_deref()
                .map(|s| format!("sha256:{s}..."))
                .unwrap_or_else(|| "尚未验证".to_string());

            let install_label = if props.sandbox_busy {
                "正在初始化 / 编译运行时..."
            } else if status.installed && status.cwasm_cached {
                "校验 / 预编译 .cwasm 缓存"
            } else if status.installed {
                "生成 .cwasm AOT 编译缓存"
            } else {
                "下载并初始化 Python 沙箱 (123 MB)"
            };

            let on_install = sandbox_cbs.on_install;
            let on_verify = sandbox_cbs.on_verify;
            let on_clear = sandbox_cbs.on_clear_cache;
            let on_update_cfg = sandbox_cbs.on_update_config;

            let runtime_card = div()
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
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::text_primary())
                                .child(format!("wasi-python v{}", status.version)),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .bg(theme::bg_elevated())
                                .border_1()
                                .border_color(if status.installed {
                                    theme::status_ok()
                                } else {
                                    theme::border_subtle()
                                })
                                .text_xs()
                                .text_color(if status.installed {
                                    theme::status_ok()
                                } else {
                                    theme::text_secondary()
                                })
                                .child(if status.installed {
                                    "运行就绪"
                                } else {
                                    "未安装"
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(meta_pill(
                            "AOT 缓存",
                            if status.cwasm_cached {
                                "已启用 (.cwasm)"
                            } else {
                                "待编译"
                            }
                            .to_string(),
                            false,
                        ))
                        .child(meta_pill("校验", sha_text, true))
                        .child(meta_pill("占用", format!("{size_mb:.1} MB"), true)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child(format!("状态: {}", status.detail)),
                )
                .child(
                    div()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_muted())
                        .child(format!("私有存储目录: {}", status.runtime_dir.display())),
                )
                .child(
                    div()
                        .pt_1()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .when(props.sandbox_busy, |d| d.cursor_not_allowed())
                                .child(
                                    Button::new("btn-sandbox-install")
                                        .compact()
                                        .primary()
                                        .label(install_label)
                                        .disabled(props.sandbox_busy)
                                        .on_click(move |_, _, cx| on_install(cx)),
                                ),
                        )
                        .child(
                            div()
                                .when(!status.installed || props.sandbox_busy, |d| {
                                    d.cursor_not_allowed()
                                })
                                .child(
                                    Button::new("btn-sandbox-verify")
                                        .compact()
                                        .label("完整性校验 (SHA-256)")
                                        .disabled(!status.installed || props.sandbox_busy)
                                        .on_click(move |_, _, cx| on_verify(cx)),
                                ),
                        )
                        .child(
                            div()
                                .when(!status.cwasm_cached || props.sandbox_busy, |d| {
                                    d.cursor_not_allowed()
                                })
                                .child(
                                    Button::new("btn-sandbox-clear-cache")
                                        .compact()
                                        .label("清理 .cwasm 缓存")
                                        .disabled(!status.cwasm_cached || props.sandbox_busy)
                                        .on_click(move |_, _, cx| on_clear(cx)),
                                ),
                        ),
                );

            let mut mem_row = div().flex().flex_wrap().items_center().gap_2();
            for mb in [512usize, 1024, 2048] {
                let active = cfg.max_memory_mb == mb;
                let next_cfg = SandboxConfig {
                    max_memory_mb: mb,
                    ..cfg.clone()
                };
                let cb = on_update_cfg.clone();
                mem_row = mem_row.child(policy_chip(
                    ("sbx-mem", mb),
                    format!("{mb} MB"),
                    active,
                    move |cx| cb(next_cfg.clone(), cx),
                ));
            }

            let mut timeout_row = div().flex().flex_wrap().items_center().gap_2();
            for secs in [15u64, 30, 60] {
                let active = cfg.timeout_secs == secs;
                let next_cfg = SandboxConfig {
                    timeout_secs: secs,
                    ..cfg.clone()
                };
                let cb = on_update_cfg.clone();
                timeout_row = timeout_row.child(policy_chip(
                    ("sbx-timeout", secs as usize),
                    format!("{secs}s"),
                    active,
                    move |cx| cb(next_cfg.clone(), cx),
                ));
            }

            let toggled_cfg = SandboxConfig {
                require_approval: !cfg.require_approval,
                ..cfg.clone()
            };
            let cb_approval = on_update_cfg.clone();

            let policy_card = div()
                .p_4()
                .rounded_xl()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap_3()
                .child(field_label(
                    "会话内核线性内存上限 (Wasm StoreLimits · 支持热更新)",
                ))
                .child(mem_row)
                .child(field_label("单次死循环 Epoch 熔断超时"))
                .child(timeout_row)
                .child(
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(field_label("代码执行审批策略"))
                        .child(
                            div()
                                .id("btn-sbx-toggle-approval")
                                .px_3()
                                .py_2()
                                .rounded_lg()
                                .cursor_pointer()
                                .bg(theme::bg_root())
                                .border_1()
                                .border_color(if cfg.require_approval {
                                    theme::border_focus()
                                } else {
                                    theme::border_subtle()
                                })
                                .hover(|s| {
                                    s.bg(theme::bg_hover())
                                        .border_color(if cfg.require_approval {
                                            theme::border_focus()
                                        } else {
                                            theme::border_strong()
                                        })
                                })
                                .active(|s| s.bg(theme::bg_active_tab()))
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .on_click(move |_, _, cx| cb_approval(toggled_cfg.clone(), cx))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_primary())
                                        .child("Agent 执行 Python 代码前需人工确认"),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if cfg.require_approval {
                                            theme::accent_text()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child(if cfg.require_approval {
                                            "已开启 · 弹窗审批"
                                        } else {
                                            "自动放行（沙箱物理隔离）"
                                        }),
                                ),
                        ),
                );

            content = content
                .child(section_header(
                    "Python 科学计算沙箱 (Wasmtime 51 · wasi-python)",
                    "隔离 WebAssembly Python 运行时（预装 numpy / scipy / pandas / statsmodels / sklearn，无宿主磁盘与网络访问权限）。",
                ))
                .child(runtime_card)
                .child(policy_card);

            if let Some(msg) = props.sandbox_status_msg {
                content = content.child(theme::section_reveal_transition(
                    ("sbx-status-reveal", stable_key(msg)),
                    info_card("沙箱操作反馈", msg.to_string()),
                ));
            }
        }
        SettingsCategory::Agent => {
            content = content.child(render_agent_settings_section(&props, agent_cbs));
        }
        SettingsCategory::Privacy => {
            let on_enable_memory_mode = market_cbs.on_enable_memory_mode;
            let (mode_text, mode_badge, mode_color) = match props.credential_status.active_mode {
                Some(CredentialBackendMode::OsKeyring) => (
                    "操作系统原生凭据库 (OS Keyring · 已激活)",
                    "已保护",
                    theme::status_ok(),
                ),
                Some(CredentialBackendMode::MemorySessionOnly) => (
                    "仅内存会话模式（退出即销毁，不写磁盘）",
                    "仅会话",
                    theme::text_secondary(),
                ),
                None => (
                    "未初始化（系统 Keyring 不可用，等待用户明确授权）",
                    "待授权",
                    theme::status_err(),
                ),
            };

            let mut card = div()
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
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(theme::icon_sm(IconName::ShieldCheck, mode_color))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .child("凭据后端状态"),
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
                                .border_color(mode_color)
                                .text_xs()
                                .text_color(mode_color)
                                .child(mode_badge),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child(mode_text),
                );

            if let Some(err) = &props.credential_status.os_keyring_error {
                card = card.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(theme::bg_root())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child(format!("系统凭据库提示: {err}")),
                );
            }

            if props.credential_status.active_mode.is_none() {
                card = card.child(
                    div().pt_1().child(
                        Button::new("btn-consent-memory-cred")
                            .compact()
                            .warning()
                            .label("启用仅内存会话密钥模式（不写入本地磁盘）")
                            .on_click(move |_, _, cx| on_enable_memory_mode(cx)),
                    ),
                );
            }

            let boundaries_card = div()
                .p_4()
                .rounded_xl()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap_2p5()
                .child(field_label("安全隔离边界"))
                .child(security_boundary_row(
                    "凭据存储位置",
                    "仅写入系统原生 Keyring 或进程内存，退出内存模式后自动销毁。",
                ))
                .child(security_boundary_row(
                    "日志与工具脱敏",
                    "所有 API Key 在工具结果、事件流与结构化 JSON 输出中自动脱敏。",
                ))
                .child(security_boundary_row(
                    "本地数据库与研报",
                    "SQLite WAL 仅保存行情缓存、会话记录与研究产物，绝不包含明文密钥。",
                ));

            content = content
                .child(section_header(
                    "隐私保护与密钥脱敏机制",
                    "API Key 仅加密保存于系统凭据库或会话内存，不写入 SQLite、日志或研究报告。",
                ))
                .child(card)
                .child(boundaries_card);
        }
    }

    div()
        .size_full()
        .flex()
        .bg(theme::bg_root())
        .child(left_nav)
        .child(
            div()
                .id(("settings-tab-pane", props.category as usize))
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .child(theme::tab_switch_transition(
                    ("settings-tab-anim", props.category as usize),
                    content,
                )),
        )
}

fn theme_option_card(
    id: &'static str,
    icon_name: IconName,
    title: &'static str,
    desc: &'static str,
    selected: bool,
    on_click: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_1()
        .min_w(px(220.0))
        .p_3()
        .rounded_lg()
        .cursor_pointer()
        .bg(if selected {
            theme::accent_bg()
        } else {
            theme::bg_root()
        })
        .border_1()
        .border_color(if selected {
            theme::border_focus()
        } else {
            theme::border_subtle()
        })
        .when(selected, |el| {
            el.hover(|s| s.bg(theme::accent_bg()).border_color(theme::border_focus()))
        })
        .when(!selected, |el| {
            el.hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong()))
        })
        .active(|s| s.bg(theme::bg_active_tab()))
        .on_click(move |_, _, cx| on_click(cx))
        .flex()
        .items_start()
        .gap_2p5()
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
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(theme::icon_sm(
                                    icon_name,
                                    if selected {
                                        theme::accent_text()
                                    } else {
                                        theme::text_secondary()
                                    },
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .child(title),
                                ),
                        )
                        .when(selected, |el| el.child(role_badge("当前", true))),
                )
                .child(div().text_xs().text_color(theme::text_muted()).child(desc)),
        )
}

fn section_header(title: &str, subtitle: &str) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1()
        .pb_2p5()
        .border_b_1()
        .border_color(theme::border_subtle())
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_primary())
                .child(title.to_string()),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .child(subtitle.to_string()),
        )
}

fn section_header_with_action(
    title: &str,
    subtitle: &str,
    action: impl IntoElement,
) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_end()
        .justify_between()
        .gap_3()
        .pb_2p5()
        .border_b_1()
        .border_color(theme::border_subtle())
        .child(
            div()
                .flex_1()
                .min_w(px(260.0))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(subtitle.to_string()),
                ),
        )
        .child(div().flex_shrink_0().child(action))
}

fn meta_pill(label: &str, value: String, mono: bool) -> impl IntoElement {
    div()
        .px_2p5()
        .py_1()
        .rounded_lg()
        .bg(theme::bg_root())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .gap_1p5()
        .text_xs()
        .child(
            div()
                .text_color(theme::text_muted())
                .child(format!("{label}:")),
        )
        .child(
            div()
                .when(mono, |el| el.font_family(theme::mono_font()))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_primary())
                .child(value),
        )
}

fn security_boundary_row(title: &str, detail: &str) -> impl IntoElement {
    div()
        .pt_2()
        .border_t_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_wrap()
        .items_start()
        .gap_2()
        .text_xs()
        .child(
            div()
                .w(px(120.0))
                .flex_shrink_0()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_primary())
                .child(title.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(200.0))
                .text_color(theme::text_secondary())
                .child(detail.to_string()),
        )
}

fn stable_key(s: &str) -> usize {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut hasher);
    hasher.finish() as usize
}

fn info_card(title: &str, body: String) -> impl IntoElement {
    div()
        .p_3p5()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_primary())
                .child(title.to_string()),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme::text_secondary())
                .child(body),
        )
}

fn info_card_mono(title: &str, body: String) -> impl IntoElement {
    div()
        .p_3p5()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_primary())
                .child(title.to_string()),
        )
        .child(
            div()
                .text_xs()
                .font_family(theme::mono_font())
                .text_color(theme::text_secondary())
                .child(body),
        )
}

fn field_label(text: &str) -> impl IntoElement {
    div()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::text_secondary())
        .child(text.to_string())
}

fn check_row(label: &str, ok: bool, detail: &str) -> impl IntoElement {
    div()
        .flex()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex_shrink_0()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if ok {
                    theme::status_ok()
                } else {
                    theme::status_err()
                })
                .child(format!("{} {label}", if ok { "✓" } else { "✕" })),
        )
        .child(
            div()
                .min_w_0()
                .text_color(theme::text_secondary())
                .child(detail.to_string()),
        )
}

fn capability_badge(label: &'static str, active: bool) -> gpui_kit::Div {
    div()
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .rounded_full()
        .border_1()
        .border_color(if active {
            theme::border_focus()
        } else {
            theme::border_subtle()
        })
        .bg(if active {
            theme::accent_bg()
        } else {
            theme::bg_root()
        })
        .text_xs()
        .text_color(if active {
            theme::accent_text()
        } else {
            theme::text_muted()
        })
        .child(label)
}

fn short_profile_name(raw: &str) -> String {
    raw.trim_end_matches(" (No Key)")
        .replace("Mock Research Demo", "Mock Demo")
}

fn resolve_task_effective_model(
    props: &SettingsViewProps<'_>,
    task: ModelTaskKind,
) -> (String, String, String, bool) {
    if let Some(binding) = props.model_task_assignments.bindings.get(&task)
        && let Some(prof) = props
            .llm_profiles
            .iter()
            .find(|p| p.id == binding.profile_id)
    {
        return (
            prof.id.clone(),
            short_profile_name(&prof.display_name),
            binding.model.clone(),
            true,
        );
    }
    let fallback_cfg = match task.default_role() {
        ModelRole::Primary => props.active_primary_llm,
        ModelRole::Fast => props.active_fast_llm.or(props.active_primary_llm),
    };
    if let Some(c) = fallback_cfg {
        return (
            c.id.clone(),
            short_profile_name(&c.display_name),
            c.model.clone(),
            false,
        );
    }
    (
        "mock-demo".to_string(),
        "Mock Demo".to_string(),
        "folio-mock-analyst-v1".to_string(),
        false,
    )
}

fn render_model_workbench_section(
    props: &SettingsViewProps<'_>,
    cbs: ModelWorkbenchCallbacks,
) -> gpui_kit::Div {
    let selected_task = props.selected_workbench_task;
    let on_open_model_settings = cbs.on_open_model_settings;

    let mut content = div().flex().flex_col().gap_3();
    content = content.child(section_header_with_action(
        "工作分工 (按任务选择模型)",
        "左侧为 Folio 的各项 AI 工作内容，右侧从「模型设置」中已配置好的模型里选择；点击即刻生效并持久化。",
        Button::new("btn-wb-goto-settings")
            .compact()
            .secondary()
            .label("去模型设置配置模型 →")
            .on_click(move |_, _, cx| on_open_model_settings(cx)),
    ));

    // 左栏：具体工作内容列表（独立圆角卡片，避免 overflow_hidden 直角刺穿）
    let mut task_list = div().flex().flex_col().gap_2();

    for (idx, task) in ModelTaskKind::ALL.into_iter().enumerate() {
        let is_selected = task == selected_task;
        let (_, prof_name, model_id, is_explicit) = resolve_task_effective_model(props, task);
        let cb_sel = cbs.on_select_task.clone();

        task_list = task_list.child(
            div()
                .id(("wb-task-row", idx))
                .w_full()
                .p_3()
                .rounded_xl()
                .cursor_pointer()
                .bg(if is_selected {
                    theme::accent_bg()
                } else {
                    theme::bg_surface()
                })
                .border_1()
                .border_color(if is_selected {
                    theme::border_focus()
                } else {
                    theme::border_subtle()
                })
                .when(is_selected, |el| {
                    el.hover(|s| s.bg(theme::accent_bg()).border_color(theme::border_focus()))
                })
                .when(!is_selected, |el| {
                    el.hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong()))
                })
                .active(|s| s.bg(theme::bg_active_tab()))
                .on_click(move |_, _, cx| cb_sel(task, cx))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .truncate()
                                .child(task.label()),
                        )
                        .child(role_badge(
                            if is_explicit {
                                "已指定"
                            } else {
                                "跟随默认"
                            },
                            is_explicit,
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(if is_selected {
                            theme::accent_text()
                        } else {
                            theme::text_secondary()
                        })
                        .truncate()
                        .child(format!("{prof_name} · {model_id}")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .truncate()
                        .child(task.description()),
                ),
        );
    }

    let left_col = div()
        .w(px(300.0))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap_2()
        .child(field_label("具体工作内容"))
        .child(task_list);

    // 右栏：从「模型设置」中已配置好的模型中选择
    let (cur_pid, cur_pname, cur_model, cur_explicit) =
        resolve_task_effective_model(props, selected_task);
    let cb_clear = cbs.on_clear_task_model.clone();
    let cb_apply_all = cbs.on_apply_all_lightweight.clone();
    let cur_pid_all = cur_pid.clone();
    let cur_model_all = cur_model.clone();

    let mut right_header = div()
        .p_4()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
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
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(selected_task.label()),
                        )
                        .child(role_badge(
                            if selected_task.is_lightweight() {
                                "轻量分工"
                            } else {
                                "主力分工"
                            },
                            !selected_task.is_lightweight(),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .when(cur_explicit, |el| {
                            let cb_clear_c = cb_clear.clone();
                            el.child(
                                Button::new("btn-wb-clear-task")
                                    .compact()
                                    .secondary()
                                    .label("恢复默认")
                                    .on_click(move |_, _, cx| cb_clear_c(selected_task, cx)),
                            )
                        })
                        .when(selected_task.is_lightweight(), |el| {
                            let cb_all_c = cb_apply_all.clone();
                            let p_c = cur_pid_all.clone();
                            let m_c = cur_model_all.clone();
                            el.child(
                                Button::new("btn-wb-apply-all-light")
                                    .compact()
                                    .secondary()
                                    .label("应用到全部轻量分工")
                                    .on_click(move |_, _, cx| {
                                        cb_all_c(p_c.clone(), m_c.clone(), cx);
                                    }),
                            )
                        }),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme::text_secondary())
                .child(selected_task.description()),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .child(selected_task.recommended_hint()),
        )
        .child(
            div()
                .pt_1p5()
                .border_t_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(field_label("当前生效模型"))
                .child(
                    div()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::accent_text())
                        .child(format!("{cur_pname} · {cur_model}")),
                )
                .child(role_badge(
                    if cur_explicit {
                        "已指定"
                    } else {
                        "跟随默认"
                    },
                    cur_explicit,
                )),
        );

    if let Some(msg) = props.workbench_status_msg {
        right_header = right_header.child(theme::section_reveal_transition(
            ("wb-status-reveal", stable_key(msg)),
            div()
                .px_2p5()
                .py_1p5()
                .rounded_lg()
                .bg(theme::bg_root())
                .border_1()
                .border_color(theme::border_subtle())
                .text_xs()
                .text_color(theme::text_secondary())
                .child(msg.to_string()),
        ));
    }

    let mut groups_col = div().flex().flex_col().gap_2p5();
    for (p_idx, prof) in props.llm_profiles.iter().enumerate() {
        let mut model_cards = div().flex().flex_col().gap_1p5();
        for (m_idx, model_id) in prof.models.iter().enumerate() {
            let is_active = cur_pid == prof.id && cur_model == *model_id;
            let caps = prof.model_capabilities.get(model_id);
            let cb_assign = cbs.on_assign_task_model.clone();
            let pid_c = prof.id.clone();
            let mid_c = model_id.clone();

            let mut badges = div().flex().flex_wrap().items_center().gap_1();
            if let Some(c) = caps {
                if c.text_generation {
                    badges = badges.child(capability_badge("文本生成", true));
                }
                if c.streaming {
                    badges = badges.child(capability_badge("流式", true));
                }
                if c.tool_calling {
                    badges = badges.child(capability_badge("工具调用", true));
                }
                if c.fast_tasks {
                    badges = badges.child(capability_badge("轻量高速", true));
                }
                if !c.text_generation && !c.streaming && !c.tool_calling && !c.fast_tasks {
                    badges = badges.child(capability_badge("未标注能力", false));
                }
            } else {
                badges = badges.child(capability_badge("未检测/未标注", false));
            }

            model_cards = model_cards.child(
                div()
                    .id(("wb-model-card", p_idx * 1000 + m_idx))
                    .w_full()
                    .px_3()
                    .py_2p5()
                    .rounded_lg()
                    .cursor_pointer()
                    .bg(if is_active {
                        theme::accent_bg()
                    } else {
                        theme::bg_root()
                    })
                    .border_1()
                    .border_color(if is_active {
                        theme::border_focus()
                    } else {
                        theme::border_subtle()
                    })
                    .when(is_active, |el| {
                        el.hover(|s| s.bg(theme::accent_bg()).border_color(theme::border_focus()))
                    })
                    .when(!is_active, |el| {
                        el.hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong()))
                    })
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .on_click(move |_, _, cx| {
                        cb_assign(selected_task, pid_c.clone(), mid_c.clone(), cx);
                    })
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
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(theme::mono_font())
                                    .font_weight(if is_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(theme::text_primary())
                                    .child(model_id.clone()),
                            )
                            .child(badges),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .border_1()
                            .border_color(if is_active {
                                theme::border_focus()
                            } else {
                                theme::border_subtle()
                            })
                            .bg(if is_active {
                                theme::accent_bg()
                            } else {
                                theme::button_surface()
                            })
                            .text_xs()
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_active {
                                theme::accent_text()
                            } else {
                                theme::text_secondary()
                            })
                            .child(if is_active {
                                "✓ 当前分工已选用"
                            } else {
                                "选择用于此分工"
                            }),
                    ),
            );
        }

        groups_col = groups_col.child(
            div()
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
                        .pb_2()
                        .border_b_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(short_profile_name(&prof.display_name)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child(prof.kind.protocol_label()),
                        ),
                )
                .child(model_cards),
        );
    }

    let right_col_inner = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2p5()
        .child(right_header)
        .child(field_label("从「模型设置」已配置的模型中选择"))
        .child(groups_col);

    let right_col = div()
        .flex_1()
        .min_w(px(360.0))
        .child(theme::panel_reveal_transition(
            ("wb-detail-anim", selected_task as usize),
            4.0,
            theme::MOTION_DURATION_TAB_MS,
            right_col_inner,
        ));

    content = content.child(
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap_3()
            .child(left_col)
            .child(right_col),
    );
    content
}

fn render_ai_providers_section(
    props: &SettingsViewProps<'_>,
    cbs: AiSettingsCallbacks,
) -> gpui_kit::Div {
    let mut content = div().flex().flex_col().gap_3();
    let on_open_workbench = cbs.on_open_workbench;
    content = content.child(section_header_with_action(
        "模型设置 (接入与功能配置)",
        "接入 API 供应方、挂载模型并标注其功能能力标签；完成配置后可在「工作分工」面板为每项工作选择模型。",
        Button::new("btn-ai-goto-workbench")
            .compact()
            .secondary()
            .label("前往工作分工 →")
            .on_click(move |_, _, cx| on_open_workbench(cx)),
    ));

    // 1. 紧凑双角色路由摘要条
    let primary_label = props
        .active_primary_llm
        .map(|c| {
            let short = c
                .display_name
                .trim_end_matches(" (No Key)")
                .replace("Mock Research Demo", "Mock Demo");
            format!("{short} · {}", c.model)
        })
        .unwrap_or_else(|| "Mock Demo · folio-mock-analyst-v1".to_string());
    let fast_label = props
        .active_fast_llm
        .map(|c| {
            let short = c
                .display_name
                .trim_end_matches(" (No Key)")
                .replace("Mock Research Demo", "Mock Demo");
            format!("{short} · {}", c.model)
        })
        .unwrap_or_else(|| primary_label.clone());

    content = content.child(
        div()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(role_summary_card(
                IconName::Cpu,
                "主力模型 (Primary)",
                &primary_label,
                "多轮推理与工具调用",
            ))
            .child(role_summary_card(
                IconName::Activity,
                "轻量高速 (Fast)",
                &fast_label,
                "证据解读与自选股快扫",
            )),
    );

    // 2. 左栏：已配置供应方列表（独立圆角卡片，彻底消除 overflow_hidden 直角边框刺穿）
    let on_new_profile = cbs.on_new_profile;
    let mut profiles_list = div().flex().flex_col().gap_2();

    for (idx, prof) in props.llm_profiles.iter().enumerate() {
        let is_editing = props.editing_profile_id == Some(prof.id.as_str());
        let sel_cb = cbs.on_select_profile.clone();
        let prof_id = prof.id.clone();
        let key_desc = if prof.kind.requires_api_key() {
            prof.masked_key_preview
                .as_deref()
                .unwrap_or("未配置密钥")
                .to_string()
        } else {
            "免密钥".to_string()
        };

        let mut badges = div().flex_shrink_0().flex().items_center().gap_1();
        if prof.is_primary {
            badges = badges.child(role_badge("主力", true));
        }
        if prof.is_fast {
            badges = badges.child(role_badge("高速", false));
        }

        profiles_list = profiles_list.child(
            div()
                .id(("llm-profile-card", idx))
                .w_full()
                .p_3()
                .rounded_xl()
                .cursor_pointer()
                .bg(if is_editing {
                    theme::accent_bg()
                } else {
                    theme::bg_surface()
                })
                .border_1()
                .border_color(if is_editing {
                    theme::border_focus()
                } else {
                    theme::border_subtle()
                })
                .when(is_editing, |el| {
                    el.hover(|s| s.bg(theme::accent_bg()).border_color(theme::border_focus()))
                })
                .when(!is_editing, |el| {
                    el.hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong()))
                })
                .active(|s| s.bg(theme::bg_active_tab()))
                .on_click(move |_, window, cx| sel_cb(prof_id.clone(), window, cx))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .truncate()
                                .child(prof.display_name.clone()),
                        )
                        .child(badges),
                )
                .child(
                    div()
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_secondary())
                        .truncate()
                        .child(prof.default_model.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(format!("{} · {key_desc}", prof.kind.protocol_label())),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(theme::mono_font())
                                .child(format!("{} 模型", prof.models.len())),
                        ),
                ),
        );
    }

    let left_master = div()
        .w(px(276.0))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(field_label("已保存供应方"))
                .child(
                    Button::new("btn-new-llm-profile")
                        .compact()
                        .secondary()
                        .label("+ 新建")
                        .on_click(move |_, window, cx| on_new_profile(window, cx)),
                ),
        )
        .child(profiles_list);

    // 3. 右栏：协议选择、紧凑表单与模型挂载
    let mut proto_row = div().flex().flex_wrap().gap_1p5();
    for (idx, kind) in LlmProviderKind::ALL_PROTOCOLS.into_iter().enumerate() {
        let is_sel = kind == props.selected_llm_kind;
        let cb = cbs.on_select_protocol.clone();
        proto_row = proto_row.child(
            div()
                .id(("llm-proto", idx))
                .px_2p5()
                .py_1()
                .rounded_lg()
                .cursor_pointer()
                .text_xs()
                .font_weight(if is_sel {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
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
                .when(is_sel, |el| {
                    el.hover(|s| s.bg(theme::accent_bg()).border_color(theme::border_focus()))
                })
                .when(!is_sel, |el| {
                    el.hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong()))
                })
                .active(|s| s.bg(theme::bg_active_tab()))
                .text_color(if is_sel {
                    theme::accent_text()
                } else {
                    theme::text_secondary()
                })
                .on_click(move |_, window, cx| cb(kind, window, cx))
                .child(kind.display_name()),
        );
    }

    let is_editing_existing = props.editing_profile_id.is_some();
    let is_mock_profile = props.editing_profile_id == Some("mock-demo")
        || props.selected_llm_kind == LlmProviderKind::MockDemo;
    let form_title = match props.editing_profile_id {
        Some(id) => format!("编辑配置 ({id})"),
        None => "新建 API 供应方配置".to_string(),
    };

    let on_fetch_models = cbs.on_fetch_models;
    let on_add_custom_model = cbs.on_add_custom_model;
    let on_test_connection = cbs.on_test_connection;
    let on_save_profile = std::rc::Rc::new(cbs.on_save_profile);
    let on_save_only = on_save_profile.clone();
    let on_save_primary = on_save_profile;
    let on_delete_profile = cbs.on_delete_profile;

    let active_primary_pair = props
        .active_primary_llm
        .map(|c| (c.id.as_str(), c.model.as_str()));
    let active_fast_pair = props
        .active_fast_llm
        .map(|c| (c.id.as_str(), c.model.as_str()));

    let mut mounted_models_list = div().flex().flex_col().gap_1p5();
    if props.editing_profile_models.is_empty() {
        mounted_models_list = mounted_models_list.child(
            div()
                .px_3()
                .py_2p5()
                .rounded_lg()
                .bg(theme::bg_root())
                .border_1()
                .border_color(theme::border_subtle())
                .text_xs()
                .text_color(theme::text_muted())
                .child("尚未挂载模型，可手动添加或点击「拉取模型」。"),
        );
    } else {
        for (m_idx, model_id) in props.editing_profile_models.iter().enumerate() {
            let is_primary_model = props.editing_profile_id.is_some()
                && active_primary_pair
                    == Some((
                        props.editing_profile_id.unwrap_or_default(),
                        model_id.as_str(),
                    ));
            let is_fast_model = props.editing_profile_id.is_some()
                && active_fast_pair
                    == Some((
                        props.editing_profile_id.unwrap_or_default(),
                        model_id.as_str(),
                    ));
            let is_highlighted = is_primary_model || is_fast_model;
            let m_cap_id = model_id.clone();
            let m_remove = model_id.clone();
            let cb_remove = cbs.on_remove_model.clone();
            let p_for_cap = props.editing_profile_id.unwrap_or_default().to_string();

            let mut row = div()
                .id(("mounted-model-row", m_idx))
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(if is_highlighted {
                    theme::accent_bg()
                } else {
                    theme::bg_root()
                })
                .border_1()
                .border_color(if is_highlighted {
                    theme::border_focus()
                } else {
                    theme::border_subtle()
                })
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(160.0))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .min_w_0()
                                .text_xs()
                                .font_family(theme::mono_font())
                                .text_color(theme::text_primary())
                                .truncate()
                                .child(model_id.clone()),
                        )
                        .when(is_primary_model, |el| {
                            el.child(role_badge("当前主力", true))
                        })
                        .when(is_fast_model, |el| el.child(role_badge("当前高速", false))),
                );

            let mut actions = div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1();
            if is_editing_existing && !is_mock_profile {
                let editing_prof = props
                    .llm_profiles
                    .iter()
                    .find(|p| Some(p.id.as_str()) == props.editing_profile_id);
                let cur_caps = editing_prof
                    .and_then(|p| p.model_capabilities.get(model_id))
                    .cloned()
                    .unwrap_or_default();
                let cap_defs: [(&'static str, bool, u8); 4] = [
                    ("文本生成", cur_caps.text_generation, 0),
                    ("流式", cur_caps.streaming, 1),
                    ("工具调用", cur_caps.tool_calling, 2),
                    ("轻量高速", cur_caps.fast_tasks, 3),
                ];
                let mut cap_row = div().flex().flex_wrap().items_center().gap_1();
                for (label, enabled, bit) in cap_defs {
                    let cb_cap = cbs.on_toggle_model_capability.clone();
                    let pid_cap = p_for_cap.clone();
                    let mid_cap = m_cap_id.clone();
                    let mut next_caps = cur_caps.clone();
                    match bit {
                        0 => next_caps.text_generation = !enabled,
                        1 => next_caps.streaming = !enabled,
                        2 => next_caps.tool_calling = !enabled,
                        _ => next_caps.fast_tasks = !enabled,
                    }
                    cap_row = cap_row.child(
                        div()
                            .id(("btn-cap-chip", m_idx * 10 + bit as usize))
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .cursor_pointer()
                            .when(enabled, |el| {
                                el.bg(theme::accent_bg())
                                    .border_1()
                                    .border_color(theme::border_focus())
                                    .hover(|s| s.bg(theme::accent_bg()))
                            })
                            .when(!enabled, |el| {
                                el.bg(theme::bg_elevated()).hover(|s| {
                                    s.bg(theme::bg_hover()).text_color(theme::text_secondary())
                                })
                            })
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .text_xs()
                            .text_color(if enabled {
                                theme::accent_text()
                            } else {
                                theme::text_muted()
                            })
                            .on_click(move |_, _, cx| {
                                cb_cap(pid_cap.clone(), mid_cap.clone(), next_caps.clone(), cx);
                            })
                            .child(label),
                    );
                }
                actions = actions.child(cap_row);
            }
            if props.editing_profile_models.len() > 1 {
                actions = actions.child(
                    div()
                        .id(("btn-rm-model", m_idx))
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::status_err()))
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .text_xs()
                        .text_color(theme::text_muted())
                        .on_click(move |_, _, cx| cb_remove(m_remove.clone(), cx))
                        .child("移除"),
                );
            }
            row = row.child(actions);
            mounted_models_list = mounted_models_list.child(row);
        }
    }

    let form_card = div()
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
                .pb_1p5()
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(form_title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(props.selected_llm_kind.protocol_label()),
                ),
        )
        .child(field_label("接入协议"))
        .child(proto_row)
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(200.0))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(field_label("配置名称"))
                        .child(Input::new(props.llm_name_input)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(200.0))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(field_label("默认模型 ID"))
                        .child(Input::new(props.llm_model_input)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(200.0))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(field_label("Base URL（留空用默认）"))
                        .child(Input::new(props.llm_base_url_input)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(200.0))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(field_label("API Key（留空沿用已存密钥）"))
                        .child(Input::new(props.llm_key_input).mask_toggle()),
                ),
        )
        .child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(theme::border_subtle())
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
                        .child(field_label("已挂载模型与功能配置（点击标签切换能力）"))
                        .child(
                            div()
                                .when(props.llm_fetching_models, |d| d.cursor_not_allowed())
                                .child(
                                    Button::new("btn-fetch-remote-models")
                                        .compact()
                                        .secondary()
                                        .disabled(props.llm_fetching_models)
                                        .label(if props.llm_fetching_models {
                                            "拉取中..."
                                        } else {
                                            "拉取远端模型 (/models)"
                                        })
                                        .on_click(move |_, _, cx| on_fetch_models(cx)),
                                ),
                        ),
                )
                .when(props.llm_fetching_models, |el| {
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(Spinner::new().with_size(Size::XSmall))
                            .child("正在请求远端 /models 接口..."),
                    )
                })
                .when(!props.fetched_remote_models.is_empty(), |el| {
                    let mut chips = div().flex().flex_wrap().gap_1p5();
                    for (r_idx, rm) in props.fetched_remote_models.iter().take(24).enumerate() {
                        let already = props.editing_profile_models.iter().any(|m| m == rm);
                        let cb_add = cbs.on_add_fetched_model.clone();
                        let rm_clone = rm.clone();
                        chips = chips.child(
                            div()
                                .id(("remote-model-chip", r_idx))
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .cursor_pointer()
                                .bg(if already {
                                    theme::accent_bg()
                                } else {
                                    theme::bg_root()
                                })
                                .border_1()
                                .border_color(if already {
                                    theme::border_focus()
                                } else {
                                    theme::border_subtle()
                                })
                                .when(already, |el| el.hover(|s| s.bg(theme::accent_bg())))
                                .when(!already, |el| {
                                    el.hover(|s| {
                                        s.bg(theme::bg_hover()).border_color(theme::border_strong())
                                    })
                                })
                                .active(|s| s.bg(theme::bg_active_tab()))
                                .text_xs()
                                .font_family(theme::mono_font())
                                .text_color(if already {
                                    theme::accent_text()
                                } else {
                                    theme::text_secondary()
                                })
                                .on_click(move |_, window, cx| {
                                    cb_add(rm_clone.clone(), window, cx);
                                })
                                .child(if already {
                                    format!("✓ {rm}")
                                } else {
                                    format!("+ {rm}")
                                }),
                        );
                    }
                    el.child(theme::section_reveal_transition(
                        (
                            "ai-fetched-models-reveal",
                            props.fetched_remote_models.len(),
                        ),
                        div()
                            .p_2p5()
                            .rounded_lg()
                            .bg(theme::bg_elevated())
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child("点击远端模型添加到本配置:"),
                            )
                            .child(chips),
                    ))
                })
                .child(mounted_models_list)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(props.llm_custom_model_input)),
                        )
                        .child(
                            Button::new("btn-add-custom-model")
                                .compact()
                                .secondary()
                                .label("+ 添加模型")
                                .on_click(move |_, window, cx| on_add_custom_model(window, cx)),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .pt_2p5()
                .border_t_1()
                .border_color(theme::border_subtle())
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .when(props.llm_testing, |d| d.cursor_not_allowed())
                                .child(
                                    Button::new("btn-test-llm")
                                        .compact()
                                        .secondary()
                                        .disabled(props.llm_testing)
                                        .label(if props.llm_testing {
                                            "检测中..."
                                        } else {
                                            "测试连接 (3 项)"
                                        })
                                        .on_click(move |_, _, cx| on_test_connection(cx)),
                                ),
                        )
                        .child(
                            Button::new("btn-save-llm-only")
                                .compact()
                                .secondary()
                                .label("仅保存")
                                .on_click(move |_, window, cx| {
                                    on_save_only(false, false, window, cx)
                                }),
                        )
                        .child(
                            Button::new("btn-save-llm-primary")
                                .compact()
                                .primary()
                                .label("保存并设为主力")
                                .on_click(move |_, window, cx| {
                                    on_save_primary(true, false, window, cx)
                                }),
                        ),
                )
                .when(is_editing_existing && !is_mock_profile, |el| {
                    el.child(
                        Button::new("btn-delete-llm-profile")
                            .compact()
                            .danger()
                            .label("删除配置")
                            .on_click(move |_, window, cx| on_delete_profile(window, cx)),
                    )
                }),
        );

    let mut right_detail_inner = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2p5()
        .child(form_card);

    if let Some(msg) = props.llm_status_msg {
        right_detail_inner = right_detail_inner.child(theme::section_reveal_transition(
            ("ai-status-reveal", stable_key(msg)),
            info_card("模型配置状态", msg.to_string()),
        ));
    }

    if let Some(rep) = props.llm_test_report {
        let rep_sig = format!(
            "{}:{}:{}:{}:{}",
            rep.provider_kind.display_name(),
            rep.model,
            rep.text_generation_ok,
            rep.streaming_ok,
            rep.tool_calling_ok
        );
        right_detail_inner = right_detail_inner.child(theme::section_reveal_transition(
            ("ai-report-reveal", stable_key(&rep_sig)),
            div()
                .p_3()
                .rounded_xl()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(if rep.all_passed() {
                    theme::status_ok()
                } else {
                    theme::border_strong()
                })
                .flex()
                .flex_col()
                .gap_1p5()
                .text_xs()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(format!(
                            "连接检测报告 · {} ({})",
                            rep.provider_kind.display_name(),
                            rep.model
                        )),
                )
                .child(check_row(
                    "1. 基础文本生成",
                    rep.text_generation_ok,
                    &rep.text_detail,
                ))
                .child(check_row(
                    "2. 实时流式输出",
                    rep.streaming_ok,
                    &rep.streaming_detail,
                ))
                .child(check_row(
                    "3. 结构化工具调用兼容性",
                    rep.tool_calling_ok,
                    &rep.tool_calling_detail,
                )),
        ));
    }

    let detail_anim_key = stable_key(props.editing_profile_id.unwrap_or("__new__"));
    let right_detail = div()
        .flex_1()
        .min_w(px(360.0))
        .child(theme::panel_reveal_transition(
            ("ai-detail-anim", detail_anim_key),
            4.0,
            theme::MOTION_DURATION_TAB_MS,
            right_detail_inner,
        ));

    content = content.child(
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap_3()
            .child(left_master)
            .child(right_detail),
    );

    content
}

fn role_summary_card(
    icon: IconName,
    title: &str,
    model_text: &str,
    desc: &str,
) -> impl IntoElement {
    div()
        .flex_1()
        .min_w(px(220.0))
        .p_3()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(theme::icon_xs(icon, theme::accent_text()))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(title.to_string()),
                ),
        )
        .child(
            div()
                .text_xs()
                .font_family(theme::mono_font())
                .text_color(theme::accent_text())
                .truncate()
                .child(model_text.to_string()),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .child(desc.to_string()),
        )
}

fn role_badge(label: &str, is_primary: bool) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(if is_primary {
            theme::accent_bg()
        } else {
            theme::bg_elevated()
        })
        .border_1()
        .border_color(if is_primary {
            theme::border_focus()
        } else {
            theme::border_subtle()
        })
        .text_xs()
        .text_color(if is_primary {
            theme::accent_text()
        } else {
            theme::text_secondary()
        })
        .child(label.to_string())
}

fn render_agent_settings_section(
    props: &SettingsViewProps<'_>,
    cbs: AgentSettingsCallbacks,
) -> gpui_kit::Div {
    let mut content = div().flex().flex_col().gap_3();
    let budget = props.agent_budget;
    let on_update = cbs.on_update_budget;

    let mut turns_row = div().flex().flex_wrap().items_center().gap_2();
    for t in [8usize, 16, 24, 32] {
        let active = budget.max_turns == t;
        let next = BudgetPolicy {
            max_turns: t,
            ..budget.clone()
        };
        let cb = on_update.clone();
        turns_row = turns_row.child(policy_chip(
            ("budget-turns", t),
            format!("{t} 轮"),
            active,
            move |cx| cb(next.clone(), cx),
        ));
    }

    let mut tools_row = div().flex().flex_wrap().items_center().gap_2();
    for c in [16u32, 32, 48, 64] {
        let active = budget.max_tool_calls == c;
        let next = BudgetPolicy {
            max_tool_calls: c,
            ..budget.clone()
        };
        let cb = on_update.clone();
        tools_row = tools_row.child(policy_chip(
            ("budget-tools", c as usize),
            format!("{c} 次"),
            active,
            move |cx| cb(next.clone(), cx),
        ));
    }

    let mut tokens_row = div().flex().flex_wrap().items_center().gap_2();
    for tok in [200_000u64, 400_000, 800_000] {
        let active = budget.max_total_tokens == tok;
        let next = BudgetPolicy {
            max_total_tokens: tok,
            ..budget.clone()
        };
        let cb = on_update.clone();
        tokens_row = tokens_row.child(policy_chip(
            ("budget-tokens", tok as usize),
            format!("{}K", tok / 1000),
            active,
            move |cx| cb(next.clone(), cx),
        ));
    }

    let mut timeout_row = div().flex().flex_wrap().items_center().gap_2();
    for secs in [180u64, 300, 600] {
        let active = budget.total_timeout_secs == secs;
        let next = BudgetPolicy {
            total_timeout_secs: secs,
            ..budget.clone()
        };
        let cb = on_update.clone();
        timeout_row = timeout_row.child(policy_chip(
            ("budget-timeout", secs as usize),
            format!("{secs}s"),
            active,
            move |cx| cb(next.clone(), cx),
        ));
    }

    let toggled_approval = BudgetPolicy {
        require_approval_for_writes: !budget.require_approval_for_writes,
        ..budget.clone()
    };
    let cb_approval = on_update;

    let budget_card = div()
        .p_4()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_3()
        .child(field_label("单次研究最大推演轮次 (max_turns)"))
        .child(turns_row)
        .child(field_label("单次最大工具调用次数 (max_tool_calls)"))
        .child(tools_row)
        .child(field_label("累计 Token 熔断上限 (max_total_tokens)"))
        .child(tokens_row)
        .child(field_label("单次任务总超时 (total_timeout_secs)"))
        .child(timeout_row)
        .child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap_2()
                .child(field_label("写操作与工作区变更审批"))
                .child(
                    div()
                        .id("btn-agent-toggle-write-approval")
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .cursor_pointer()
                        .bg(theme::bg_root())
                        .border_1()
                        .border_color(if budget.require_approval_for_writes {
                            theme::border_focus()
                        } else {
                            theme::border_subtle()
                        })
                        .hover(|s| {
                            s.bg(theme::bg_hover()).border_color(
                                if budget.require_approval_for_writes {
                                    theme::border_focus()
                                } else {
                                    theme::border_strong()
                                },
                            )
                        })
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .on_click(move |_, _, cx| cb_approval(toggled_approval.clone(), cx))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_primary())
                                .child("执行写入/修改自选股/打开图表等操作前需人工审批"),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if budget.require_approval_for_writes {
                                    theme::accent_text()
                                } else {
                                    theme::text_muted()
                                })
                                .child(if budget.require_approval_for_writes {
                                    "已开启 · 弹窗确认"
                                } else {
                                    "自动放行"
                                }),
                        ),
                ),
        );

    let mut skills_list = div().flex().flex_col().gap_1();
    for (sk_idx, sk) in props.skills.iter().enumerate() {
        skills_list = skills_list.child(
            div()
                .px_2p5()
                .py_2()
                .rounded_lg()
                .bg(if sk_idx % 2 == 0 {
                    theme::bg_root()
                } else {
                    theme::bg_surface()
                })
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .text_xs()
                .child(
                    div()
                        .w(px(136.0))
                        .flex_shrink_0()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .truncate()
                        .child(sk.name.clone()),
                )
                .child(
                    div()
                        .w(px(164.0))
                        .flex_shrink_0()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_muted())
                        .truncate()
                        .child(sk.id.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.0))
                        .text_color(theme::text_secondary())
                        .child(sk.description.clone()),
                ),
        );
    }

    let skills_rows = div()
        .p_4()
        .rounded_xl()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .pb_2()
                .border_b_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_secondary())
                .child("内置投研方法论 (Skills)")
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_muted())
                        .child(format!("{} 套", props.skills.len())),
                ),
        )
        .child(skills_list);

    content = content
        .child(section_header(
            "智能体运行策略与预算边界",
            "BudgetPolicy 与写操作审批策略支持热更新并持久化。",
        ))
        .child(budget_card)
        .child(skills_rows);

    content
}

fn policy_chip(
    id: (&'static str, usize),
    label: String,
    active: bool,
    on_click: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px_2p5()
        .py_1()
        .rounded_lg()
        .cursor_pointer()
        .bg(if active {
            theme::accent_bg()
        } else {
            theme::bg_root()
        })
        .border_1()
        .border_color(if active {
            theme::border_focus()
        } else {
            theme::border_subtle()
        })
        .when(active, |el| {
            el.hover(|s| s.bg(theme::accent_bg()).border_color(theme::border_focus()))
        })
        .when(!active, |el| {
            el.hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong()))
        })
        .active(|s| s.bg(theme::bg_active_tab()))
        .text_xs()
        .font_family(theme::mono_font())
        .font_weight(if active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(if active {
            theme::accent_text()
        } else {
            theme::text_secondary()
        })
        .on_click(move |_, _, cx| on_click(cx))
        .child(label)
}
