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
    ModelRole, ResearchSkill,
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
    MarketData,
    Sandbox,
    Agent,
    Privacy,
}

impl SettingsCategory {
    pub fn label(&self) -> &'static str {
        match self {
            Self::General => "通用与工作区",
            Self::AiProviders => "AI 模型配置",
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
            Self::MarketData => IconName::Database,
            Self::Sandbox => IconName::Layers,
            Self::Agent => IconName::Cpu,
            Self::Privacy => IconName::ShieldCheck,
        }
    }

    pub const ALL: [Self; 6] = [
        Self::General,
        Self::AiProviders,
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
pub type AssignRoleCb = std::rc::Rc<Box<dyn Fn(String, String, ModelRole, &mut App)>>;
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
    pub on_assign_role: AssignRoleCb,
    pub on_save_profile: SaveProfileCb,
    pub on_test_connection: Box<dyn Fn(&mut App)>,
    pub on_delete_profile: WinAppCb,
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
                .rounded_md()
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
                .hover(|s| {
                    s.bg(if is_sel {
                        theme::accent_bg()
                    } else {
                        theme::bg_hover()
                    })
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

    let key_backend_label = match props.credential_status.active_mode {
        Some(CredentialBackendMode::OsKeyring) => "OS Keyring 已保护",
        Some(CredentialBackendMode::MemorySessionOnly) => "仅内存会话模式",
        None => "等待授权初始化",
    };

    left_nav = left_nav.child(
        div()
            .mt_auto()
            .p_2p5()
            .rounded_md()
            .bg(theme::bg_surface())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .flex_col()
            .gap_1()
            .text_xs()
            .child(
                div()
                    .text_color(theme::text_primary())
                    .child(if props.is_mock_data {
                        "行情: 离线演示数据"
                    } else {
                        "行情: FMP 实时接入"
                    }),
            )
            .child(
                div()
                    .text_color(theme::text_muted())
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
                .rounded_lg()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap_2p5()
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
                    "本地存储位置、外观主题与工作区运行状态",
                ))
                .child(theme_card)
                .child(info_card_mono(
                    "本地 SQLite WAL 数据库路径",
                    props.db_path.to_string(),
                ))
                .child(info_card(
                    "完全解耦的 BYOK 架构",
                    "行情数据源 (FMP) 与 AI 模型提供方完全独立。即便暂未配置 LLM Key，您仍可正常浏览 K 线图表、自选股与财报数据。".to_string(),
                ));
        }
        SettingsCategory::AiProviders => {
            content = content.child(render_ai_providers_section(&props, ai_cbs));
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
                        .rounded_lg()
                        .bg(theme::bg_surface())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child(format!(
                                    "当前模式: {} | 权限等级: {} | 已存密钥: {}",
                                    if props.is_mock_data {
                                        "离线演示数据集"
                                    } else {
                                        "FMP 实时接口"
                                    },
                                    props.fmp_caps.tier.display_name(),
                                    props.fmp_masked_preview.unwrap_or("未配置")
                                )),
                        )
                        .child(field_label("FMP API Key"))
                        .child(Input::new(props.fmp_key_input).mask_toggle())
                        .child(
                            div()
                                .flex()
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
                content = content.child(info_card("FMP 校验结果", msg.to_string()));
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
                    .rounded_lg()
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(field_label("本地行情缓存 (内存 + SQLite 二级持久化)"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(format!(
                                "当前有效缓存: {} 条 · 占用空间: {} | 分级策略: 实时报价 60s · K 线按日期增量同步 (30s 实时融合) · 财报 24h · 档案 7d",
                                props.market_cache_stats.entry_count,
                                cache_size_label
                            )),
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

            content = content.child(info_card(
                "已探测接口能力列表",
                format!(
                    "可用接口 ({}): {:?}\n受限接口 ({}): {:?}",
                    props.fmp_caps.available_endpoints.len(),
                    props.fmp_caps.available_endpoints,
                    props.fmp_caps.unavailable_endpoints.len(),
                    props.fmp_caps.unavailable_endpoints,
                ),
            ));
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
                .rounded_lg()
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
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(theme::bg_elevated())
                                .border_1()
                                .border_color(theme::border_subtle())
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
                        .text_xs()
                        .font_family(theme::mono_font())
                        .text_color(theme::text_secondary())
                        .child(format!(
                            "状态: {} · AOT 缓存: {} · 校验: {} · 占用: {:.1} MB",
                            status.detail,
                            if status.cwasm_cached {
                                "已启用 (.cwasm)"
                            } else {
                                "待编译"
                            },
                            sha_text,
                            size_mb
                        )),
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
                            Button::new("btn-sandbox-install")
                                .compact()
                                .primary()
                                .label(install_label)
                                .disabled(props.sandbox_busy)
                                .on_click(move |_, _, cx| on_install(cx)),
                        )
                        .child(
                            Button::new("btn-sandbox-verify")
                                .compact()
                                .label("完整性校验 (SHA-256)")
                                .disabled(!status.installed || props.sandbox_busy)
                                .on_click(move |_, _, cx| on_verify(cx)),
                        )
                        .child(
                            Button::new("btn-sandbox-clear-cache")
                                .compact()
                                .label("清理 .cwasm 缓存")
                                .disabled(!status.cwasm_cached || props.sandbox_busy)
                                .on_click(move |_, _, cx| on_clear(cx)),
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
                mem_row = mem_row.child(
                    div()
                        .id(("sbx-mem", mb))
                        .px_2p5()
                        .py_1()
                        .rounded_md()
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
                        .hover(|s| s.bg(theme::bg_hover()))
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
                        .on_click(move |_, _, cx| cb(next_cfg.clone(), cx))
                        .child(format!("{mb} MB")),
                );
            }

            let mut timeout_row = div().flex().flex_wrap().items_center().gap_2();
            for secs in [15u64, 30, 60] {
                let active = cfg.timeout_secs == secs;
                let next_cfg = SandboxConfig {
                    timeout_secs: secs,
                    ..cfg.clone()
                };
                let cb = on_update_cfg.clone();
                timeout_row = timeout_row.child(
                    div()
                        .id(("sbx-timeout", secs as usize))
                        .px_2p5()
                        .py_1()
                        .rounded_md()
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
                        .hover(|s| s.bg(theme::bg_hover()))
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
                        .on_click(move |_, _, cx| cb(next_cfg.clone(), cx))
                        .child(format!("{secs}s")),
                );
            }

            let toggled_cfg = SandboxConfig {
                require_approval: !cfg.require_approval,
                ..cfg.clone()
            };
            let cb_approval = on_update_cfg.clone();

            let policy_card = div()
                .p_4()
                .rounded_lg()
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
                .child(field_label("代码执行审批策略"))
                .child(
                    div()
                        .id("btn-sbx-toggle-approval")
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(theme::bg_root())
                        .border_1()
                        .border_color(if cfg.require_approval {
                            theme::border_focus()
                        } else {
                            theme::border_subtle()
                        })
                        .hover(|s| s.bg(theme::bg_hover()))
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .flex()
                        .items_center()
                        .justify_between()
                        .on_click(move |_, _, cx| cb_approval(toggled_cfg.clone(), cx))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_primary())
                                .child("Agent 执行 Python 代码前需人工确认"),
                        )
                        .child(
                            div()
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
                );

            content = content
                .child(section_header(
                    "Python 科学计算沙箱 (Wasmtime 51 · wasi-python)",
                    "内置独立隔离 WebAssembly Python 环境，预装 numpy / scipy / pandas / statsmodels / sklearn，严禁探测系统 Python、挂载宿主目录或访问网络。",
                ))
                .child(runtime_card)
                .child(policy_card);

            if let Some(msg) = props.sandbox_status_msg {
                content = content.child(info_card("沙箱操作反馈", msg.to_string()));
            }

            content = content.child(info_card(
                "5 层纵深安全防线",
                "1) 仅只读挂载 lib/python315.zip 至 /usr/local/lib；\n2) WASI zero-network 与 zero-env 阻断一切外网与环境变量泄露；\n3) ImportBlocker 锁死 socket / urllib / subprocess / ctypes / pip / matplotlib；\n4) 50ms Epoch 心跳熔断无限循环；\n5) StoreLimits 硬限线性内存，所有股票行情与自选股仅经宿主机内存 RPC 受控注入并自动生成 EvidenceRef。".to_string(),
            ));
        }
        SettingsCategory::Agent => {
            content = content.child(render_agent_settings_section(&props, agent_cbs));
        }
        SettingsCategory::Privacy => {
            let on_enable_memory_mode = market_cbs.on_enable_memory_mode;
            let mode_text = match props.credential_status.active_mode {
                Some(CredentialBackendMode::OsKeyring) => {
                    "操作系统原生凭据库 (OS Keyring · 已激活)"
                }
                Some(CredentialBackendMode::MemorySessionOnly) => {
                    "仅内存会话模式（退出即销毁，不写磁盘）"
                }
                None => "未初始化（系统 Keyring 不可用，等待用户明确授权）",
            };

            let mut card = div()
                .p_4()
                .rounded_lg()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_primary())
                        .child(format!("凭据后端状态: {mode_text}")),
                );

            if let Some(err) = &props.credential_status.os_keyring_error {
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child(format!("系统凭据库提示: {err}")),
                );
            }

            if props.credential_status.active_mode.is_none() {
                card = card.child(
                    Button::new("btn-consent-memory-cred")
                        .compact()
                        .warning()
                        .label("启用仅内存会话密钥模式（不写入本地磁盘）")
                        .on_click(move |_, _, cx| on_enable_memory_mode(cx)),
                );
            }

            content = content
                .child(section_header(
                    "隐私保护与密钥脱敏机制",
                    "严禁将明文 API Key 写入 SQLite、日志、Agent 对话记录或导出的研究报告。",
                ))
                .child(card)
                .child(info_card(
                    "FMP 合规使用提示",
                    "自动化测试严格使用离线 Mock 数据源。若用于公开发行或商业分发，请确认 FMP 商业授权对 BYOK 展示与 LLM 上下文的许可范围。".to_string(),
                ));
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
                .child(content),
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
        .hover(|s| {
            s.bg(if selected {
                theme::accent_bg()
            } else {
                theme::bg_hover()
            })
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
                        .when(selected, |el| {
                            el.child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::accent_text())
                                    .child("当前"),
                            )
                        }),
                )
                .child(div().text_xs().text_color(theme::text_muted()).child(desc)),
        )
}

fn section_header(title: &str, subtitle: &str) -> impl IntoElement {
    div()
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

fn info_card(title: &str, body: String) -> impl IntoElement {
    div()
        .p_3p5()
        .rounded_lg()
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
        .rounded_lg()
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
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_color(if ok {
                    theme::status_ok()
                } else {
                    theme::status_err()
                })
                .child(format!("{} {label}", if ok { "✓" } else { "✕" })),
        )
        .child(
            div()
                .text_color(theme::text_secondary())
                .child(detail.to_string()),
        )
}

fn render_ai_providers_section(
    props: &SettingsViewProps<'_>,
    cbs: AiSettingsCallbacks,
) -> gpui_kit::Div {
    let mut content = div().flex().flex_col().gap_3();
    content = content.child(section_header(
        "AI 模型配置与双角色路由 (BYOK)",
        "自由添加多组 API 端点与模型列表，支持为「主力投研」与「轻量高速（如 Qwen 等低延迟模型）」分别指定供应方与模型。所有 API Key 仅保存于系统凭据库。",
    ));

    // 1. 双角色路由摘要卡
    let primary_label = props
        .active_primary_llm
        .map(|c| format!("{} · {}", c.display_name, c.model))
        .unwrap_or_else(|| "Mock Research Demo · folio-mock-analyst-v1".to_string());
    let fast_label = props
        .active_fast_llm
        .map(|c| format!("{} · {}", c.display_name, c.model))
        .unwrap_or_else(|| primary_label.clone());

    content = content.child(
        div()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(role_summary_card(
                IconName::Cpu,
                "主力投研模型 (Primary)",
                &primary_label,
                "负责多轮 Tool Calling、财报深挖、DCF 建模与完整研报撰写",
            ))
            .child(role_summary_card(
                IconName::Activity,
                "轻量高速模型 (Fast / Qwen 等)",
                &fast_label,
                "负责证据链解读、财报单元格快解、自选股巡检与会话自动命名",
            )),
    );

    // 2. 已配置的 API 供应方卡片列表 + 新建按钮
    let on_new_profile = cbs.on_new_profile;
    let mut profiles_grid = div().flex().flex_wrap().gap_2();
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

        let mut badges = div().flex().items_center().gap_1();
        if prof.is_primary {
            badges = badges.child(role_badge("主力", true));
        }
        if prof.is_fast {
            badges = badges.child(role_badge("高速", false));
        }

        profiles_grid = profiles_grid.child(
            div()
                .id(("llm-profile-card", idx))
                .w(px(236.0))
                .p_2p5()
                .rounded_md()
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
                .hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong()))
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
                        .text_xs()
                        .text_color(theme::text_muted())
                        .truncate()
                        .child(format!(
                            "{} · {} · {} 个模型",
                            prof.kind.protocol_label(),
                            key_desc,
                            prof.models.len()
                        )),
                ),
        );
    }

    content = content.child(
        div()
            .p_3p5()
            .rounded_lg()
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
                    .child(field_label("已保存的 API 供应方与端点配置"))
                    .child(
                        Button::new("btn-new-llm-profile")
                            .compact()
                            .secondary()
                            .label("+ 新建 API 配置")
                            .on_click(move |_, window, cx| on_new_profile(window, cx)),
                    ),
            )
            .child(profiles_grid),
    );

    // 3. 协议选择与编辑表单
    let mut proto_row = div().flex().flex_wrap().gap_1p5();
    for (idx, kind) in LlmProviderKind::ALL_PROTOCOLS.into_iter().enumerate() {
        let is_sel = kind == props.selected_llm_kind;
        let cb = cbs.on_select_protocol.clone();
        proto_row = proto_row.child(
            div()
                .id(("llm-proto", idx))
                .px_2p5()
                .py_1()
                .rounded_md()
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
                .hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong()))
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

    let mut mounted_models_list = div().flex().flex_col().gap_1();
    if props.editing_profile_models.is_empty() {
        mounted_models_list = mounted_models_list.child(
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .child("尚未挂载额外模型，可通过下方输入或「拉取模型列表」添加。"),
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
            let profile_id_for_role = props.editing_profile_id.unwrap_or_default().to_string();
            let m_primary = model_id.clone();
            let m_fast = model_id.clone();
            let m_remove = model_id.clone();
            let cb_assign_primary = cbs.on_assign_role.clone();
            let cb_assign_fast = cbs.on_assign_role.clone();
            let cb_remove = cbs.on_remove_model.clone();
            let p_for_primary = profile_id_for_role.clone();
            let p_for_fast = profile_id_for_role;

            let mut row = div()
                .id(("mounted-model-row", m_idx))
                .px_2p5()
                .py_1p5()
                .rounded_md()
                .bg(theme::bg_root())
                .border_1()
                .border_color(if is_primary_model || is_fast_model {
                    theme::border_focus()
                } else {
                    theme::border_subtle()
                })
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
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

            let mut actions = div().flex().items_center().gap_1p5();
            if is_editing_existing {
                actions = actions
                    .child(
                        div()
                            .id(("btn-set-primary-model", m_idx))
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(theme::button_surface())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .hover(|s| s.bg(theme::button_surface_hover()))
                            .text_xs()
                            .text_color(theme::text_primary())
                            .on_click(move |_, _, cx| {
                                cb_assign_primary(
                                    p_for_primary.clone(),
                                    m_primary.clone(),
                                    ModelRole::Primary,
                                    cx,
                                );
                            })
                            .child("设为主力"),
                    )
                    .child(
                        div()
                            .id(("btn-set-fast-model", m_idx))
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(theme::button_surface())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .hover(|s| s.bg(theme::button_surface_hover()))
                            .text_xs()
                            .text_color(theme::accent_text())
                            .on_click(move |_, _, cx| {
                                cb_assign_fast(
                                    p_for_fast.clone(),
                                    m_fast.clone(),
                                    ModelRole::Fast,
                                    cx,
                                );
                            })
                            .child("设为高速"),
                    );
            }
            if props.editing_profile_models.len() > 1 {
                actions = actions.child(
                    div()
                        .id(("btn-rm-model", m_idx))
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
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
        .rounded_lg()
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
        .child(field_label("接入协议类型"))
        .child(proto_row)
        .child(field_label(
            "配置名称（例如: DeepSeek 官方 / 中转网关 / 本地 Ollama）",
        ))
        .child(Input::new(props.llm_name_input))
        .child(field_label("API Base URL（留空使用协议默认端点）"))
        .child(Input::new(props.llm_base_url_input))
        .child(field_label(
            "API Key（保存至系统凭据库；编辑已有配置时留空表示沿用已存密钥）",
        ))
        .child(Input::new(props.llm_key_input).mask_toggle())
        .child(field_label("默认模型 ID（用于主力对话或测试连接）"))
        .child(Input::new(props.llm_model_input))
        .child(
            div()
                .pt_1()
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
                        .child(field_label("该 API 下的可用模型列表"))
                        .child(
                            Button::new("btn-fetch-remote-models")
                                .compact()
                                .secondary()
                                .disabled(props.llm_fetching_models)
                                .label(if props.llm_fetching_models {
                                    "正在拉取模型..."
                                } else {
                                    "拉取可用模型 (/models)"
                                })
                                .on_click(move |_, _, cx| on_fetch_models(cx)),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("可同时挂接 deepseek-chat / qwen 等模型，按角色分别指定主力与高速"),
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
                                .rounded_sm()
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
                                .hover(|s| s.bg(theme::bg_hover()))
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
                    el.child(
                        div()
                            .p_2()
                            .rounded_md()
                            .bg(theme::bg_elevated())
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child("点击下列远端模型即可添加到本配置:"),
                            )
                            .child(chips),
                    )
                })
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
                                .label("+ 添加模型 ID")
                                .on_click(move |_, window, cx| on_add_custom_model(window, cx)),
                        ),
                )
                .child(mounted_models_list),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("btn-test-llm")
                        .compact()
                        .secondary()
                        .disabled(props.llm_testing)
                        .label(if props.llm_testing {
                            "检测中..."
                        } else {
                            "测试连接（3 项校验）"
                        })
                        .on_click(move |_, _, cx| on_test_connection(cx)),
                )
                .child(
                    Button::new("btn-save-llm-only")
                        .compact()
                        .secondary()
                        .label("仅保存配置")
                        .on_click(move |_, window, cx| on_save_only(false, false, window, cx)),
                )
                .child(
                    Button::new("btn-save-llm-primary")
                        .compact()
                        .primary()
                        .label("保存并设为主力模型")
                        .on_click(move |_, window, cx| on_save_primary(true, false, window, cx)),
                )
                .when(is_editing_existing && !is_mock_profile, |el| {
                    el.child(
                        Button::new("btn-delete-llm-profile")
                            .compact()
                            .label("删除该配置")
                            .on_click(move |_, window, cx| on_delete_profile(window, cx)),
                    )
                }),
        );

    content = content.child(form_card);

    if let Some(msg) = props.llm_status_msg {
        content = content.child(info_card("模型配置状态", msg.to_string()));
    }

    if let Some(rep) = props.llm_test_report {
        content = content.child(
            div()
                .p_3()
                .rounded_lg()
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
                .child(div().text_color(theme::text_primary()).child(format!(
                    "连接检测报告 · {} ({})",
                    rep.provider_kind.display_name(),
                    rep.model
                )))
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
        );
    }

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
        .rounded_lg()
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
        .px_1p5()
        .py_0p5()
        .rounded_sm()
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
        .rounded_lg()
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
        .child(field_label("写操作与工作区变更审批"))
        .child(
            div()
                .id("btn-agent-toggle-write-approval")
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .bg(theme::bg_root())
                .border_1()
                .border_color(if budget.require_approval_for_writes {
                    theme::border_focus()
                } else {
                    theme::border_subtle()
                })
                .hover(|s| s.bg(theme::bg_hover()))
                .flex()
                .items_center()
                .justify_between()
                .on_click(move |_, _, cx| cb_approval(toggled_approval.clone(), cx))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_primary())
                        .child("执行写入/修改自选股/打开图表等操作前需人工审批"),
                )
                .child(
                    div()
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
        );

    let mut skills_card = div()
        .p_4()
        .rounded_lg()
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap_2()
        .child(field_label(&format!(
            "已加载的内置投研方法论 (Skills · 共 {} 套)",
            props.skills.len()
        )));

    for sk in props.skills {
        skills_card = skills_card.child(
            div()
                .p_2()
                .rounded_md()
                .bg(theme::bg_root())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(sk.name.clone()),
                        )
                        .child(
                            div()
                                .font_family(theme::mono_font())
                                .text_color(theme::text_muted())
                                .child(sk.id.clone()),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child(sk.description.clone()),
                ),
        );
    }

    content = content
        .child(section_header(
            "智能体运行策略与预算边界",
            "基于 Rig 0.47.2 运行时，内置 24 个强类型投研工具。下方预算参数支持热更新并持久化至本地配置。",
        ))
        .child(budget_card)
        .child(skills_card)
        .child(info_card(
            "长输出自动落盘与按需查询",
            "超过 12 KiB 的工具返回（如 180 日 K 线、多期财报）自动落盘为会话内 `out-N` 文件引用，仅向模型注入头尾 1 KiB 预览，并通过 `output_query`（head/tail/lines/grep/wc/json_path）按需检索。".to_string(),
        ));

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
        .rounded_md()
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
        .hover(|s| s.bg(theme::bg_hover()))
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
