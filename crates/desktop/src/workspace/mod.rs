pub mod artifact_view;
pub mod chart_view;
pub mod dock_renderer;
pub mod financials_view;
pub mod json_table;
pub mod json_view;
pub mod panels;
pub mod valuation_view;

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{
    AppContext, Context, Decorations, Entity, ExternalPaths, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement,
    PathPromptOptions, Render, ScrollHandle, StatefulInteractiveElement, Styled, Subscription,
    Window,
    assets::IconName,
    component::dock::{DockArea, DockLayout, DockPlacement, PanelId},
    component::input::{InputEvent, InputState},
    component::scroll::ScrollableElement,
    component::spinner::Spinner,
    component::switch::Switch,
    component::tooltip::Tooltip,
    component::{Side, Sizable as _, Size, TitleBar},
    div,
    prelude::FluentBuilder as _,
    px,
};

const LEFT_SIDEBAR_DEFAULT_W: f32 = 274.0;
const LEFT_SIDEBAR_MIN_W: f32 = 200.0;
const LEFT_SIDEBAR_MAX_W: f32 = 460.0;
const RIGHT_SIDEBAR_DEFAULT_W: f32 = 460.0;
const RIGHT_SIDEBAR_MIN_W: f32 = 300.0;
const RIGHT_SIDEBAR_MAX_W: f32 = 760.0;
const CENTER_PANE_MIN_W: f32 = 360.0;
const AGENT_VIEW_CHAT_DEFAULT_W: f32 = 560.0;
const AGENT_VIEW_CHAT_MIN_W: f32 = 360.0;
const AGENT_VIEW_CHAT_MAX_W: f32 = 820.0;
const AGENT_STAGE_MIN_W: f32 = 420.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveResizeSide {
    Left,
    Right,
    AgentViewSplit,
}

#[derive(Debug, Clone, Copy)]
struct SidebarResizeDrag {
    side: ActiveResizeSide,
    start_mouse_x: f32,
    start_width: f32,
}
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use folio_agent::{
    AgentEvent, ApprovalDecision, ApprovalRequest, BudgetPolicy, ConnectionTestReport,
    LlmProviderConfig, LlmProviderKind, LlmProviderProfile, ModelCapabilityConfig, ModelRole,
    ModelTaskAssignments, ModelTaskKind, PlanStepStatus, ResearchPlan, ResearchSkill, TokenUsage,
    WorkspaceCommand,
};
use folio_credentials::CredentialRef;
use folio_finance::{
    Candle, CandleInterval, CompanyProfile, DcfResult, FinancialDataProvider, FinancialStatements,
    HistoricalPriceRequest, MarketRegion, PeerComparisonRow, ProviderCapabilities, Quote,
    StatementPeriod, StatementRequest, Symbol, TechnicalIndicatorsSnapshot,
    build_peer_comparison_row, calculate_dcf, calculate_technical_indicators, currency_symbol,
    default_dcf_input_from_fundamentals, localized_display_name, synthesize_intraday_for_market,
};
use folio_sandbox::{KernelStateSnapshot, RuntimeStatus, SandboxConfig};
use folio_storage::{
    ArtifactRecord, MarketCacheStats, SessionRecord, WatchlistItemRecord, WorkspaceFileRecord,
};

use crate::agent_panel::{
    AgentPanelActions, AgentPanelLayoutMode, AgentPanelViewProps, AssistantTurnState,
    ChatAutoScroll, ChatEntry, TimelineSegment, ToolCardItem, format_compact_bytes,
    render_agent_panel, replay_session_events_to_entries,
};
use crate::agent_view::{
    AgentStageActions, AgentStageKind, AgentStageState, AgentStageViewProps, StageChartSnapshot,
    render_agent_stage,
};
use crate::charts::candlestick::ChartPeriod;
use crate::services::{
    AppServices, ReportBundleSummary, UpsertLlmProfileInput, WatchlistFastNote,
};
use crate::settings::SettingsCategory;
use crate::theme;
use dock_renderer::FolioDockRenderer;
use panels::{StockSubTab, TabKey, WorkspaceTabPanel};

type PanelEntry = (TabKey, Entity<WorkspaceTabPanel>);
type OpenPanelsPartition = (Vec<PanelEntry>, Vec<PanelEntry>, Option<PanelEntry>);

pub(crate) struct SymbolWorkspaceState {
    pub(crate) candles: Vec<Candle>,
    pub(crate) intraday_candles: Vec<Candle>,
    pub(crate) indicators: Option<TechnicalIndicatorsSnapshot>,
    pub(crate) is_loading_market: bool,
    pub(crate) is_loading_intraday: bool,
    pub(crate) is_loading_fundamentals: bool,
    pub(crate) market_error: Option<String>,
    pub(crate) intraday_notice: Option<String>,
    pub(crate) fundamentals_error: Option<String>,
    pub(crate) last_realtime_sync_at: Option<String>,
    pub(crate) chart_period: ChartPeriod,
    pub(crate) show_sma5: bool,
    pub(crate) show_sma20: bool,
    pub(crate) show_sma50: bool,
    pub(crate) statements: Option<FinancialStatements>,
    pub(crate) wacc_pct: f64,
    pub(crate) growth_pct: f64,
    pub(crate) terminal_pct: f64,
    pub(crate) dcf_result: Option<DcfResult>,
    pub(crate) market_rev: u64,
    pub(crate) fundamentals_rev: u64,
}

impl Default for SymbolWorkspaceState {
    fn default() -> Self {
        Self {
            candles: Vec::new(),
            intraday_candles: Vec::new(),
            indicators: None,
            is_loading_market: false,
            is_loading_intraday: false,
            is_loading_fundamentals: false,
            market_error: None,
            intraday_notice: None,
            fundamentals_error: None,
            last_realtime_sync_at: None,
            chart_period: ChartPeriod::Daily,
            show_sma5: true,
            show_sma20: true,
            show_sma50: true,
            statements: None,
            wacc_pct: 9.5,
            growth_pct: 14.0,
            terminal_pct: 3.0,
            dcf_result: None,
            market_rev: 1,
            fundamentals_rev: 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidebarSection {
    Watchlist,
    Research,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MarketFilter {
    All,
    Us,
    Hk,
    Cn,
}

impl MarketFilter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Us => "美股",
            Self::Hk => "港股",
            Self::Cn => "A股",
        }
    }

    fn matches(self, region: MarketRegion) -> bool {
        match self {
            Self::All => true,
            Self::Us => region == MarketRegion::Us,
            Self::Hk => region == MarketRegion::Hk,
            Self::Cn => region == MarketRegion::Cn,
        }
    }
}

pub struct FolioWorkspace {
    pub(crate) services: Arc<AppServices>,
    pub(crate) active_symbol: String,
    center_dock: Entity<DockArea>,
    open_panels: HashMap<TabKey, Entity<WorkspaceTabPanel>>,
    visible_panel_keys: HashMap<TabKey, PanelId>,
    show_layout_popover: bool,
    peers_rev: u64,
    settings_rev: u64,
    sidebar_section: SidebarSection,
    market_filter: MarketFilter,
    show_left_sidebar: bool,
    left_sidebar_anim_seq: usize,
    left_sidebar_width: f32,
    show_agent_panel: bool,
    right_sidebar_anim_seq: usize,
    right_sidebar_width: f32,
    sidebar_resize_drag: Option<SidebarResizeDrag>,

    // Agent View (full-width dual-pane Agent workbench)
    agent_view_mode: bool,
    agent_view_anim_seq: usize,
    agent_view_include_stock_context: bool,
    agent_stage: AgentStageState,
    agent_view_chat_width: f32,
    agent_stepper_scroll_handle: ScrollHandle,

    // Market & Fundamental data
    watchlist: Vec<WatchlistItemRecord>,
    pub(crate) quotes: HashMap<String, Quote>,
    profiles: HashMap<String, CompanyProfile>,
    pub(crate) symbol_states: HashMap<String, SymbolWorkspaceState>,
    pub(crate) is_loading_peers: bool,
    pub(crate) market_cache_stats: MarketCacheStats,
    pub(crate) peers: Vec<PeerComparisonRow>,

    // Artifacts & Watchlist fast insights
    recent_artifacts: Vec<ArtifactRecord>,
    report_bundles: Vec<ReportBundleSummary>,
    ungrouped_artifacts: Vec<ArtifactRecord>,
    show_ungrouped_artifacts: bool,
    workspace_files: Vec<WorkspaceFileRecord>,
    watchlist_notes: HashMap<String, WatchlistFastNote>,
    watchlist_scanning: bool,

    // Watchlist add input
    watchlist_add_input: Entity<InputState>,

    // Agent Panel
    active_conversation_id: String,
    active_session_id: Option<String>,
    recent_sessions: Vec<SessionRecord>,
    show_model_picker: bool,
    show_history_drawer: bool,
    show_usage_popover: bool,
    pub(crate) skills: Vec<ResearchSkill>,
    selected_skill: Option<String>,
    include_active_context: bool,
    follow_agent_trace: bool,
    pub(crate) active_llm_cfg: Option<LlmProviderConfig>,
    pub(crate) fast_llm_cfg: Option<LlmProviderConfig>,
    pub(crate) agent_budget: BudgetPolicy,
    agent_running: bool,
    agent_cancel: Option<CancellationToken>,
    agent_plan: Option<ResearchPlan>,
    agent_plan_expanded: bool,
    last_agent_prompt: Option<(String, Option<String>)>,
    agent_entries: Vec<ChatEntry>,
    agent_next_turn_id: usize,
    agent_next_seg_id: usize,
    agent_usage: TokenUsage,
    agent_prompt_input: Entity<InputState>,
    agent_scroll_handle: ScrollHandle,
    agent_auto_scroll: ChatAutoScroll,
    thinking_scroll_handles: HashMap<(usize, usize), ScrollHandle>,
    pending_approvals: Vec<ApprovalRequest>,

    // Settings
    pub(crate) settings_category: SettingsCategory,
    pub(crate) fmp_caps: ProviderCapabilities,
    pub(crate) fmp_masked_preview: Option<String>,
    pub(crate) fmp_status_msg: Option<String>,
    pub(crate) fmp_key_input: Entity<InputState>,
    pub(crate) llm_profiles: Vec<LlmProviderProfile>,
    pub(crate) editing_profile_id: Option<String>,
    pub(crate) selected_llm_kind: LlmProviderKind,
    pub(crate) llm_name_input: Entity<InputState>,
    pub(crate) llm_model_input: Entity<InputState>,
    pub(crate) llm_base_url_input: Entity<InputState>,
    pub(crate) llm_key_input: Entity<InputState>,
    pub(crate) llm_custom_model_input: Entity<InputState>,
    pub(crate) editing_profile_models: Vec<String>,
    pub(crate) fetched_remote_models: Vec<String>,
    pub(crate) llm_fetching_models: bool,
    pub(crate) llm_testing: bool,
    pub(crate) llm_test_report: Option<ConnectionTestReport>,
    pub(crate) llm_status_msg: Option<String>,
    pub(crate) model_task_assignments: ModelTaskAssignments,
    pub(crate) selected_workbench_task: ModelTaskKind,
    pub(crate) workbench_status_msg: Option<String>,
    pub(crate) sandbox_status: RuntimeStatus,
    pub(crate) sandbox_config: SandboxConfig,
    pub(crate) sandbox_status_msg: Option<String>,
    pub(crate) sandbox_busy: bool,
    kernel_snapshot: KernelStateSnapshot,
    show_kernel_popover: bool,
    _subscriptions: Vec<Subscription>,
}

impl FolioWorkspace {
    pub fn new(services: Arc<AppServices>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let watchlist_add_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("代码: AAPL / 0700.HK"));
        let agent_prompt_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("输入研究指令，例如分析财报、运行 DCF 或撰写投资备忘录...")
        });
        let fmp_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("粘贴 FMP Stable API Key...")
        });
        let llm_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("配置名称，如 DeepSeek 网关"));
        let llm_model_input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("模型 ID");
            s.set_value(LlmProviderKind::MockDemo.default_model(), window, cx);
            s
        });
        let llm_base_url_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("可选自定义 Base URL"));
        let llm_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("粘贴模型 API Key（加密保存至系统凭据库）")
        });
        let llm_custom_model_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("输入模型 ID，如 qwen3-32b / deepseek-chat")
        });

        let subscriptions = vec![
            cx.subscribe_in(
                &agent_prompt_input,
                window,
                |this, _emitter, event: &InputEvent, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false
                        }
                    ) {
                        this.send_agent_prompt(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &watchlist_add_input,
                window,
                |this, _emitter, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.add_watchlist_symbol(window, cx);
                    }
                },
            ),
        ];

        let skills = services.agent_runtime.skills().list().to_vec();
        let agent_budget = services.budget_policy();
        let fmp_caps = services.finance.capabilities();
        let fmp_masked_preview = services
            .credentials
            .masked_preview(&CredentialRef::fmp_default())
            .ok()
            .flatten();
        let active_conversation_id = format!("conv-{}", Uuid::new_v4().simple());
        let sandbox_status = services.sandbox_status();
        let sandbox_config = services.sandbox_config();
        let kernel_snapshot = services.kernel_snapshot(&active_conversation_id);

        let active_symbol = "NVDA".to_string();
        let ws_entity = cx.entity().clone();
        let stock_key = TabKey::Stock(active_symbol.clone());
        let stock_panel = cx.new(|cx| {
            WorkspaceTabPanel::new(
                stock_key.clone(),
                &active_symbol,
                None,
                &ws_entity,
                None,
                cx,
            )
        });

        let mut open_panels = HashMap::new();
        open_panels.insert(stock_key.clone(), stock_panel.clone());

        let mut visible_panel_keys = HashMap::new();
        visible_panel_keys.insert(stock_key, PanelId::from(stock_panel.entity_id()));

        let mut symbol_states = HashMap::new();
        symbol_states.insert(
            active_symbol.clone(),
            SymbolWorkspaceState {
                is_loading_market: true,
                is_loading_fundamentals: true,
                ..SymbolWorkspaceState::default()
            },
        );

        let center_dock = cx.new(|dock_cx| {
            let dock_weak = dock_cx.weak_entity();
            let mut area = DockArea::new("folio-center-dock", Some(1), window, dock_cx)
                .with_renderer(Rc::new(FolioDockRenderer::new(dock_weak)));
            let layout = DockLayout::tabs().panel(stock_panel).active_index(0);
            area.set_center(layout, window, dock_cx);
            area
        });

        let model_task_assignments = services.model_task_assignments();
        let mut ws = Self {
            services,
            active_symbol,
            center_dock,
            open_panels,
            visible_panel_keys,
            show_layout_popover: false,
            peers_rev: 1,
            settings_rev: 1,
            sidebar_section: SidebarSection::Watchlist,
            market_filter: MarketFilter::All,
            show_left_sidebar: true,
            left_sidebar_anim_seq: 0,
            left_sidebar_width: LEFT_SIDEBAR_DEFAULT_W,
            show_agent_panel: true,
            right_sidebar_anim_seq: 0,
            right_sidebar_width: RIGHT_SIDEBAR_DEFAULT_W,
            sidebar_resize_drag: None,
            agent_view_mode: false,
            agent_view_anim_seq: 0,
            agent_view_include_stock_context: false,
            agent_stage: AgentStageState::new(),
            agent_view_chat_width: AGENT_VIEW_CHAT_DEFAULT_W,
            agent_stepper_scroll_handle: ScrollHandle::new(),
            watchlist: Vec::new(),
            quotes: HashMap::new(),
            profiles: HashMap::new(),
            symbol_states,
            is_loading_peers: false,
            market_cache_stats: MarketCacheStats::default(),
            peers: Vec::new(),
            recent_artifacts: Vec::new(),
            report_bundles: Vec::new(),
            ungrouped_artifacts: Vec::new(),
            show_ungrouped_artifacts: false,
            watchlist_notes: HashMap::new(),
            watchlist_scanning: false,
            watchlist_add_input,
            active_conversation_id,
            active_session_id: None,
            recent_sessions: Vec::new(),
            show_model_picker: false,
            show_history_drawer: false,
            show_usage_popover: false,
            skills,
            selected_skill: None,
            include_active_context: true,
            follow_agent_trace: true,
            active_llm_cfg: None,
            fast_llm_cfg: None,
            agent_budget,
            agent_running: false,
            agent_cancel: None,
            agent_plan: None,
            agent_plan_expanded: false,
            last_agent_prompt: None,
            agent_entries: Vec::new(),
            agent_next_turn_id: 1,
            agent_next_seg_id: 1,
            agent_usage: TokenUsage::default(),
            agent_prompt_input,
            agent_scroll_handle: ScrollHandle::new(),
            agent_auto_scroll: ChatAutoScroll::new(),
            thinking_scroll_handles: HashMap::new(),
            pending_approvals: Vec::new(),
            workspace_files: Vec::new(),
            settings_category: SettingsCategory::General,
            fmp_caps,
            fmp_masked_preview,
            fmp_status_msg: None,
            fmp_key_input,
            llm_profiles: Vec::new(),
            editing_profile_id: None,
            selected_llm_kind: LlmProviderKind::MockDemo,
            llm_name_input,
            llm_model_input,
            llm_base_url_input,
            llm_key_input,
            llm_custom_model_input,
            editing_profile_models: vec![LlmProviderKind::MockDemo.default_model().to_string()],
            fetched_remote_models: Vec::new(),
            llm_fetching_models: false,
            llm_testing: false,
            llm_test_report: None,
            llm_status_msg: None,
            model_task_assignments,
            selected_workbench_task: ModelTaskKind::ResearchChat,
            workbench_status_msg: None,
            sandbox_status,
            sandbox_config,
            sandbox_status_msg: None,
            sandbox_busy: false,
            kernel_snapshot,
            show_kernel_popover: false,
            _subscriptions: subscriptions,
        };

        ws.sync_theme_for_active_symbol(cx);
        ws.refresh_initial_state(window, cx);
        ws.start_workspace_command_listener(window, cx);
        ws.start_realtime_kline_poller(cx);
        ws
    }

    fn refresh_initial_state(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.load_watchlist_and_quotes(cx);
        let active_sym = self.active_symbol.clone();
        self.load_symbol_data(active_sym, cx);
        self.load_recent_artifacts(cx);
        self.load_workspace_files(cx);
        self.load_recent_sessions(cx);
        self.load_cached_watchlist_notes(cx);
        self.load_llm_config(window, cx);
        self.refresh_market_cache_stats(cx);
    }

    fn start_workspace_command_listener(&self, window: &Window, cx: &mut Context<Self>) {
        let services = Arc::clone(&self.services);
        let win_handle = window.window_handle();
        let (ui_tx, mut ui_rx) = mpsc::unbounded_channel::<WorkspaceCommand>();

        self.services.runtime.spawn(async move {
            let mut rx = services.workspace_rx.lock().await;
            while let Some(cmd) = rx.recv().await {
                if ui_tx.send(cmd).is_err() {
                    break;
                }
            }
        });

        cx.spawn(async move |this, cx| {
            while let Some(cmd) = ui_rx.recv().await {
                let res = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |ws, cx| {
                        ws.handle_workspace_command(cmd, window, cx);
                    });
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn handle_workspace_command(
        &mut self,
        cmd: WorkspaceCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.agent_stage.apply_workspace_command(&cmd);
        match cmd {
            WorkspaceCommand::OpenChart { symbol, indicators } => {
                let norm = Self::normalize_symbol(&symbol);
                if !norm.is_empty() {
                    if self.agent_view_mode {
                        self.ensure_symbol_loaded(&norm, cx);
                    } else if self.follow_agent_trace {
                        let st = self.symbol_state_mut(&norm);
                        st.show_sma5 = indicators.iter().any(|i| i.eq_ignore_ascii_case("SMA5"));
                        st.show_sma20 = indicators.iter().any(|i| i.eq_ignore_ascii_case("SMA20"));
                        st.show_sma50 = indicators.iter().any(|i| i.eq_ignore_ascii_case("SMA50"));
                        self.mark_symbol_market_dirty(&norm);
                        self.open_stock_tab(norm, Some(StockSubTab::Chart), window, cx);
                    }
                }
            }
            WorkspaceCommand::OpenArtifact { artifact_id, .. } => {
                self.load_recent_artifacts(cx);
                if self.agent_stage.needs_artifact_load(&artifact_id) {
                    let hint = self.lookup_artifact_title_hint(&artifact_id);
                    self.load_stage_artifact(artifact_id.clone(), hint, false, cx);
                }
                if !self.agent_view_mode && self.follow_agent_trace {
                    self.open_artifact(artifact_id, window, cx);
                }
            }
            WorkspaceCommand::OpenFinancials { symbol } => {
                if !self.agent_view_mode && self.follow_agent_trace {
                    let norm = Self::normalize_symbol(&symbol);
                    if !norm.is_empty() {
                        self.open_stock_tab(norm, Some(StockSubTab::Financials), window, cx);
                    }
                }
            }
            WorkspaceCommand::RefreshWatchlist => {
                self.load_watchlist_and_quotes(cx);
            }
        }
        if self.agent_stage.is_follow_live() {
            self.scroll_stepper_to_active();
        }
    }

    fn load_llm_config(&self, window: &Window, cx: &mut Context<Self>) {
        let services = Arc::clone(&self.services);
        let win_handle = window.window_handle();
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let profiles = services.list_llm_profiles().await;
            let primary = services.load_active_llm_config().await;
            let fast = services.load_fast_llm_config().await;
            let task_assignments = services.model_task_assignments();
            let _ = tx.send((profiles, primary, fast, task_assignments));
        });
        cx.spawn(async move |this, cx| {
            if let Ok((profiles, primary, fast, task_assignments)) = rx.await {
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |ws, cx| {
                        ws.llm_profiles = profiles.clone();
                        ws.active_llm_cfg = Some(primary.clone());
                        ws.fast_llm_cfg = Some(fast);
                        ws.model_task_assignments = task_assignments;

                        let target_prof = profiles
                            .iter()
                            .find(|p| p.id == primary.id)
                            .or_else(|| profiles.first())
                            .cloned();
                        if let Some(prof) = target_prof {
                            ws.apply_profile_to_editor(&prof, window, cx);
                        } else {
                            let model = primary.model.clone();
                            let base_url = primary.base_url.clone().unwrap_or_default();
                            ws.selected_llm_kind = primary.kind;
                            ws.llm_model_input
                                .update(cx, |inp, cx| inp.set_value(model, window, cx));
                            ws.llm_base_url_input
                                .update(cx, |inp, cx| inp.set_value(base_url, window, cx));
                        }
                        ws.mark_settings_dirty();
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    fn apply_profile_to_editor(
        &mut self,
        prof: &LlmProviderProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing_profile_id = Some(prof.id.clone());
        self.selected_llm_kind = prof.kind;
        self.editing_profile_models = prof.models.clone();
        self.fetched_remote_models.clear();
        let name = prof.display_name.clone();
        let model = prof.default_model.clone();
        let base_url = prof.base_url.clone().unwrap_or_default();
        self.llm_name_input
            .update(cx, |inp, cx| inp.set_value(name, window, cx));
        self.llm_model_input
            .update(cx, |inp, cx| inp.set_value(model, window, cx));
        self.llm_base_url_input
            .update(cx, |inp, cx| inp.set_value(base_url, window, cx));
        self.llm_key_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
    }

    fn load_watchlist_and_quotes(&self, cx: &mut Context<Self>) {
        enum WatchlistMsg {
            Items(Vec<WatchlistItemRecord>),
            Quote(String, Box<Quote>),
        }

        let services = Arc::clone(&self.services);
        let (tx, mut rx) = mpsc::unbounded_channel::<WatchlistMsg>();

        self.services.runtime.spawn(async move {
            let items = services.load_watchlist().await;
            let symbols: Vec<String> = items.iter().map(|i| i.symbol.clone()).collect();
            let _ = tx.send(WatchlistMsg::Items(items));

            for sym_str in symbols {
                let svc = Arc::clone(&services);
                let tx_q = tx.clone();
                tokio::spawn(async move {
                    if let Ok(q) = svc
                        .finance
                        .quote(&Symbol::new(&sym_str), CancellationToken::new())
                        .await
                    {
                        let _ = tx_q.send(WatchlistMsg::Quote(sym_str, Box::new(q)));
                    }
                });
            }
        });

        cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.recv().await {
                let res = this.update(cx, |ws, cx| match msg {
                    WatchlistMsg::Items(items) => {
                        ws.watchlist = items;
                        ws.sync_theme_for_active_symbol(cx);
                        cx.notify();
                    }
                    WatchlistMsg::Quote(sym, q) => {
                        let norm = Self::normalize_symbol(&sym);
                        let is_active = norm == ws.active_symbol;
                        ws.quotes.insert(norm.clone(), *q);
                        if ws.symbol_states.contains_key(&norm) {
                            ws.mark_symbol_market_dirty(&norm);
                        }
                        if is_active {
                            ws.sync_theme_for_active_symbol(cx);
                        }
                        cx.notify();
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn normalize_symbol(raw: &str) -> String {
        raw.trim().to_uppercase()
    }

    pub(crate) fn symbol_state(&self, sym: &str) -> Option<&SymbolWorkspaceState> {
        let norm = Self::normalize_symbol(sym);
        self.symbol_states.get(&norm)
    }

    pub(crate) fn symbol_state_mut(&mut self, sym: &str) -> &mut SymbolWorkspaceState {
        let norm = Self::normalize_symbol(sym);
        self.symbol_states.entry(norm).or_default()
    }

    pub(crate) fn load_symbol_data(&mut self, symbol: String, cx: &mut Context<Self>) {
        enum SymbolLoadMsg {
            MarketStage {
                symbol: String,
                quote: Box<Option<Quote>>,
                profile: Box<Option<CompanyProfile>>,
                candles: Vec<Candle>,
                indicators: Box<Option<TechnicalIndicatorsSnapshot>>,
                error: Option<String>,
            },
            FundamentalStage {
                symbol: String,
                statements: Box<Option<FinancialStatements>>,
                dcf: Box<Option<DcfResult>>,
                error: Option<String>,
            },
        }

        let norm = Self::normalize_symbol(&symbol);
        if norm.is_empty() {
            return;
        }
        let (wacc, growth, term) = {
            let st = self.symbol_state_mut(&norm);
            st.is_loading_market = true;
            st.is_loading_fundamentals = true;
            st.market_error = None;
            st.fundamentals_error = None;
            (
                st.wacc_pct / 100.0,
                st.growth_pct / 100.0,
                st.terminal_pct / 100.0,
            )
        };
        self.mark_symbol_market_dirty(&norm);
        self.mark_symbol_fundamentals_dirty(&norm);

        let services = Arc::clone(&self.services);
        let (tx, mut rx) = mpsc::unbounded_channel::<SymbolLoadMsg>();

        self.services.runtime.spawn(async move {
            let sym = Symbol::new(&norm);
            let cancel = CancellationToken::new();

            // 阶段 1：并发拉取实时报价、公司档案与 K 线行情，立即渲染图表与顶栏
            let (quote_res, profile_res, candles_res) = tokio::join!(
                services.finance.quote(&sym, cancel.clone()),
                services.finance.company_profile(&sym, cancel.clone()),
                services.finance.historical_prices(
                    HistoricalPriceRequest {
                        symbol: sym.clone(),
                        from: None,
                        to: None,
                        interval: CandleInterval::Daily,
                        limit: None,
                    },
                    cancel.clone(),
                )
            );

            let quote = quote_res.ok();
            let profile = profile_res.ok();
            let (mut candles, market_err) = match candles_res {
                Ok(c) => (c, None),
                Err(e) => (Vec::new(), Some(format!("行情序列加载失败: {e}"))),
            };
            if let Some(q) = quote.as_ref()
                && !candles.is_empty()
            {
                crate::market_cache::merge_quote_into_candles(&mut candles, q);
            }
            let indicators = if candles.is_empty() {
                None
            } else {
                Some(calculate_technical_indicators(sym.as_str(), &candles))
            };

            let _ = tx.send(SymbolLoadMsg::MarketStage {
                symbol: norm.clone(),
                quote: Box::new(quote.clone()),
                profile: Box::new(profile),
                candles,
                indicators: Box::new(indicators),
                error: market_err,
            });

            // 阶段 2：拉取财务报表并计算 DCF 模型
            let (statements, fund_err) = match services
                .finance
                .financial_statements(
                    StatementRequest {
                        symbol: sym.clone(),
                        period: StatementPeriod::Annual,
                        limit: 4,
                    },
                    cancel,
                )
                .await
            {
                Ok(s) => (Some(s), None),
                Err(e) => (None, Some(format!("财务报表加载失败: {e}"))),
            };

            let dcf = statements.as_ref().and_then(|s| {
                let mut input = default_dcf_input_from_fundamentals(
                    sym.as_str(),
                    quote.as_ref(),
                    s.income_statements.first(),
                    s.balance_sheets.first(),
                    s.cash_flows.first(),
                );
                input.wacc = wacc;
                input.growth_rate_yr1_to_5 = growth;
                input.terminal_growth_rate = term;
                calculate_dcf(&input).ok()
            });

            let _ = tx.send(SymbolLoadMsg::FundamentalStage {
                symbol: norm,
                statements: Box::new(statements),
                dcf: Box::new(dcf),
                error: fund_err,
            });
        });

        cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.recv().await {
                let res = this.update(cx, |ws, cx| match msg {
                    SymbolLoadMsg::MarketStage {
                        symbol,
                        quote,
                        profile,
                        candles,
                        indicators,
                        error,
                    } => {
                        let norm = Self::normalize_symbol(&symbol);
                        if let Some(q) = *quote {
                            ws.quotes.insert(norm.clone(), q);
                        }
                        if let Some(p) = *profile {
                            ws.profiles.insert(Self::normalize_symbol(&p.symbol), p);
                        }
                        let is_mock = ws.services.finance.is_mock_mode();
                        let need_intraday = {
                            let st = ws.symbol_state_mut(&norm);
                            st.candles = candles;
                            st.indicators = *indicators;
                            st.is_loading_market = false;
                            st.market_error = error;
                            if !st.candles.is_empty() && !is_mock {
                                st.last_realtime_sync_at =
                                    Some(chrono::Local::now().format("%H:%M:%S").to_string());
                            }
                            st.chart_period.is_intraday() && st.intraday_candles.is_empty()
                        };
                        if norm == ws.active_symbol {
                            ws.sync_theme_for_active_symbol(cx);
                        }
                        ws.refresh_market_cache_stats(cx);
                        if need_intraday {
                            ws.load_intraday_data(norm.clone(), false, cx);
                        }
                        ws.mark_symbol_market_dirty(&norm);
                        cx.notify();
                    }
                    SymbolLoadMsg::FundamentalStage {
                        symbol,
                        statements,
                        dcf,
                        error,
                    } => {
                        let norm = Self::normalize_symbol(&symbol);
                        let st = ws.symbol_state_mut(&norm);
                        st.statements = *statements;
                        st.dcf_result = *dcf;
                        st.is_loading_fundamentals = false;
                        st.fundamentals_error = error;
                        ws.mark_symbol_fundamentals_dirty(&norm);
                        cx.notify();
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn recalculate_dcf_for(&mut self, symbol: &str, cx: &mut Context<Self>) {
        let norm = Self::normalize_symbol(symbol);
        let quote = self.quotes.get(&norm).cloned();
        let updated = if let Some(st) = self.symbol_states.get_mut(&norm)
            && let Some(s) = &st.statements
        {
            let mut input = default_dcf_input_from_fundamentals(
                &norm,
                quote.as_ref(),
                s.income_statements.first(),
                s.balance_sheets.first(),
                s.cash_flows.first(),
            );
            input.wacc = st.wacc_pct / 100.0;
            input.growth_rate_yr1_to_5 = st.growth_pct / 100.0;
            input.terminal_growth_rate = st.terminal_pct / 100.0;
            st.dcf_result = calculate_dcf(&input).ok();
            true
        } else {
            false
        };
        if updated {
            self.mark_symbol_fundamentals_dirty(&norm);
            cx.notify();
        }
    }

    pub(crate) fn compare_active_peers_for(&mut self, symbol: &str, cx: &mut Context<Self>) {
        let norm = Self::normalize_symbol(symbol);
        self.is_loading_peers = true;
        self.mark_peers_dirty();
        cx.notify();
        let services = Arc::clone(&self.services);
        let mut symbols: Vec<String> = self
            .watchlist
            .iter()
            .map(|w| Self::normalize_symbol(&w.symbol))
            .take(5)
            .collect();
        if !norm.is_empty() && !symbols.contains(&norm) {
            symbols.insert(0, norm);
        }
        let (tx, rx) = oneshot::channel();

        self.services.runtime.spawn(async move {
            let mut rows = Vec::new();
            for raw in symbols {
                let sym = Symbol::new(&raw);
                let cancel = CancellationToken::new();
                let q = services.finance.quote(&sym, cancel.clone()).await.ok();
                let p = services
                    .finance
                    .company_profile(&sym, cancel.clone())
                    .await
                    .ok();
                let s = services
                    .finance
                    .financial_statements(
                        StatementRequest {
                            symbol: sym,
                            period: StatementPeriod::Annual,
                            limit: 2,
                        },
                        cancel,
                    )
                    .await
                    .ok();
                let (inc, cf, km) = match &s {
                    Some(st) => (
                        st.income_statements.as_slice(),
                        st.cash_flows.as_slice(),
                        st.key_metrics.as_slice(),
                    ),
                    None => (&[][..], &[][..], &[][..]),
                };
                rows.push(build_peer_comparison_row(
                    p.as_ref(),
                    q.as_ref(),
                    inc,
                    cf,
                    km,
                ));
            }
            let _ = tx.send(rows);
        });

        cx.spawn(async move |this, cx| {
            if let Ok(rows) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.peers = rows;
                    ws.is_loading_peers = false;
                    ws.mark_peers_dirty();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn load_recent_artifacts(&self, cx: &mut Context<Self>) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let result = services.load_report_bundles().await;
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            if let Ok((bundles, ungrouped, raw)) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.report_bundles = bundles;
                    ws.ungrouped_artifacts = ungrouped;
                    ws.recent_artifacts = raw;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn load_workspace_files(&self, cx: &mut Context<Self>) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let list = services.list_workspace_files().await;
            let _ = tx.send(list);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(list) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.workspace_files = list;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn prompt_import_workspace_files(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("选择要导入的研究资料文件".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && !paths.is_empty()
            {
                let _ = this.update(cx, |ws, cx| {
                    ws.import_local_paths(paths, cx);
                });
            }
        })
        .detach();
    }

    fn import_local_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services.import_workspace_files(paths).await;
            let files = services.list_workspace_files().await;
            let _ = tx.send((res, files));
        });
        cx.spawn(async move |this, cx| {
            if let Ok((res, files)) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.workspace_files = files;
                    let mut lines = Vec::new();
                    if !res.imported.is_empty() {
                        lines.push(format!(
                            "已导入 {} 份本地研究资料，智能体与 Python 沙箱现已可读取:",
                            res.imported.len()
                        ));
                        for f in &res.imported {
                            lines.push(format!(
                                "- [{}] {} ({}): {}",
                                f.id,
                                f.name,
                                format_compact_bytes(f.size_bytes),
                                f.summary
                            ));
                        }
                    }
                    if !res.skipped.is_empty() {
                        lines.push(format!("已跳过 {} 项不可导入文件:", res.skipped.len()));
                        for (name, reason) in &res.skipped {
                            lines.push(format!("- {name}: {reason}"));
                        }
                    }
                    if !lines.is_empty() {
                        ws.agent_entries.push(ChatEntry::System {
                            text: lines.join("\n"),
                        });
                        ws.show_agent_panel = true;
                        ws.pin_agent_scroll_if_following();
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn remove_workspace_file(&mut self, file_id: String, cx: &mut Context<Self>) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services.remove_workspace_file(&file_id).await;
            let files = services.list_workspace_files().await;
            let _ = tx.send((res, files));
        });
        cx.spawn(async move |this, cx| {
            if let Ok((_res, files)) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.workspace_files = files;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn mark_symbol_market_dirty(&mut self, sym: &str) {
        let st = self.symbol_state_mut(sym);
        st.market_rev = st.market_rev.wrapping_add(1);
    }

    pub(crate) fn mark_symbol_fundamentals_dirty(&mut self, sym: &str) {
        let st = self.symbol_state_mut(sym);
        st.fundamentals_rev = st.fundamentals_rev.wrapping_add(1);
    }

    fn mark_peers_dirty(&mut self) {
        self.peers_rev = self.peers_rev.wrapping_add(1);
    }

    pub(crate) fn mark_settings_dirty(&mut self) {
        self.settings_rev = self.settings_rev.wrapping_add(1);
    }

    pub(crate) fn view_sync_rev(&self, key: &TabKey) -> u64 {
        match key {
            TabKey::Stock(sym) => self
                .symbol_state(sym)
                .map(|st| {
                    st.market_rev
                        .wrapping_add(st.fundamentals_rev)
                        .wrapping_add(self.peers_rev)
                })
                .unwrap_or(self.peers_rev),
            TabKey::Settings => self.settings_rev,
            TabKey::Artifact(_) => 0,
        }
    }

    pub(crate) fn set_chart_period_for(
        &mut self,
        symbol: &str,
        period: ChartPeriod,
        cx: &mut Context<Self>,
    ) {
        let norm = Self::normalize_symbol(symbol);
        let need_intraday = {
            let st = self.symbol_state_mut(&norm);
            st.chart_period = period;
            period.is_intraday() && st.intraday_candles.is_empty()
        };
        if need_intraday {
            self.load_intraday_data(norm.clone(), false, cx);
        }
        self.mark_symbol_market_dirty(&norm);
        cx.notify();
    }

    pub(crate) fn toggle_sma_for(&mut self, symbol: &str, which: u8, cx: &mut Context<Self>) {
        let norm = Self::normalize_symbol(symbol);
        {
            let st = self.symbol_state_mut(&norm);
            match which {
                5 => st.show_sma5 = !st.show_sma5,
                20 => st.show_sma20 = !st.show_sma20,
                50 => st.show_sma50 = !st.show_sma50,
                _ => return,
            }
        }
        self.mark_symbol_market_dirty(&norm);
        cx.notify();
    }

    fn is_chart_visible(&self) -> bool {
        self.visible_panel_keys
            .keys()
            .any(|k| matches!(k, TabKey::Stock(_)))
    }

    fn ensure_symbol_loaded(&mut self, sym: &str, cx: &mut Context<Self>) {
        let norm = Self::normalize_symbol(sym);
        if norm.is_empty() {
            return;
        }
        let needs_load = match self.symbol_states.get(&norm) {
            None => true,
            Some(st) => {
                !st.is_loading_market
                    && !st.is_loading_fundamentals
                    && st.candles.is_empty()
                    && st.statements.is_none()
                    && st.market_error.is_none()
            }
        };
        if needs_load {
            self.load_symbol_data(norm, cx);
        }
    }

    pub(crate) fn on_panel_active_changed(
        &mut self,
        key: &TabKey,
        panel_id: PanelId,
        active: bool,
        cx: &mut Context<Self>,
    ) {
        if active {
            self.visible_panel_keys.insert(key.clone(), panel_id);
            if let TabKey::Stock(sym) = key {
                let norm = Self::normalize_symbol(sym);
                if !norm.is_empty() {
                    let changed = self.active_symbol != norm;
                    if changed {
                        self.active_symbol = norm.clone();
                        self.sync_theme_for_active_symbol(cx);
                    }
                    self.ensure_symbol_loaded(&norm, cx);
                }
            }
        } else if self.visible_panel_keys.get(key) == Some(&panel_id) {
            self.visible_panel_keys.remove(key);
        }
        cx.notify();
    }

    pub(crate) fn on_panel_removed(
        &mut self,
        key: &TabKey,
        panel_id: PanelId,
        cx: &mut Context<Self>,
    ) {
        let matches_open = self
            .open_panels
            .get(key)
            .is_some_and(|e| PanelId::from(e.entity_id()) == panel_id);
        if matches_open {
            self.open_panels.remove(key);
        }
        if self.visible_panel_keys.get(key) == Some(&panel_id) {
            self.visible_panel_keys.remove(key);
        }
        if let TabKey::Stock(removed_sym) = key
            && Self::normalize_symbol(removed_sym) == self.active_symbol
            && let Some(next_sym) = self.visible_panel_keys.keys().find_map(|k| match k {
                TabKey::Stock(s) => Some(s.clone()),
                _ => None,
            })
        {
            self.active_symbol = next_sym;
            self.sync_theme_for_active_symbol(cx);
        }
        cx.notify();
    }

    fn ensure_panel_entity(
        &mut self,
        key: TabKey,
        title_hint: Option<String>,
        cx: &mut Context<Self>,
    ) -> Entity<WorkspaceTabPanel> {
        if let Some(existing) = self.open_panels.get(&key) {
            return existing.clone();
        }
        let hint = title_hint.or_else(|| {
            if let TabKey::Artifact(aid) = &key {
                self.recent_artifacts
                    .iter()
                    .find(|a| &a.id == aid)
                    .map(|a| a.title.clone())
            } else {
                None
            }
        });
        let services = matches!(key, TabKey::Artifact(_)).then(|| Arc::clone(&self.services));
        let ws_entity = cx.entity().clone();
        let key_clone = key.clone();
        let sym = key
            .symbol()
            .map(str::to_string)
            .unwrap_or_else(|| self.active_symbol.clone());
        let panel =
            cx.new(|cx| WorkspaceTabPanel::new(key_clone, &sym, hint, &ws_entity, services, cx));
        self.open_panels.insert(key, panel.clone());
        panel
    }

    pub(crate) fn open_or_focus_tab(
        &mut self,
        key: TabKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_layout_popover = false;
        let panel = self.ensure_panel_entity(key.clone(), None, cx);
        let panel_id = PanelId::from(panel.entity_id());
        let already_in_dock = self.center_dock.read(cx).panel(panel_id).is_some();
        self.center_dock.update(cx, |area, cx| {
            if already_in_dock {
                area.select_panel(panel_id, window, cx);
            } else {
                area.add_panel(panel, DockPlacement::Center, None, window, cx);
            }
        });
        self.visible_panel_keys.insert(key, panel_id);
        cx.notify();
    }

    pub(crate) fn open_artifact(
        &mut self,
        artifact_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_report_with_supporting(artifact_id, None, window, cx);
    }

    pub(crate) fn open_report_with_supporting(
        &mut self,
        report_id: String,
        supporting_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = TabKey::Artifact(report_id);
        self.open_or_focus_tab(key.clone(), window, cx);
        if let Some(panel) = self.open_panels.get(&key).cloned() {
            panel.update(cx, |p, cx| {
                p.select_supporting_artifact(supporting_id, cx);
            });
        }
    }

    pub(crate) fn open_settings(
        &mut self,
        category: Option<SettingsCategory>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(cat) = category {
            self.settings_category = cat;
            self.mark_settings_dirty();
        }
        self.open_or_focus_tab(TabKey::Settings, window, cx);
    }

    pub(crate) fn open_stock_tab(
        &mut self,
        sym: String,
        sub_tab: Option<StockSubTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let norm = Self::normalize_symbol(&sym);
        if norm.is_empty() {
            return;
        }
        self.active_symbol = norm.clone();
        self.sync_theme_for_active_symbol(cx);
        self.ensure_symbol_loaded(&norm, cx);

        let key = TabKey::Stock(norm);
        self.open_or_focus_tab(key.clone(), window, cx);
        if let Some(sub) = sub_tab
            && let Some(panel) = self.open_panels.get(&key).cloned()
        {
            panel.update(cx, |p, cx| {
                p.set_stock_sub_tab(sub, cx);
            });
        }
    }

    pub(crate) fn jump_to_evidence_source(
        &mut self,
        symbol: String,
        endpoint: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target_sym = {
            let norm = Self::normalize_symbol(&symbol);
            if norm.is_empty() {
                self.active_symbol.clone()
            } else {
                norm
            }
        };

        let ep = endpoint.to_ascii_lowercase();
        if ep.contains("income")
            || ep.contains("balance")
            || ep.contains("cash")
            || ep.contains("metric")
            || ep.contains("ratio")
            || ep.contains("growth")
        {
            let sub = if ep.contains("balance") {
                financials_view::StatementSubTab::Balance
            } else if ep.contains("cash") {
                financials_view::StatementSubTab::CashFlow
            } else if ep.contains("metric") {
                financials_view::StatementSubTab::Metrics
            } else if ep.contains("ratio") {
                financials_view::StatementSubTab::Ratios
            } else {
                financials_view::StatementSubTab::Income
            };
            let key = TabKey::Stock(target_sym.clone());
            self.open_stock_tab(target_sym, Some(StockSubTab::Financials), window, cx);
            if let Some(panel) = self.open_panels.get(&key).cloned() {
                panel.update(cx, |p, cx| {
                    p.set_financials_sub_tab(sub, cx);
                });
            }
        } else if ep.contains("dcf") || ep.contains("valuation") {
            self.open_stock_tab(target_sym, Some(StockSubTab::Valuation), window, cx);
        } else {
            self.open_stock_tab(target_sym, Some(StockSubTab::Chart), window, cx);
        }
    }

    fn collect_open_panels_sorted(&self) -> OpenPanelsPartition {
        let mut stocks: Vec<(String, TabKey, Entity<WorkspaceTabPanel>)> = Vec::new();
        let mut arts: Vec<(String, TabKey, Entity<WorkspaceTabPanel>)> = Vec::new();
        let mut settings: Option<(TabKey, Entity<WorkspaceTabPanel>)> = None;
        for (k, v) in &self.open_panels {
            match k {
                TabKey::Stock(sym) => stocks.push((sym.clone(), k.clone(), v.clone())),
                TabKey::Artifact(id) => arts.push((id.clone(), k.clone(), v.clone())),
                TabKey::Settings => settings = Some((k.clone(), v.clone())),
            }
        }
        stocks.sort_by(|a, b| a.0.cmp(&b.0));
        arts.sort_by(|a, b| a.0.cmp(&b.0));
        (
            stocks.into_iter().map(|(_, k, v)| (k, v)).collect(),
            arts.into_iter().map(|(_, k, v)| (k, v)).collect(),
            settings,
        )
    }

    fn reset_center_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_layout_popover = false;
        let active_key = TabKey::Stock(self.active_symbol.clone());
        let active_panel = self.ensure_panel_entity(active_key.clone(), None, cx);
        let (stocks, arts, settings) = self.collect_open_panels_sorted();

        let active_id = PanelId::from(active_panel.entity_id());
        let mut tabs = DockLayout::tabs().panel(active_panel).active_index(0);
        for (k, panel) in stocks {
            if k != active_key {
                tabs = tabs.panel(panel);
            }
        }
        for (_, art_panel) in arts {
            tabs = tabs.panel(art_panel);
        }
        if let Some((_, settings_panel)) = settings {
            tabs = tabs.panel(settings_panel);
        }
        self.center_dock.update(cx, |area, cx| {
            area.set_center(tabs, window, cx);
        });
        self.visible_panel_keys.clear();
        self.visible_panel_keys.insert(active_key, active_id);
        cx.notify();
    }

    fn apply_split_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_layout_popover = false;
        let active_key = TabKey::Stock(self.active_symbol.clone());
        let active_panel = self.ensure_panel_entity(active_key.clone(), None, cx);
        let (stocks, arts, settings) = self.collect_open_panels_sorted();

        let mut right_items: Vec<(TabKey, Entity<WorkspaceTabPanel>)> = Vec::new();
        for (k, p) in stocks {
            if k != active_key {
                right_items.push((k, p));
            }
        }
        right_items.extend(arts);
        if let Some(s) = settings {
            right_items.push(s);
        }

        // 若当前仅打开 1 个大 Tab，自动再打开另一只自选股或最新一份报告用于双栏对比
        if right_items.is_empty() {
            if let Some(other_sym) = self
                .watchlist
                .iter()
                .map(|w| Self::normalize_symbol(&w.symbol))
                .find(|s| s != &self.active_symbol)
            {
                self.ensure_symbol_loaded(&other_sym, cx);
                let other_key = TabKey::Stock(other_sym);
                let other_panel = self.ensure_panel_entity(other_key.clone(), None, cx);
                right_items.push((other_key, other_panel));
            } else if let Some(first_bundle) = self.report_bundles.first() {
                let art_key = TabKey::Artifact(first_bundle.primary.id.clone());
                let art_panel = self.ensure_panel_entity(
                    art_key.clone(),
                    Some(first_bundle.primary.title.clone()),
                    cx,
                );
                right_items.push((art_key, art_panel));
            }
        }

        if right_items.is_empty() {
            self.reset_center_layout(window, cx);
            return;
        }

        let left_id = PanelId::from(active_panel.entity_id());
        let (right_first_key, right_first_panel) = &right_items[0];
        let right_first_key = right_first_key.clone();
        let right_first_id = PanelId::from(right_first_panel.entity_id());

        let left = DockLayout::tabs().panel(active_panel).active_index(0);
        let mut right = DockLayout::tabs();
        for (_, p) in right_items {
            right = right.panel(p);
        }
        right = right.active_index(0);

        let split = DockLayout::h_split().child(left, None).child(right, None);
        self.center_dock.update(cx, |area, cx| {
            area.set_center(split, window, cx);
        });
        self.visible_panel_keys.clear();
        self.visible_panel_keys.insert(active_key, left_id);
        self.visible_panel_keys
            .insert(right_first_key, right_first_id);
        cx.notify();
    }

    fn add_watchlist_symbol(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.watchlist_add_input.read(cx).value().to_string();
        let sym = raw.trim().to_uppercase();
        if sym.is_empty() {
            return;
        }
        self.watchlist_add_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.select_symbol(sym.clone(), window, cx);

        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services.add_to_watchlist(&sym).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(())) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.load_watchlist_and_quotes(cx);
                });
            }
        })
        .detach();
    }

    fn remove_watchlist_symbol(&mut self, sym: String, cx: &mut Context<Self>) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services.remove_from_watchlist(&sym).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(())) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.load_watchlist_and_quotes(cx);
                });
            }
        })
        .detach();
    }

    fn add_watchlist_batch(
        &mut self,
        syms: Vec<String>,
        select_first: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if syms.is_empty() {
            return;
        }
        if select_first && let Some(first) = syms.first() {
            self.select_symbol(first.clone(), window, cx);
        }
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            for s in &syms {
                let _ = services.add_to_watchlist(s).await;
            }
            let _ = tx.send(());
        });
        cx.spawn(async move |this, cx| {
            if rx.await.is_ok() {
                let _ = this.update(cx, |ws, cx| {
                    ws.load_watchlist_and_quotes(cx);
                });
            }
        })
        .detach();
    }

    pub(crate) fn profile_for(&self, sym: &str) -> Option<&CompanyProfile> {
        let norm = Self::normalize_symbol(sym);
        self.profiles.get(&norm)
    }

    pub(crate) fn current_profile(&self) -> Option<&CompanyProfile> {
        self.profile_for(&self.active_symbol)
    }

    pub(crate) fn market_region_for(&self, sym: &str) -> MarketRegion {
        let norm = Self::normalize_symbol(sym);
        let profile = self.profiles.get(&norm);
        let quote = self.quotes.get(&norm);
        let watchlist_ex = self
            .watchlist
            .iter()
            .find(|w| w.symbol.eq_ignore_ascii_case(&norm))
            .and_then(|w| w.exchange.as_deref());
        let exchange = profile
            .and_then(|p| p.exchange.as_deref())
            .or_else(|| quote.and_then(|q| q.exchange.as_deref()))
            .or(watchlist_ex);
        let currency = profile
            .map(|p| p.currency.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| quote.map(|q| q.currency.as_str()).filter(|s| !s.is_empty()));
        MarketRegion::detect(&norm, exchange, currency)
    }

    pub(crate) fn active_market_region(&self) -> MarketRegion {
        self.market_region_for(&self.active_symbol)
    }

    pub(crate) fn currency_symbol_for(&self, sym: &str) -> &'static str {
        let norm = Self::normalize_symbol(sym);
        if let Some(cur) = self
            .profiles
            .get(&norm)
            .map(|p| p.currency.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.quotes
                    .get(&norm)
                    .map(|q| q.currency.as_str())
                    .filter(|s| !s.is_empty())
            })
        {
            return currency_symbol(cur);
        }
        self.market_region_for(&norm).default_currency_symbol()
    }

    pub(crate) fn sidebar_occupied_width(&self) -> f32 {
        let left = if self.show_left_sidebar {
            self.left_sidebar_width + 5.0
        } else {
            0.0
        };
        let right = if self.show_agent_panel {
            self.right_sidebar_width + 5.0
        } else {
            0.0
        };
        left + right
    }

    fn sync_theme_for_active_symbol(&self, cx: &mut Context<Self>) {
        theme::apply_market_region(self.active_market_region(), cx);
    }

    fn switch_active_symbol(&mut self, sym: String, cx: &mut Context<Self>) {
        let norm = Self::normalize_symbol(&sym);
        if norm.is_empty() {
            return;
        }
        if self.active_symbol != norm {
            self.active_symbol = norm.clone();
            self.sync_theme_for_active_symbol(cx);
        }
        self.ensure_symbol_loaded(&norm, cx);
        let need_intraday = self
            .symbol_state(&norm)
            .is_some_and(|st| st.chart_period.is_intraday() && st.intraday_candles.is_empty());
        if need_intraday {
            self.load_intraday_data(norm, false, cx);
        }
    }

    fn select_symbol(&mut self, sym: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_stock_tab(sym, None, window, cx);
    }

    fn clear_agent_chat(&mut self, cx: &mut Context<Self>) {
        if self.agent_running {
            self.cancel_agent_run(cx);
        }
        let _ = self.services.release_session_kernel(
            &self.active_conversation_id,
            "用户清空并开启了新研究对话，旧会话 Python 内核已释放",
        );
        self.services
            .clear_conversation_outputs(&self.active_conversation_id);
        self.active_conversation_id = format!("conv-{}", Uuid::new_v4().simple());
        self.active_session_id = None;
        self.show_history_drawer = false;
        self.show_model_picker = false;
        self.show_usage_popover = false;
        self.kernel_snapshot = self.services.kernel_snapshot(&self.active_conversation_id);
        self.show_kernel_popover = false;
        self.agent_entries.clear();
        self.agent_plan = None;
        self.agent_plan_expanded = false;
        self.last_agent_prompt = None;
        self.selected_skill = None;
        self.pending_approvals.clear();
        self.agent_usage = TokenUsage::default();
        self.thinking_scroll_handles.clear();
        self.agent_stage.reset();
        self.force_scroll_agent_to_bottom();
        cx.notify();
    }

    fn pin_agent_scroll_if_following(&self) {
        if self.agent_auto_scroll.is_following() {
            self.agent_scroll_handle.scroll_to_bottom();
        }
    }

    fn force_scroll_agent_to_bottom(&mut self) {
        self.agent_auto_scroll.force_follow();
        self.agent_scroll_handle.scroll_to_bottom();
    }

    fn send_agent_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.agent_running {
            return;
        }
        let prompt = self.agent_prompt_input.read(cx).value().to_string();
        let trimmed = prompt.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.agent_prompt_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.trigger_agent_prompt(trimmed, None, cx);
    }

    pub(crate) fn trigger_agent_prompt(
        &mut self,
        prompt: String,
        skill_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.agent_running {
            return;
        }
        let trimmed = prompt.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        if let Some(sk) = skill_override {
            self.selected_skill = Some(sk);
        }
        if !self.agent_view_mode && !self.show_agent_panel {
            self.show_agent_panel = true;
            self.right_sidebar_anim_seq = self.right_sidebar_anim_seq.wrapping_add(1).max(1);
        }
        let history_messages: Vec<(String, String)> = self
            .agent_entries
            .iter()
            .filter_map(|entry| match entry {
                ChatEntry::User { text } => Some(("user".to_string(), text.clone())),
                ChatEntry::System { text } => Some(("system".to_string(), text.clone())),
                ChatEntry::AssistantTurn(turn) => {
                    let joined = turn
                        .segments
                        .iter()
                        .filter_map(|seg| match seg {
                            TimelineSegment::Text { text, .. } if !text.trim().is_empty() => {
                                Some(text.trim())
                            }
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    if joined.is_empty() {
                        None
                    } else {
                        Some(("assistant".to_string(), joined))
                    }
                }
            })
            .collect();
        self.agent_entries.push(ChatEntry::User {
            text: trimmed.clone(),
        });
        let turn_id = self.agent_next_turn_id;
        self.agent_next_turn_id += 1;
        self.agent_entries
            .push(ChatEntry::AssistantTurn(AssistantTurnState {
                turn_id,
                is_running: true,
                segments: Vec::new(),
                artifacts: Vec::new(),
                error: None,
                error_code: None,
                error_retryable: false,
                cancelled: false,
            }));
        self.agent_running = true;
        self.agent_plan = None;
        self.agent_plan_expanded = false;
        self.pending_approvals.clear();
        self.agent_stage.on_new_turn(turn_id, &trimmed);
        self.force_scroll_agent_to_bottom();

        let cancel = CancellationToken::new();
        self.agent_cancel = Some(cancel.clone());

        let services = Arc::clone(&self.services);
        let conversation_id = self.active_conversation_id.clone();
        let include_ctx = if self.agent_view_mode {
            self.agent_view_include_stock_context
        } else {
            self.include_active_context
        };
        let active_sym = if include_ctx {
            Some(self.active_symbol.clone())
        } else {
            None
        };
        let active_skill = self.selected_skill.take();
        self.last_agent_prompt = Some((trimmed.clone(), active_skill.clone()));
        let (evt_tx, mut evt_rx) = mpsc::unbounded_channel::<AgentEvent>();
        let (done_tx, done_rx) = oneshot::channel();

        let is_first_turn = history_messages.is_empty();
        let prompt_for_title = trimmed.clone();
        let sym_for_title = active_sym.clone();
        let budget = self.agent_budget.clone();
        self.services.runtime.spawn(async move {
            let res = services
                .run_agent_task(
                    conversation_id,
                    trimmed,
                    history_messages,
                    active_sym,
                    active_skill,
                    budget,
                    evt_tx,
                    cancel,
                )
                .await;
            let _ = done_tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            while let Some(evt) = evt_rx.recv().await {
                let res = this.update(cx, |ws, cx| {
                    ws.apply_agent_event(evt, cx);
                });
                if res.is_err() {
                    break;
                }
            }
            let outcome_res = match done_rx.await {
                Ok(res) => res,
                Err(_) => Err("后台研究任务异常中断或提前终止".to_string()),
            };
            let _ = this.update(cx, |ws, cx| {
                ws.agent_running = false;
                ws.agent_stage.is_running = false;
                ws.agent_cancel = None;
                if let Some(turn) = ws.active_assistant_turn_mut() {
                    turn.is_running = false;
                    Self::finalize_turn_segments(turn);
                }
                match outcome_res {
                    Ok(outcome) => {
                        ws.active_session_id = Some(outcome.session_id.clone());
                        if is_first_turn {
                            ws.spawn_auto_title_session(
                                outcome.session_id,
                                prompt_for_title,
                                sym_for_title,
                                cx,
                            );
                        }
                    }
                    Err(err) => {
                        if let Some(plan) = &mut ws.agent_plan {
                            for step in &mut plan.steps {
                                if matches!(step.status, PlanStepStatus::InProgress) {
                                    step.status = PlanStepStatus::Failed;
                                }
                            }
                        }
                        if let Some(turn) = ws.active_assistant_turn_mut()
                            && turn.error.is_none()
                            && !turn.cancelled
                        {
                            turn.error = Some(err.to_string());
                            turn.error_code = None;
                            turn.error_retryable = false;
                        }
                    }
                }
                ws.load_recent_artifacts(cx);
                ws.load_recent_sessions(cx);
                ws.kernel_snapshot = ws.services.kernel_snapshot(&ws.active_conversation_id);
                ws.pin_agent_scroll_if_following();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn spawn_auto_title_session(
        &self,
        session_id: String,
        prompt: String,
        symbol: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let title = services
                .auto_title_session(&session_id, &prompt, symbol.as_deref())
                .await;
            let _ = tx.send(title);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Some(_)) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.load_recent_sessions(cx);
                });
            }
        })
        .detach();
    }

    fn load_recent_sessions(&self, cx: &mut Context<Self>) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let list = services.load_recent_sessions(20).await;
            let _ = tx.send(list);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(list) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.recent_sessions = list;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn restore_history_session(&mut self, session_id: String, cx: &mut Context<Self>) {
        if self.agent_running {
            return;
        }
        let Some(session) = self
            .recent_sessions
            .iter()
            .find(|s| s.id == session_id)
            .cloned()
        else {
            return;
        };
        let services = Arc::clone(&self.services);
        let sid = session_id.clone();
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let events = services.load_session_events(&sid).await;
            let _ = tx.send(events);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(events) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.agent_entries = replay_session_events_to_entries(&session, &events);
                    ws.thinking_scroll_handles.clear();
                    ws.active_session_id = Some(session.id.clone());
                    ws.show_history_drawer = false;
                    ws.agent_plan = None;
                    ws.last_agent_prompt = ws.agent_entries.iter().rev().find_map(|entry| {
                        if let ChatEntry::User { text } = entry {
                            Some((text.clone(), None))
                        } else {
                            None
                        }
                    });
                    let replayed_usage = events.iter().rev().find_map(|row| {
                        let evt = serde_json::from_str::<AgentEvent>(&row.payload_json).ok()?;
                        match evt {
                            AgentEvent::UsageUpdated(u) => Some(u),
                            _ => None,
                        }
                    });
                    ws.agent_usage = replayed_usage.unwrap_or(TokenUsage {
                        input_tokens: 0,
                        output_tokens: 0,
                        cached_input_tokens: 0,
                        cache_creation_input_tokens: 0,
                        total_tokens: session.tokens_used.max(0) as u64,
                        tool_calls_used: session.tool_calls_used.max(0) as u32,
                    });
                    if !ws.agent_view_mode
                        && let Some(sym) = session.symbol.clone()
                    {
                        ws.switch_active_symbol(sym, cx);
                    }
                    ws.agent_stage.replay_session_events(&session, &events);
                    ws.scroll_stepper_to_active();
                    if let Some(aid) = ws.agent_stage.active_artifact_id().map(str::to_string) {
                        let hint = ws.lookup_artifact_title_hint(&aid);
                        ws.load_stage_artifact(aid, hint, false, cx);
                    }
                    ws.force_scroll_agent_to_bottom();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn load_cached_watchlist_notes(&self, cx: &mut Context<Self>) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let notes = services.load_cached_watchlist_notes().await;
            let _ = tx.send(notes);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(notes) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.watchlist_notes = notes;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn run_watchlist_fast_scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.watchlist_scanning {
            return;
        }
        self.watchlist_scanning = true;
        cx.notify();

        let services = Arc::clone(&self.services);
        let win_handle = window.window_handle();
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services.run_watchlist_fast_scan().await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |ws, cx| {
                        ws.watchlist_scanning = false;
                        match res {
                            Ok((notes, artifact_id)) => {
                                for n in notes {
                                    ws.watchlist_notes.insert(n.symbol.clone(), n);
                                }
                                ws.load_recent_artifacts(cx);
                                ws.open_artifact(artifact_id, window, cx);
                            }
                            Err(err) => {
                                ws.agent_entries.push(ChatEntry::System {
                                    text: format!("自选股快速巡检失败: {err}"),
                                });
                            }
                        }
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    fn alloc_seg_id(&mut self) -> usize {
        let id = self.agent_next_seg_id;
        self.agent_next_seg_id += 1;
        id
    }

    fn active_assistant_turn_mut(&mut self) -> Option<&mut AssistantTurnState> {
        self.agent_entries.iter_mut().rev().find_map(|entry| {
            if let ChatEntry::AssistantTurn(turn) = entry {
                Some(turn)
            } else {
                None
            }
        })
    }

    fn collapse_unfinished_thinking(turn: &mut AssistantTurnState) {
        for seg in &mut turn.segments {
            if let TimelineSegment::Thinking {
                collapsed,
                finished,
                ..
            } = seg
                && !*finished
            {
                *finished = true;
                *collapsed = true;
            }
        }
    }

    fn collapse_finished_tool_groups(turn: &mut AssistantTurnState) {
        for seg in &mut turn.segments {
            if let TimelineSegment::ToolGroup {
                calls, expanded, ..
            } = seg
                && calls.iter().all(|c| c.succeeded.is_some())
            {
                *expanded = false;
            }
        }
    }

    fn apply_reasoning_delta_to_turn(
        turn: &mut AssistantTurnState,
        seg_id: usize,
        delta: String,
    ) -> (usize, usize) {
        Self::drop_trailing_status(turn);
        Self::collapse_finished_tool_groups(turn);
        for seg in &mut turn.segments {
            if let TimelineSegment::Text { streaming, .. } = seg {
                *streaming = false;
            }
        }
        let active_seg_id = if let Some(TimelineSegment::Thinking {
            id,
            text,
            finished: false,
            ..
        }) = turn.segments.last_mut()
        {
            text.push_str(&delta);
            *id
        } else {
            turn.segments.push(TimelineSegment::Thinking {
                id: seg_id,
                text: delta,
                collapsed: false,
                finished: false,
            });
            seg_id
        };
        (turn.turn_id, active_seg_id)
    }

    fn apply_text_delta_to_turn(turn: &mut AssistantTurnState, seg_id: usize, delta: String) {
        Self::drop_trailing_status(turn);
        Self::collapse_unfinished_thinking(turn);
        Self::collapse_finished_tool_groups(turn);
        if let Some(TimelineSegment::Text {
            text,
            streaming: true,
            ..
        }) = turn.segments.last_mut()
        {
            text.push_str(&delta);
        } else {
            turn.segments.push(TimelineSegment::Text {
                id: seg_id,
                text: delta,
                streaming: true,
            });
        }
    }

    fn apply_tool_call_started_to_turn(
        turn: &mut AssistantTurnState,
        seg_id: usize,
        card: ToolCardItem,
    ) {
        Self::drop_trailing_status(turn);
        Self::collapse_unfinished_thinking(turn);
        Self::collapse_finished_tool_groups(turn);
        for seg in &mut turn.segments {
            if let TimelineSegment::Text { streaming, .. } = seg {
                *streaming = false;
            }
        }
        if let Some(TimelineSegment::ToolGroup {
            calls, expanded, ..
        }) = turn.segments.last_mut()
        {
            calls.push(card);
            *expanded = true;
        } else {
            turn.segments.push(TimelineSegment::ToolGroup {
                id: seg_id,
                calls: vec![card],
                expanded: true,
            });
        }
    }

    fn apply_tool_call_completed_to_turn(
        turn: &mut AssistantTurnState,
        call_id: &str,
        succeeded: bool,
        summary: String,
        duration_ms: u64,
    ) {
        let mut summary_opt = Some(summary);
        for seg in turn.segments.iter_mut().rev() {
            if let TimelineSegment::ToolGroup {
                calls, expanded, ..
            } = seg
            {
                let mut found = false;
                for card in calls.iter_mut().rev() {
                    if card.call_id == call_id {
                        card.succeeded = Some(succeeded);
                        card.status_text = summary_opt.take().unwrap_or_default();
                        card.duration_ms = Some(duration_ms);
                        found = true;
                        break;
                    }
                }
                if found {
                    if calls.iter().all(|c| c.succeeded.is_some()) {
                        *expanded = false;
                    }
                    break;
                }
            }
        }
    }

    fn finalize_turn_segments(turn: &mut AssistantTurnState) {
        Self::collapse_unfinished_thinking(turn);
        Self::collapse_finished_tool_groups(turn);
        for seg in &mut turn.segments {
            if let TimelineSegment::Text { streaming, .. } = seg {
                *streaming = false;
            }
        }
    }

    fn drop_trailing_status(turn: &mut AssistantTurnState) {
        while matches!(turn.segments.last(), Some(TimelineSegment::Status { .. })) {
            turn.segments.pop();
        }
    }

    fn apply_agent_event(&mut self, evt: AgentEvent, cx: &mut Context<Self>) {
        self.agent_stage.apply_agent_event(&evt);
        match evt {
            AgentEvent::RunStarted { session_id, .. } => {
                self.active_session_id = Some(session_id);
            }
            AgentEvent::PlanUpdated(plan) => {
                self.agent_plan = Some(plan);
            }
            AgentEvent::ReasoningDelta(delta) => {
                if delta.is_empty() {
                    return;
                }
                let seg_id = self.alloc_seg_id();
                let key = self
                    .active_assistant_turn_mut()
                    .map(|turn| Self::apply_reasoning_delta_to_turn(turn, seg_id, delta));
                if let Some(k) = key {
                    let handle = self.thinking_scroll_handles.entry(k).or_default();
                    handle.scroll_to_bottom();
                }
            }
            AgentEvent::TextDelta(delta) => {
                if delta.is_empty() {
                    return;
                }
                let seg_id = self.alloc_seg_id();
                if let Some(turn) = self.active_assistant_turn_mut() {
                    Self::apply_text_delta_to_turn(turn, seg_id, delta);
                }
            }
            AgentEvent::ToolCallStarted(tc) => {
                let seg_id = self.alloc_seg_id();
                let args_preview = format_tool_args_preview(&tc.redacted_args);
                let card = ToolCardItem {
                    call_id: tc.call_id,
                    tool_name: tc.tool_name,
                    args_preview,
                    status_text: "执行中...".to_string(),
                    succeeded: None,
                    duration_ms: None,
                };
                if let Some(turn) = self.active_assistant_turn_mut() {
                    Self::apply_tool_call_started_to_turn(turn, seg_id, card);
                }
            }
            AgentEvent::ToolCallCompleted(tr) => {
                if tr.tool_name == "run_python_analysis" {
                    self.kernel_snapshot =
                        self.services.kernel_snapshot(&self.active_conversation_id);
                }
                if let Some(turn) = self.active_assistant_turn_mut() {
                    Self::apply_tool_call_completed_to_turn(
                        turn,
                        &tr.call_id,
                        tr.succeeded,
                        tr.summary,
                        tr.duration_ms,
                    );
                }
            }
            AgentEvent::ArtifactCreated(art) => {
                let art_id = art.id.clone();
                let art_title = art.title.clone();
                if let Some(turn) = self.active_assistant_turn_mut() {
                    turn.artifacts.push(art);
                }
                self.load_stage_artifact(art_id, art_title, false, cx);
            }
            AgentEvent::ApprovalRequested(req) => {
                self.pending_approvals.push(req);
            }
            AgentEvent::UsageUpdated(u) => {
                self.agent_usage = u;
            }
            AgentEvent::RunCompleted { final_text, .. } => {
                self.pending_approvals.clear();
                self.agent_plan_expanded = false;
                self.kernel_snapshot = self.services.kernel_snapshot(&self.active_conversation_id);
                let seg_id = self.alloc_seg_id();
                if let Some(turn) = self.active_assistant_turn_mut() {
                    Self::drop_trailing_status(turn);
                    turn.is_running = false;
                    Self::finalize_turn_segments(turn);
                    turn.error = None;
                    turn.error_code = None;
                    turn.error_retryable = false;
                    let has_text = turn.segments.iter().any(|s| {
                        matches!(s, TimelineSegment::Text { text, .. } if !text.trim().is_empty())
                    });
                    if !has_text && !final_text.trim().is_empty() {
                        turn.segments.push(TimelineSegment::Text {
                            id: seg_id,
                            text: final_text,
                            streaming: false,
                        });
                    }
                }
            }
            AgentEvent::StatusNotice(notice) => {
                if let Some(turn) = self.active_assistant_turn_mut() {
                    if let Some(TimelineSegment::Status {
                        stage,
                        message,
                        retry_attempt,
                        retry_max_attempts,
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
            }
            AgentEvent::RunFailed {
                error,
                error_code,
                retryable,
                ..
            } => {
                self.pending_approvals.clear();
                self.kernel_snapshot = self.services.kernel_snapshot(&self.active_conversation_id);
                if let Some(plan) = &mut self.agent_plan {
                    for step in &mut plan.steps {
                        if matches!(step.status, PlanStepStatus::InProgress) {
                            step.status = PlanStepStatus::Failed;
                        }
                    }
                }
                if let Some(turn) = self.active_assistant_turn_mut() {
                    Self::drop_trailing_status(turn);
                    turn.is_running = false;
                    Self::finalize_turn_segments(turn);
                    turn.error = Some(error);
                    turn.error_code = error_code;
                    turn.error_retryable = retryable;
                }
            }
            AgentEvent::Cancelled { .. } => {
                self.pending_approvals.clear();
                self.kernel_snapshot = self.services.kernel_snapshot(&self.active_conversation_id);
                if let Some(turn) = self.active_assistant_turn_mut() {
                    Self::drop_trailing_status(turn);
                    turn.is_running = false;
                    Self::finalize_turn_segments(turn);
                    turn.cancelled = true;
                }
            }
        }
        if self.agent_stage.is_follow_live() {
            self.scroll_stepper_to_active();
        }
        self.pin_agent_scroll_if_following();
        cx.notify();
    }

    fn cancel_agent_run(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = &self.agent_cancel {
            token.cancel();
        }
        cx.notify();
    }

    pub(crate) fn verify_fmp_key(&mut self, window: &Window, cx: &mut Context<Self>) {
        let key = self.fmp_key_input.read(cx).value().to_string();
        self.fmp_status_msg = Some("Verifying FMP API key & probing subscription tier...".into());
        self.mark_settings_dirty();
        let services = Arc::clone(&self.services);
        let win_handle = window.window_handle();
        let (tx, rx) = oneshot::channel();

        self.services.runtime.spawn(async move {
            let res = services.validate_and_save_fmp_key(&key).await;
            let _ = tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |ws, cx| {
                        match res {
                            Ok(caps) => {
                                ws.fmp_caps = caps.clone();
                                ws.fmp_masked_preview = ws
                                    .services
                                    .credentials
                                    .masked_preview(&CredentialRef::fmp_default())
                                    .ok()
                                    .flatten();
                                ws.fmp_status_msg = Some(format!(
                                    "Verified! Active tier: {}",
                                    caps.tier.display_name()
                                ));
                                ws.refresh_initial_state(window, cx);
                            }
                            Err(err) => {
                                ws.fmp_status_msg = Some(format!("Verification failed: {err}"));
                            }
                        }
                        ws.mark_settings_dirty();
                        cx.notify();
                    });
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn switch_to_mock_data(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.services.finance.switch_to_mock();
        self.fmp_caps = self.services.finance.capabilities();
        self.fmp_status_msg = Some("Switched to Offline Mock Demo Dataset.".to_string());
        self.mark_settings_dirty();
        self.refresh_initial_state(window, cx);
        cx.notify();
    }

    pub(crate) fn start_new_llm_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = LlmProviderKind::DeepSeek;
        self.editing_profile_id = None;
        self.selected_llm_kind = kind;
        self.editing_profile_models = vec![kind.default_model().to_string()];
        self.fetched_remote_models.clear();
        self.llm_test_report = None;
        self.llm_status_msg =
            Some("已进入新建 API 配置模式，可自由填写名称、端点与模型列表。".into());
        self.llm_name_input.update(cx, |inp, cx| {
            inp.set_value("DeepSeek / 自定义网关", window, cx)
        });
        self.llm_model_input.update(cx, |inp, cx| {
            inp.set_value(kind.default_model(), window, cx)
        });
        self.llm_base_url_input.update(cx, |inp, cx| {
            inp.set_value(kind.default_base_url(), window, cx)
        });
        self.llm_key_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.mark_settings_dirty();
        cx.notify();
    }

    pub(crate) fn select_llm_profile_to_edit(
        &mut self,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(prof) = self
            .llm_profiles
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
        {
            self.apply_profile_to_editor(&prof, window, cx);
            self.llm_test_report = None;
            self.llm_status_msg = None;
            self.mark_settings_dirty();
            cx.notify();
        }
    }

    pub(crate) fn select_llm_protocol(
        &mut self,
        kind: LlmProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_llm_kind = kind;
        if self.editing_profile_id.is_none() {
            self.editing_profile_models = vec![kind.default_model().to_string()];
            self.llm_name_input
                .update(cx, |inp, cx| inp.set_value(kind.display_name(), window, cx));
            self.llm_model_input.update(cx, |inp, cx| {
                inp.set_value(kind.default_model(), window, cx)
            });
            self.llm_base_url_input.update(cx, |inp, cx| {
                inp.set_value(kind.default_base_url(), window, cx)
            });
        }
        self.fetched_remote_models.clear();
        self.mark_settings_dirty();
        cx.notify();
    }

    pub(crate) fn add_custom_model_to_editing(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let model = self
            .llm_custom_model_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if model.is_empty() {
            return;
        }
        if !self.editing_profile_models.contains(&model) {
            self.editing_profile_models.push(model.clone());
        }
        if self.llm_model_input.read(cx).value().trim().is_empty() {
            self.llm_model_input
                .update(cx, |inp, cx| inp.set_value(model, window, cx));
        }
        self.llm_custom_model_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.mark_settings_dirty();
        cx.notify();
    }

    pub(crate) fn add_fetched_model_to_editing(
        &mut self,
        model: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clean = model.trim().to_string();
        if clean.is_empty() {
            return;
        }
        if !self.editing_profile_models.contains(&clean) {
            self.editing_profile_models.push(clean.clone());
        }
        if self.llm_model_input.read(cx).value().trim().is_empty() {
            self.llm_model_input
                .update(cx, |inp, cx| inp.set_value(clean, window, cx));
        }
        self.mark_settings_dirty();
        cx.notify();
    }

    pub(crate) fn remove_model_from_editing(&mut self, model: String, cx: &mut Context<Self>) {
        if self.editing_profile_models.len() <= 1 {
            return;
        }
        self.editing_profile_models.retain(|m| m != &model);
        self.mark_settings_dirty();
        cx.notify();
    }

    pub(crate) fn fetch_remote_models_for_editing(&mut self, cx: &mut Context<Self>) {
        if self.llm_fetching_models {
            return;
        }
        let kind = self.selected_llm_kind;
        let base = self.llm_base_url_input.read(cx).value().to_string();
        let key = self.llm_key_input.read(cx).value().to_string();
        let profile_id = self.editing_profile_id.clone();

        self.llm_fetching_models = true;
        self.llm_status_msg = Some("正在向远端接口请求可用模型列表 (/models)...".into());
        self.mark_settings_dirty();

        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services
                .fetch_models_for_profile(
                    kind,
                    if base.trim().is_empty() {
                        None
                    } else {
                        Some(base)
                    },
                    profile_id,
                    if key.trim().is_empty() {
                        None
                    } else {
                        Some(key)
                    },
                )
                .await;
            let _ = tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.llm_fetching_models = false;
                    match res {
                        Ok(models) => {
                            let count = models.len();
                            ws.fetched_remote_models = models;
                            ws.llm_status_msg = Some(format!(
                                "成功拉取到 {count} 个模型，点击下方标签即可加入当前配置。"
                            ));
                        }
                        Err(err) => {
                            ws.llm_status_msg = Some(format!("拉取模型列表失败: {err}"));
                        }
                    }
                    ws.mark_settings_dirty();
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn test_llm_connection(&mut self, cx: &mut Context<Self>) {
        if self.llm_testing {
            return;
        }
        let kind = self.selected_llm_kind;
        let model = self.llm_model_input.read(cx).value().to_string();
        let base = self.llm_base_url_input.read(cx).value().to_string();
        let key = self.llm_key_input.read(cx).value().to_string();
        let profile_id = self.editing_profile_id.clone();
        self.llm_testing = true;
        self.llm_status_msg =
            Some("正在执行 3 项连接检测 (文本生成 / 实时流式 / Tool Calling)...".into());
        self.mark_settings_dirty();

        let profile_id_for_cap = profile_id.clone();
        let model_for_cap = model.clone();
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let rep = services
                .test_llm_profile_connection(
                    profile_id,
                    kind,
                    model,
                    if base.trim().is_empty() {
                        None
                    } else {
                        Some(base)
                    },
                    if key.trim().is_empty() {
                        None
                    } else {
                        Some(key)
                    },
                )
                .await;
            let mut updated_profiles = None;
            if let Some(pid) = profile_id_for_cap.as_deref()
                && pid != "mock-demo"
            {
                let prev = services
                    .list_llm_profiles()
                    .await
                    .into_iter()
                    .find(|p| p.id == pid)
                    .and_then(|p| p.model_capabilities.get(&model_for_cap).cloned());
                let next_caps = ModelCapabilityConfig::from_test_report(&rep, prev.as_ref());
                if services
                    .update_model_capabilities(pid, &model_for_cap, next_caps)
                    .await
                    .is_ok()
                {
                    updated_profiles = Some(services.list_llm_profiles().await);
                }
            }
            let _ = tx.send((rep, updated_profiles));
        });

        cx.spawn(async move |this, cx| {
            if let Ok((rep, updated_profiles)) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.llm_testing = false;
                    if let Some(profiles) = updated_profiles {
                        ws.llm_profiles = profiles;
                    }
                    ws.llm_status_msg = Some(if rep.all_passed() {
                        "全部 3 项连接检测已通过，已同步写入模型功能标签。".to_string()
                    } else {
                        "部分连接检测未通过，已同步检测结果到模型功能标签。".to_string()
                    });
                    ws.llm_test_report = Some(rep);
                    ws.mark_settings_dirty();
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn save_llm_profile(
        &mut self,
        set_as_primary: bool,
        set_as_fast: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kind = self.selected_llm_kind;
        let display_name = self.llm_name_input.read(cx).value().to_string();
        let model = self.llm_model_input.read(cx).value().to_string();
        let base = self.llm_base_url_input.read(cx).value().to_string();
        let key = self.llm_key_input.read(cx).value().to_string();
        let models = self.editing_profile_models.clone();
        let editing_id = self.editing_profile_id.clone();
        let win_handle = window.window_handle();

        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services
                .upsert_llm_profile(UpsertLlmProfileInput {
                    id: editing_id,
                    kind,
                    display_name,
                    base_url: if base.trim().is_empty() {
                        None
                    } else {
                        Some(base)
                    },
                    default_model: model,
                    models,
                    api_key: if key.trim().is_empty() {
                        None
                    } else {
                        Some(key)
                    },
                    set_as_primary,
                    set_as_fast,
                    fast_model: None,
                })
                .await;
            let profiles = services.list_llm_profiles().await;
            let primary = services.load_active_llm_config().await;
            let fast = services.load_fast_llm_config().await;
            let _ = tx.send((res, profiles, primary, fast));
        });

        cx.spawn(async move |this, cx| {
            if let Ok((res, profiles, primary, fast)) = rx.await {
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |ws, cx| {
                        ws.llm_profiles = profiles;
                        ws.active_llm_cfg = Some(primary);
                        ws.fast_llm_cfg = Some(fast);
                        match res {
                            Ok(saved) => {
                                ws.llm_status_msg = Some(format!(
                                    "已保存配置: {} ({})",
                                    saved.display_name, saved.default_model
                                ));
                                ws.apply_profile_to_editor(&saved, window, cx);
                            }
                            Err(err) => {
                                ws.llm_status_msg = Some(format!("保存配置失败: {err}"));
                            }
                        }
                        ws.mark_settings_dirty();
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    pub(crate) fn delete_editing_llm_profile(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target_id) = self.editing_profile_id.clone() else {
            return;
        };
        let win_handle = window.window_handle();
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services.delete_llm_profile(&target_id).await;
            let profiles = services.list_llm_profiles().await;
            let primary = services.load_active_llm_config().await;
            let fast = services.load_fast_llm_config().await;
            let _ = tx.send((res, profiles, primary, fast));
        });

        cx.spawn(async move |this, cx| {
            if let Ok((res, profiles, primary, fast)) = rx.await {
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |ws, cx| {
                        ws.llm_profiles = profiles.clone();
                        ws.active_llm_cfg = Some(primary.clone());
                        ws.fast_llm_cfg = Some(fast);
                        match res {
                            Ok(()) => {
                                ws.llm_status_msg = Some("已删除选定配置。".to_string());
                                if let Some(first) = profiles.first() {
                                    ws.apply_profile_to_editor(first, window, cx);
                                } else {
                                    ws.start_new_llm_profile(window, cx);
                                }
                            }
                            Err(err) => {
                                ws.llm_status_msg = Some(format!("删除失败: {err}"));
                            }
                        }
                        ws.mark_settings_dirty();
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    pub(crate) fn assign_profile_model_role(
        &mut self,
        profile_id: String,
        model: String,
        role: ModelRole,
        cx: &mut Context<Self>,
    ) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = match role {
                ModelRole::Primary => services.set_primary_llm_model(&profile_id, &model).await,
                ModelRole::Fast => services.set_fast_llm_model(&profile_id, &model).await,
            };
            let profiles = services.list_llm_profiles().await;
            let primary = services.load_active_llm_config().await;
            let fast = services.load_fast_llm_config().await;
            let assignments = services.model_task_assignments();
            let _ = tx.send((res, profiles, primary, fast, assignments));
        });

        cx.spawn(async move |this, cx| {
            if let Ok((res, profiles, primary, fast, assignments)) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.llm_profiles = profiles;
                    ws.active_llm_cfg = Some(primary);
                    ws.fast_llm_cfg = Some(fast);
                    ws.model_task_assignments = assignments;
                    match res {
                        Ok(cfg) => {
                            let role_name = match role {
                                ModelRole::Primary => "主力投研模型",
                                ModelRole::Fast => "轻量高速模型",
                            };
                            ws.llm_status_msg = Some(format!(
                                "已将 {} · {} 设为「{role_name}」。",
                                cfg.display_name, cfg.model
                            ));
                        }
                        Err(err) => {
                            ws.llm_status_msg = Some(format!("切换角色模型失败: {err}"));
                        }
                    }
                    ws.mark_settings_dirty();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn toggle_model_capability(
        &mut self,
        profile_id: String,
        model: String,
        caps: ModelCapabilityConfig,
        cx: &mut Context<Self>,
    ) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services
                .update_model_capabilities(&profile_id, &model, caps)
                .await;
            let profiles = services.list_llm_profiles().await;
            let _ = tx.send((res, profiles, model));
        });
        cx.spawn(async move |this, cx| {
            if let Ok((res, profiles, model)) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.llm_profiles = profiles;
                    match res {
                        Ok(_) => {
                            ws.llm_status_msg =
                                Some(format!("已更新模型 `{model}` 的功能标签配置。"));
                        }
                        Err(err) => {
                            ws.llm_status_msg = Some(format!("更新模型功能标签失败: {err}"));
                        }
                    }
                    ws.mark_settings_dirty();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn select_workbench_task(&mut self, task: ModelTaskKind, cx: &mut Context<Self>) {
        self.selected_workbench_task = task;
        self.workbench_status_msg = None;
        self.mark_settings_dirty();
        cx.notify();
    }

    pub(crate) fn assign_workbench_task_model(
        &mut self,
        task: ModelTaskKind,
        profile_id: String,
        model: String,
        cx: &mut Context<Self>,
    ) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services.assign_task_model(task, &profile_id, &model).await;
            let profiles = services.list_llm_profiles().await;
            let primary = services.load_active_llm_config().await;
            let fast = services.load_fast_llm_config().await;
            let _ = tx.send((res, profiles, primary, fast, model));
        });
        cx.spawn(async move |this, cx| {
            if let Ok((res, profiles, primary, fast, model)) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.llm_profiles = profiles;
                    ws.active_llm_cfg = Some(primary);
                    ws.fast_llm_cfg = Some(fast);
                    match res {
                        Ok(assignments) => {
                            ws.model_task_assignments = assignments;
                            ws.workbench_status_msg = Some(format!(
                                "已将「{}」分工指定为模型 `{model}`，立即生效。",
                                task.label()
                            ));
                        }
                        Err(err) => {
                            ws.workbench_status_msg = Some(format!("设置分工失败: {err}"));
                        }
                    }
                    ws.mark_settings_dirty();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn clear_workbench_task_model(
        &mut self,
        task: ModelTaskKind,
        cx: &mut Context<Self>,
    ) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services.clear_task_model(task).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    match res {
                        Ok(assignments) => {
                            ws.model_task_assignments = assignments;
                            ws.workbench_status_msg =
                                Some(format!("已恢复「{}」跟随默认角色模型。", task.label()));
                        }
                        Err(err) => {
                            ws.workbench_status_msg = Some(format!("恢复默认失败: {err}"));
                        }
                    }
                    ws.mark_settings_dirty();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn apply_workbench_model_to_all_lightweight(
        &mut self,
        profile_id: String,
        model: String,
        cx: &mut Context<Self>,
    ) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services
                .apply_model_to_all_lightweight_tasks(&profile_id, &model)
                .await;
            let profiles = services.list_llm_profiles().await;
            let fast = services.load_fast_llm_config().await;
            let _ = tx.send((res, profiles, fast, model));
        });
        cx.spawn(async move |this, cx| {
            if let Ok((res, profiles, fast, model)) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.llm_profiles = profiles;
                    ws.fast_llm_cfg = Some(fast);
                    match res {
                        Ok(assignments) => {
                            ws.model_task_assignments = assignments;
                            ws.workbench_status_msg = Some(format!(
                                "已将模型 `{model}` 应用到全部 5 项轻量分工并设为默认高速角色。"
                            ));
                        }
                        Err(err) => {
                            ws.workbench_status_msg = Some(format!("批量应用失败: {err}"));
                        }
                    }
                    ws.mark_settings_dirty();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn update_agent_budget(&mut self, policy: BudgetPolicy, cx: &mut Context<Self>) {
        match self.services.update_budget_policy(policy) {
            Ok(saved) => {
                self.agent_budget = saved;
            }
            Err(err) => {
                self.llm_status_msg = Some(format!("保存智能体预算策略失败: {err}"));
            }
        }
        self.mark_settings_dirty();
        cx.notify();
    }

    pub(crate) fn install_sandbox_runtime(&mut self, cx: &mut Context<Self>) {
        if self.sandbox_busy {
            return;
        }
        self.sandbox_busy = true;
        self.sandbox_status_msg = Some("正在下载校验 wasi-python v0.1.7 并执行 AOT 编译...".into());
        self.mark_settings_dirty();
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services.install_sandbox_runtime().await;
            let _ = tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.sandbox_busy = false;
                    match res {
                        Ok(status) => {
                            ws.sandbox_status = status;
                            ws.sandbox_status_msg =
                                Some("Python 科学计算沙箱已初始化并完成 .cwasm 缓存预热！".into());
                        }
                        Err(err) => {
                            ws.sandbox_status_msg = Some(format!("初始化失败: {err}"));
                        }
                    }
                    ws.mark_settings_dirty();
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn verify_sandbox_runtime(&mut self, cx: &mut Context<Self>) {
        match self.services.verify_sandbox_runtime() {
            Ok(()) => {
                self.sandbox_status = self.services.sandbox_status();
                self.sandbox_status_msg = Some(
                    "SHA-256 完整性校验通过：python-snapshot.wasm 与 lib/python315.zip 完好无损。"
                        .into(),
                );
            }
            Err(err) => {
                self.sandbox_status_msg = Some(format!("完整性校验失败: {err}"));
            }
        }
        self.mark_settings_dirty();
        cx.notify();
    }

    pub(crate) fn clear_sandbox_cwasm_cache(&mut self, cx: &mut Context<Self>) {
        match self.services.clear_sandbox_cwasm_cache() {
            Ok(removed) => {
                self.sandbox_status = self.services.sandbox_status();
                self.sandbox_status_msg = Some(if removed {
                    "已清理 .cwasm AOT 编译缓存（下次运行将自动重建）。".into()
                } else {
                    "当前无 .cwasm 缓存文件。".into()
                });
            }
            Err(err) => {
                self.sandbox_status_msg = Some(format!("清理缓存失败: {err}"));
            }
        }
        self.mark_settings_dirty();
        cx.notify();
    }

    pub(crate) fn load_intraday_data(
        &mut self,
        symbol: String,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let norm = Self::normalize_symbol(&symbol);
        if norm.is_empty() {
            return;
        }
        {
            let st = self.symbol_state_mut(&norm);
            if st.is_loading_intraday && !force {
                return;
            }
            st.is_loading_intraday = true;
        }
        self.mark_symbol_market_dirty(&norm);
        let services = Arc::clone(&self.services);
        let req_sym = norm.clone();
        let (tx, rx) = oneshot::channel();

        self.services.runtime.spawn(async move {
            let sym = Symbol::new(&req_sym);
            let cancel = CancellationToken::new();
            let res = services
                .finance
                .sync_candles_incremental(
                    HistoricalPriceRequest {
                        symbol: sym,
                        from: None,
                        to: None,
                        interval: CandleInterval::FiveMin,
                        limit: Some(400),
                    },
                    force,
                    cancel,
                )
                .await;
            let _ = tx.send(res);
        });

        let expected_sym = norm;
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    let quote_opt = ws.quotes.get(&expected_sym).cloned();
                    let region = ws.market_region_for(&expected_sym);
                    let st = ws.symbol_state_mut(&expected_sym);
                    st.is_loading_intraday = false;
                    match res {
                        Ok(mut pts) if !pts.is_empty() => {
                            if let Some(q) = quote_opt.as_ref() {
                                crate::market_cache::merge_quote_into_intraday(&mut pts, q);
                            }
                            st.intraday_candles = pts;
                            st.intraday_notice = None;
                        }
                        Ok(_) => {
                            let synth = synthesize_intraday_for_market(
                                &st.candles,
                                quote_opt.as_ref(),
                                5,
                                region,
                            );
                            st.intraday_candles = synth;
                            st.intraday_notice =
                                Some("暂未返回 5 分钟序列，已按日线平滑展示".into());
                        }
                        Err(_) => {
                            let synth = synthesize_intraday_for_market(
                                &st.candles,
                                quote_opt.as_ref(),
                                5,
                                region,
                            );
                            st.intraday_candles = synth;
                            st.intraday_notice = Some(
                                "当前数据源未开通 5 分钟线，已按实时报价与日线近似展示".into(),
                            );
                        }
                    }
                    ws.mark_symbol_market_dirty(&expected_sym);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn start_realtime_kline_poller(&self, cx: &mut Context<Self>) {
        let (tx, mut rx) = mpsc::unbounded_channel::<u64>();
        self.services.runtime.spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            interval.tick().await;
            let mut seq = 0u64;
            loop {
                interval.tick().await;
                seq = seq.wrapping_add(1);
                if tx.send(seq).is_err() {
                    break;
                }
            }
        });

        cx.spawn(async move |this, cx| {
            while let Some(seq) = rx.recv().await {
                let res = this.update(cx, |ws, cx| {
                    ws.poll_realtime_kline(seq, cx);
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_realtime_kline(&mut self, tick_seq: u64, cx: &mut Context<Self>) {
        if self.services.finance.is_mock_mode() || !self.is_chart_visible() {
            return;
        }
        let symbol = self.active_symbol.clone();
        if self
            .symbol_state(&symbol)
            .is_some_and(|st| st.is_loading_market)
        {
            return;
        }
        let sync_candles = tick_seq.is_multiple_of(10);
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel::<(Option<Quote>, Option<Vec<Candle>>)>();

        let req_sym = symbol.clone();
        self.services.runtime.spawn(async move {
            let sym = Symbol::new(&req_sym);
            let cancel = CancellationToken::new();
            let quote = services
                .finance
                .force_refresh_quote(&sym, cancel.clone())
                .await
                .ok();
            let synced_candles = if sync_candles {
                services
                    .finance
                    .sync_candles_incremental(
                        HistoricalPriceRequest {
                            symbol: sym,
                            from: None,
                            to: None,
                            interval: CandleInterval::Daily,
                            limit: None,
                        },
                        true,
                        cancel,
                    )
                    .await
                    .ok()
            } else {
                None
            };
            let _ = tx.send((quote, synced_candles));
        });

        let expected_symbol = symbol;
        cx.spawn(async move |this, cx| {
            if let Ok((quote_opt, candles_opt)) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    if ws
                        .symbol_state(&expected_symbol)
                        .is_some_and(|st| st.is_loading_market)
                    {
                        return;
                    }
                    let mut ui_changed = false;
                    let mut candles_updated = false;
                    if let Some(q) = quote_opt.as_ref() {
                        ws.quotes.insert(expected_symbol.clone(), q.clone());
                    }
                    let need_intraday = {
                        let st = ws.symbol_state_mut(&expected_symbol);
                        if let Some(new_candles) = candles_opt
                            && !new_candles.is_empty()
                        {
                            st.candles = new_candles;
                            ui_changed = true;
                            candles_updated = true;
                        }
                        if let Some(q) = quote_opt {
                            if crate::market_cache::merge_quote_into_candles(&mut st.candles, &q) {
                                candles_updated = true;
                            }
                            if !st.intraday_candles.is_empty() {
                                let _ = crate::market_cache::merge_quote_into_intraday(
                                    &mut st.intraday_candles,
                                    &q,
                                );
                            }
                            st.last_realtime_sync_at =
                                Some(chrono::Local::now().format("%H:%M:%S").to_string());
                            ui_changed = true;
                        }
                        if candles_updated && !st.candles.is_empty() {
                            st.indicators = Some(calculate_technical_indicators(
                                &expected_symbol,
                                &st.candles,
                            ));
                        }
                        sync_candles && st.chart_period.is_intraday()
                    };
                    if need_intraday {
                        ws.load_intraday_data(expected_symbol.clone(), true, cx);
                    }
                    if ui_changed {
                        ws.mark_symbol_market_dirty(&expected_symbol);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn force_refresh_active_and_watchlist(&mut self, cx: &mut Context<Self>) {
        enum RefreshMsg {
            WatchlistQuote(String, Box<Quote>),
            ActiveUpdated {
                symbol: String,
                quote: Box<Option<Quote>>,
                candles: Option<Vec<Candle>>,
            },
        }

        let active_sym = self.active_symbol.clone();
        let need_full_fundamentals = self
            .symbol_state(&active_sym)
            .is_none_or(|st| st.statements.is_none());
        let watchlist_syms: Vec<String> = self.watchlist.iter().map(|w| w.symbol.clone()).collect();
        let services = Arc::clone(&self.services);
        let (tx, mut rx) = mpsc::unbounded_channel::<RefreshMsg>();

        let req_active = active_sym.clone();
        self.services.runtime.spawn(async move {
            for sym_str in watchlist_syms {
                let svc = Arc::clone(&services);
                let tx_q = tx.clone();
                tokio::spawn(async move {
                    if let Ok(q) = svc
                        .finance
                        .force_refresh_quote(&Symbol::new(&sym_str), CancellationToken::new())
                        .await
                    {
                        let _ = tx_q.send(RefreshMsg::WatchlistQuote(sym_str, Box::new(q)));
                    }
                });
            }

            let sym = Symbol::new(&req_active);
            let cancel = CancellationToken::new();
            let (q_res, c_res) = tokio::join!(
                services.finance.force_refresh_quote(&sym, cancel.clone()),
                services.finance.sync_candles_incremental(
                    HistoricalPriceRequest {
                        symbol: sym.clone(),
                        from: None,
                        to: None,
                        interval: CandleInterval::Daily,
                        limit: None,
                    },
                    true,
                    cancel,
                )
            );
            let _ = tx.send(RefreshMsg::ActiveUpdated {
                symbol: req_active,
                quote: Box::new(q_res.ok()),
                candles: c_res.ok(),
            });
        });

        cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.recv().await {
                let res = this.update(cx, |ws, cx| match msg {
                    RefreshMsg::WatchlistQuote(sym, q) => {
                        let norm = Self::normalize_symbol(&sym);
                        let is_active = norm == ws.active_symbol;
                        ws.quotes.insert(norm.clone(), *q);
                        if ws.symbol_states.contains_key(&norm) {
                            ws.mark_symbol_market_dirty(&norm);
                        }
                        if is_active {
                            ws.sync_theme_for_active_symbol(cx);
                        }
                        cx.notify();
                    }
                    RefreshMsg::ActiveUpdated {
                        symbol,
                        quote,
                        candles,
                    } => {
                        let norm = Self::normalize_symbol(&symbol);
                        let is_mock = ws.services.finance.is_mock_mode();
                        let quote_val = *quote;
                        if let Some(q) = quote_val.as_ref() {
                            ws.quotes.insert(norm.clone(), q.clone());
                        }
                        let need_intraday = {
                            let st = ws.symbol_state_mut(&norm);
                            if let Some(new_c) = candles
                                && !new_c.is_empty()
                            {
                                st.candles = new_c;
                            }
                            if let Some(q) = quote_val.as_ref() {
                                crate::market_cache::merge_quote_into_candles(&mut st.candles, q);
                                if !st.intraday_candles.is_empty() {
                                    crate::market_cache::merge_quote_into_intraday(
                                        &mut st.intraday_candles,
                                        q,
                                    );
                                }
                            }
                            if !st.candles.is_empty() {
                                st.indicators =
                                    Some(calculate_technical_indicators(&norm, &st.candles));
                            }
                            if !is_mock {
                                st.last_realtime_sync_at =
                                    Some(chrono::Local::now().format("%H:%M:%S").to_string());
                            }
                            st.is_loading_market = false;
                            st.chart_period.is_intraday() || !st.intraday_candles.is_empty()
                        };
                        if quote_val.is_some() && norm == ws.active_symbol {
                            ws.sync_theme_for_active_symbol(cx);
                        }
                        if need_intraday {
                            ws.load_intraday_data(norm.clone(), true, cx);
                        }
                        ws.refresh_market_cache_stats(cx);
                        ws.mark_symbol_market_dirty(&norm);
                        cx.notify();
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        if need_full_fundamentals {
            self.load_symbol_data(active_sym, cx);
        }
    }

    pub(crate) fn refresh_market_cache_stats(&self, cx: &mut Context<Self>) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let stats = services.market_cache_stats().await;
            let _ = tx.send(stats);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(stats) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.market_cache_stats = stats;
                    ws.mark_settings_dirty();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn clear_market_cache(&mut self, cx: &mut Context<Self>) {
        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services.clear_market_cache().await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    match res {
                        Ok(removed) => {
                            ws.market_cache_stats = MarketCacheStats::default();
                            ws.fmp_status_msg = Some(format!(
                                "已清空本地行情缓存（共移除 {removed} 条持久化条目）。"
                            ));
                        }
                        Err(err) => {
                            ws.fmp_status_msg = Some(format!("清空行情缓存失败: {err}"));
                        }
                    }
                    ws.mark_settings_dirty();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn update_sandbox_config(&mut self, cfg: SandboxConfig, cx: &mut Context<Self>) {
        match self.services.update_sandbox_config(cfg) {
            Ok(saved) => {
                self.sandbox_config = saved;
                self.kernel_snapshot = self.services.kernel_snapshot(&self.active_conversation_id);
                self.sandbox_status_msg =
                    Some("沙箱安全配额与执行策略已更新（存活内核已热同步）。".into());
            }
            Err(err) => {
                self.sandbox_status_msg = Some(format!("保存沙箱配置失败: {err}"));
            }
        }
        self.mark_settings_dirty();
        cx.notify();
    }

    fn toggle_kernel_popover(&mut self, cx: &mut Context<Self>) {
        self.kernel_snapshot = self.services.kernel_snapshot(&self.active_conversation_id);
        self.show_kernel_popover = !self.show_kernel_popover;
        if self.show_kernel_popover {
            self.show_layout_popover = false;
        }
        cx.notify();
    }

    fn release_active_kernel(&mut self, cx: &mut Context<Self>) {
        if let Some(notice) = self.services.release_session_kernel(
            &self.active_conversation_id,
            "用户通过底部状态栏手动释放当前会话 Python 内核",
        ) {
            let vars_summary = if notice.previous_variables.is_empty() {
                "无留存变量".to_string()
            } else {
                notice.previous_variables.join(", ")
            };
            self.agent_entries.push(ChatEntry::System {
                text: format!(
                    "**Python 会话内核已释放**：线性内存已归还操作系统。已清空变量：`{}`。下一次调用 `run_python_analysis` 时，Agent 将收到系统提示并自动重建全新空内核。",
                    vars_summary
                ),
            });
            self.sandbox_status_msg = Some("已手动释放当前会话 Python 内核并通知智能体。".into());
            self.pin_agent_scroll_if_following();
        }
        self.kernel_snapshot = self.services.kernel_snapshot(&self.active_conversation_id);
        cx.notify();
    }

    fn resolve_pending_approval(
        &mut self,
        approval_id: String,
        decision: ApprovalDecision,
        cx: &mut Context<Self>,
    ) {
        self.pending_approvals
            .retain(|req| req.approval_id != approval_id);
        self.agent_stage
            .mark_approval_resolved(&approval_id, decision);
        self.services.resolve_approval(&approval_id, decision);
        cx.notify();
    }

    fn lookup_artifact_title_hint(&self, artifact_id: &str) -> String {
        if let Some(art) = self.recent_artifacts.iter().find(|a| a.id == artifact_id) {
            return art.title.clone();
        }
        if let Some(art) = self
            .agent_stage
            .turn_artifacts
            .iter()
            .find(|a| a.id == artifact_id)
        {
            return art.title.clone();
        }
        if let Some(step) = self
            .agent_stage
            .steps()
            .iter()
            .find(|s| s.artifact_id() == Some(artifact_id))
        {
            return step.title.clone();
        }
        "研究产物".to_string()
    }

    fn set_agent_view_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.agent_view_mode != enabled {
            self.agent_view_mode = enabled;
            self.agent_view_anim_seq = self.agent_view_anim_seq.wrapping_add(1).max(1);
        }
        theme::set_agent_view_accent(enabled, cx);
        self.show_usage_popover = false;
        if enabled {
            self.show_layout_popover = false;
            self.show_kernel_popover = false;
            self.scroll_stepper_to_active();
        }
        self.sidebar_resize_drag = None;
        cx.notify();
    }

    fn scroll_stepper_to_active(&self) {
        let Some(target_id) = self.agent_stage.active_step().map(|s| s.id.as_str()) else {
            return;
        };
        if let Some(idx) = self
            .agent_stage
            .steps()
            .iter()
            .position(|s| s.id == target_id)
        {
            self.agent_stepper_scroll_handle.scroll_to_item(idx);
        }
    }

    fn focus_and_load_stage_artifact(
        &mut self,
        artifact_id: String,
        title_hint: String,
        kind: String,
        symbol: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.agent_stage
            .focus_artifact(&artifact_id, &title_hint, &kind, symbol.as_deref());
        self.scroll_stepper_to_active();
        self.load_stage_artifact(artifact_id, title_hint, false, cx);
        cx.notify();
    }

    fn load_stage_artifact(
        &mut self,
        artifact_id: String,
        title_hint: String,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if !force && !self.agent_stage.needs_artifact_load(&artifact_id) {
            return;
        }
        self.agent_stage
            .set_artifact_loading(artifact_id.clone(), title_hint);
        cx.notify();

        let services = Arc::clone(&self.services);
        let aid = artifact_id.clone();
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let bundle = services.load_artifact_bundle(&aid).await;
            let _ = tx.send(bundle);
        });
        cx.spawn(async move |this, cx| {
            let bundle_opt = rx.await.ok().flatten();
            let _ = this.update(cx, |ws, cx| {
                match bundle_opt {
                    Some(bundle) => {
                        ws.agent_stage.upsert_loaded_artifact(
                            bundle.artifact,
                            bundle.supporting_artifacts,
                            bundle.evidences,
                            bundle.explanations,
                        );
                    }
                    None => {
                        ws.agent_stage.mark_artifact_failed(
                            artifact_id,
                            "未在本地数据库中找到该研究产物记录。",
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn explain_stage_evidence(
        &mut self,
        evidence_id: String,
        force_refresh: bool,
        cx: &mut Context<Self>,
    ) {
        if self.agent_stage.artifact_explaining_evidence_id.is_some() {
            return;
        }
        let Some(active_art_id) = self.agent_stage.active_artifact_id().map(str::to_string) else {
            return;
        };
        let target_artifact_id = match self.agent_stage.get_loaded_artifact(&active_art_id) {
            Some(crate::agent_view::LoadedStageArtifact::Ready { evidences, .. }) => evidences
                .iter()
                .find(|e| e.id == evidence_id)
                .map(|e| e.artifact_id.clone())
                .unwrap_or_else(|| active_art_id.clone()),
            _ => active_art_id.clone(),
        };
        let batch = self.agent_stage.artifact_batch_explaining;
        self.agent_stage
            .set_artifact_explaining(Some(evidence_id.clone()), batch);
        self.agent_stage.set_artifact_action_notice(None);
        cx.notify();

        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services
                .explain_artifact_evidence(&target_artifact_id, &evidence_id, force_refresh)
                .await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let res = match rx.await {
                Ok(r) => r,
                Err(_) => Err("证据解读后台任务意外中断".to_string()),
            };
            let _ = this.update(cx, |ws, cx| {
                let batch = ws.agent_stage.artifact_batch_explaining;
                ws.agent_stage.set_artifact_explaining(None, batch);
                match res {
                    Ok(rec) => {
                        ws.agent_stage
                            .upsert_artifact_explanation(&active_art_id, rec);
                    }
                    Err(err) => {
                        ws.agent_stage
                            .set_artifact_action_notice(Some(format!("证据快速解读失败: {err}")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn batch_explain_stage_evidences(&mut self, cx: &mut Context<Self>) {
        if self.agent_stage.artifact_batch_explaining {
            return;
        }
        let Some(active_art_id) = self.agent_stage.active_artifact_id().map(str::to_string) else {
            return;
        };
        let single = self.agent_stage.artifact_explaining_evidence_id.clone();
        self.agent_stage.set_artifact_explaining(single, true);
        self.agent_stage.set_artifact_action_notice(Some(
            "正在调用轻量高速模型并发审计并解读所有证据...".to_string(),
        ));
        cx.notify();

        let services = Arc::clone(&self.services);
        let aid = active_art_id.clone();
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services.batch_explain_artifact_evidences(&aid).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let res = match rx.await {
                Ok(r) => r,
                Err(_) => Err("批量解读后台任务意外中断".to_string()),
            };
            let _ = this.update(cx, |ws, cx| {
                let single = ws.agent_stage.artifact_explaining_evidence_id.clone();
                ws.agent_stage.set_artifact_explaining(single, false);
                match res {
                    Ok(recs) => {
                        let count = recs.len();
                        for rec in recs {
                            ws.agent_stage
                                .upsert_artifact_explanation(&active_art_id, rec);
                        }
                        ws.agent_stage.set_artifact_action_notice(Some(format!(
                            "已完成全部 {count} 条证据链核验与解读。"
                        )));
                    }
                    Err(err) => {
                        ws.agent_stage
                            .set_artifact_action_notice(Some(format!("批量解读失败: {err}")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn export_stage_artifact_markdown(&mut self, cx: &mut Context<Self>) {
        let Some(active_art_id) = self.agent_stage.active_artifact_id().map(str::to_string) else {
            return;
        };
        self.agent_stage.set_artifact_action_notice(Some(
            "正在导出 Markdown 报告与完整证据链附录...".to_string(),
        ));
        cx.notify();

        let services = Arc::clone(&self.services);
        let (tx, rx) = oneshot::channel();
        self.services.runtime.spawn(async move {
            let res = services.export_artifact_markdown(&active_art_id).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.agent_stage.set_artifact_action_notice(Some(match res {
                        Ok(path) => format!("已导出研究报告至: {}", path.display()),
                        Err(err) => format!("导出失败: {err}"),
                    }));
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

impl Render for FolioWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().clone();

        let scroll_offset_y = f32::from(self.agent_scroll_handle.offset().y);
        let scroll_max_offset_y = f32::from(self.agent_scroll_handle.max_offset().y);
        self.agent_auto_scroll
            .sync(scroll_offset_y, scroll_max_offset_y);
        self.pin_agent_scroll_if_following();
        for entry in &self.agent_entries {
            if let ChatEntry::AssistantTurn(turn) = entry {
                for seg in &turn.segments {
                    if let TimelineSegment::Thinking {
                        id,
                        finished: false,
                        collapsed: false,
                        ..
                    } = seg
                        && let Some(handle) = self.thinking_scroll_handles.get(&(turn.turn_id, *id))
                    {
                        handle.scroll_to_bottom();
                    }
                }
            }
        }
        let show_jump_to_bottom = self
            .agent_auto_scroll
            .should_show_jump_to_bottom(scroll_offset_y, scroll_max_offset_y);

        // 1. 顶部 44px 极简指挥栏（含折叠控制、实时标的胶囊与 4 个一键 Agent 投研入口）
        let top_command_bar = self.render_top_command_bar(&entity);

        // 2. 左侧可拖拽宽度 + 双向动画可折叠研究导航栏（自选股 / 产物 分段切换）
        let left_sidebar_el = theme::sidebar_transition(
            ("left-sidebar-anim", self.left_sidebar_anim_seq),
            self.show_left_sidebar,
            self.left_sidebar_anim_seq,
            self.left_sidebar_width,
            self.render_left_sidebar(&entity),
        );

        // 3. 中央工作区：基于 DockArea 的可拖动多 Tab 与自由分屏画布
        let center_pane = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(theme::bg_root())
            .overflow_hidden()
            .child(self.center_dock.clone());

        // 4. 右侧 420px 双向动画流式 Agent 面板
        let provider_label = self
            .active_llm_cfg
            .as_ref()
            .map(|c| {
                let short_name = c
                    .display_name
                    .trim_end_matches(" (No Key)")
                    .replace("Mock Research Demo", "Mock Demo");
                format!("{short_name} · {}", c.model)
            })
            .unwrap_or_else(|| "Mock Demo · 未配置 Key".to_string());
        let active_primary_profile_id = self
            .active_llm_cfg
            .as_ref()
            .map(|c| c.id.as_str())
            .unwrap_or("mock-demo");
        let active_primary_model = self
            .active_llm_cfg
            .as_ref()
            .map(|c| c.model.as_str())
            .unwrap_or("folio-mock-analyst-v1");
        let fast_model_label = self
            .fast_llm_cfg
            .as_ref()
            .map(|c| format!("{} · {}", c.display_name, c.model))
            .unwrap_or_else(|| provider_label.clone());

        let e_ctx = entity.clone();
        let e_follow = entity.clone();
        let e_import = entity.clone();
        let e_remove_file = entity.clone();
        let e_quick = entity.clone();
        let e_plan = entity.clone();
        let e_seg = entity.clone();
        let e_clear = entity.clone();
        let e_picker = entity.clone();
        let e_switch_model = entity.clone();
        let e_open_model_set = entity.clone();
        let e_history = entity.clone();
        let e_sel_hist = entity.clone();
        let e_retry = entity.clone();
        let e_send = entity.clone();
        let e_cancel = entity.clone();
        let e_art = entity.clone();
        let e_ap = entity.clone();
        let e_sel_tc = entity.clone();
        let e_hover_usage = entity.clone();
        let e_wheel = entity.clone();
        let e_jump = entity.clone();

        let layout_mode = if self.agent_view_mode {
            AgentPanelLayoutMode::AgentView
        } else {
            AgentPanelLayoutMode::Sidebar
        };
        let panel_include_ctx = if self.agent_view_mode {
            self.agent_view_include_stock_context
        } else {
            self.include_active_context
        };
        let active_stage_call_id = if self.agent_view_mode {
            self.agent_stage.active_tool_call_id()
        } else {
            None
        };
        let on_select_tool_call = self.agent_view_mode.then(|| {
            std::rc::Rc::new(Box::new(move |call_id: String, cx: &mut gpui_kit::App| {
                e_sel_tc.update(cx, |ws, cx| {
                    if ws.agent_stage.select_tool_call(&call_id) {
                        ws.scroll_stepper_to_active();
                        cx.notify();
                    }
                });
            }) as Box<dyn Fn(String, &mut gpui_kit::App)>)
        });

        let agent_panel_inner = render_agent_panel(
            AgentPanelViewProps {
                layout_mode,
                active_symbol: &self.active_symbol,
                provider_label: &provider_label,
                llm_profiles: &self.llm_profiles,
                active_primary_profile_id,
                active_primary_model,
                fast_model_label: &fast_model_label,
                show_model_picker: self.show_model_picker,
                show_history_drawer: self.show_history_drawer,
                show_usage_popover: self.show_usage_popover,
                recent_sessions: &self.recent_sessions,
                active_session_id: self.active_session_id.as_deref(),
                is_running: self.agent_running,
                plan: self.agent_plan.as_ref(),
                plan_expanded: self.agent_plan_expanded,
                entries: &self.agent_entries,
                usage: &self.agent_usage,
                prompt_input: &self.agent_prompt_input,
                include_active_context: panel_include_ctx,
                follow_agent_trace: self.follow_agent_trace,
                workspace_files: &self.workspace_files,
                pending_approvals: &self.pending_approvals,
                scroll_handle: &self.agent_scroll_handle,
                thinking_scroll_handles: &self.thinking_scroll_handles,
                show_jump_to_bottom,
                active_stage_call_id,
            },
            AgentPanelActions {
                on_toggle_context: Box::new(move |cx| {
                    e_ctx.update(cx, |ws, cx| {
                        if ws.agent_view_mode {
                            ws.agent_view_include_stock_context =
                                !ws.agent_view_include_stock_context;
                        } else {
                            ws.include_active_context = !ws.include_active_context;
                        }
                        cx.notify();
                    });
                }),
                on_toggle_follow_trace: Box::new(move |checked, cx| {
                    e_follow.update(cx, |ws, cx| {
                        ws.follow_agent_trace = checked;
                        cx.notify();
                    });
                }),
                on_import_files: std::rc::Rc::new(Box::new(move |_, cx| {
                    e_import.update(cx, |ws, cx| ws.prompt_import_workspace_files(cx));
                })),
                on_remove_file: std::rc::Rc::new(Box::new(move |fid, cx| {
                    e_remove_file.update(cx, |ws, cx| ws.remove_workspace_file(fid, cx));
                })),
                on_quick_prompt: Box::new(move |prompt, skill, cx| {
                    e_quick.update(cx, |ws, cx| {
                        ws.trigger_agent_prompt(prompt, skill, cx);
                    });
                }),
                on_toggle_plan: Box::new(move |cx| {
                    e_plan.update(cx, |ws, cx| {
                        ws.agent_plan_expanded = !ws.agent_plan_expanded;
                        cx.notify();
                    });
                }),
                on_toggle_segment: std::rc::Rc::new(Box::new(move |turn_id, seg_id, cx| {
                    e_seg.update(cx, |ws, cx| {
                        for entry in &mut ws.agent_entries {
                            if let ChatEntry::AssistantTurn(turn) = entry
                                && turn.turn_id == turn_id
                            {
                                for seg in &mut turn.segments {
                                    match seg {
                                        TimelineSegment::Thinking { id, collapsed, .. }
                                            if *id == seg_id =>
                                        {
                                            *collapsed = !*collapsed;
                                        }
                                        TimelineSegment::ToolGroup { id, expanded, .. }
                                            if *id == seg_id =>
                                        {
                                            *expanded = !*expanded;
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                        ws.pin_agent_scroll_if_following();
                        cx.notify();
                    });
                })),
                on_clear_chat: Box::new(move |cx| {
                    e_clear.update(cx, |ws, cx| {
                        ws.clear_agent_chat(cx);
                    });
                }),
                on_toggle_model_picker: Box::new(move |cx| {
                    e_picker.update(cx, |ws, cx| {
                        ws.show_model_picker = !ws.show_model_picker;
                        if ws.show_model_picker {
                            ws.show_history_drawer = false;
                        }
                        cx.notify();
                    });
                }),
                on_switch_primary_model: std::rc::Rc::new(Box::new(move |pid, model, cx| {
                    e_switch_model.update(cx, |ws, cx| {
                        ws.show_model_picker = false;
                        ws.assign_profile_model_role(pid, model, ModelRole::Primary, cx);
                    });
                })),
                on_open_model_settings: Box::new(move |window, cx| {
                    e_open_model_set.update(cx, |ws, cx| {
                        ws.show_model_picker = false;
                        ws.set_agent_view_mode(false, cx);
                        ws.open_settings(Some(SettingsCategory::AiProviders), window, cx);
                    });
                }),
                on_toggle_history: Box::new(move |cx| {
                    e_history.update(cx, |ws, cx| {
                        ws.show_history_drawer = !ws.show_history_drawer;
                        if ws.show_history_drawer {
                            ws.show_model_picker = false;
                            ws.load_recent_sessions(cx);
                        }
                        cx.notify();
                    });
                }),
                on_select_history_session: std::rc::Rc::new(Box::new(move |sid, cx| {
                    e_sel_hist.update(cx, |ws, cx| {
                        ws.restore_history_session(sid, cx);
                    });
                })),
                on_retry_last: std::rc::Rc::new(Box::new(move |cx| {
                    e_retry.update(cx, |ws, cx| {
                        let Some((prompt, skill)) = ws.last_agent_prompt.clone() else {
                            return;
                        };
                        ws.trigger_agent_prompt(prompt, skill, cx);
                    });
                })),
                on_send: Box::new(move |window, cx| {
                    e_send.update(cx, |ws, cx| ws.send_agent_prompt(window, cx));
                }),
                on_cancel: Box::new(move |cx| {
                    e_cancel.update(cx, |ws, cx| ws.cancel_agent_run(cx));
                }),
                on_open_artifact: std::rc::Rc::new(Box::new(move |aid, window, cx| {
                    e_art.update(cx, |ws, cx| {
                        if ws.agent_view_mode {
                            let (title, kind, symbol) = ws
                                .recent_artifacts
                                .iter()
                                .find(|a| a.id == aid)
                                .map(|a| (a.title.clone(), a.kind.clone(), a.symbol.clone()))
                                .or_else(|| {
                                    ws.agent_stage
                                        .turn_artifacts
                                        .iter()
                                        .find(|a| a.id == aid)
                                        .map(|a| (a.title.clone(), a.kind.clone(), a.symbol.clone()))
                                })
                                .unwrap_or_else(|| {
                                    ("研究产物".to_string(), "research_report".to_string(), None)
                                });
                            ws.focus_and_load_stage_artifact(aid, title, kind, symbol, cx);
                        } else {
                            ws.open_artifact(aid, window, cx);
                        }
                    });
                })),
                on_resolve_approval: std::rc::Rc::new(Box::new(move |aid, decision, cx| {
                    e_ap.update(cx, |ws, cx| ws.resolve_pending_approval(aid, decision, cx));
                })),
                on_select_tool_call,
                on_hover_usage: Box::new(move |hovered, cx| {
                    e_hover_usage.update(cx, |ws, cx| {
                        if ws.show_usage_popover != hovered {
                            ws.show_usage_popover = hovered;
                            cx.notify();
                        }
                    });
                }),
                on_scroll_wheel: Box::new(move |evt, window, cx| {
                    let delta_y = f32::from(evt.delta.pixel_delta(window.line_height()).y);
                    e_wheel.update(cx, |ws, cx| {
                        let offset_y = f32::from(ws.agent_scroll_handle.offset().y);
                        let max_offset_y = f32::from(ws.agent_scroll_handle.max_offset().y);
                        if ws
                            .agent_auto_scroll
                            .on_wheel(delta_y, offset_y, max_offset_y)
                        {
                            ws.pin_agent_scroll_if_following();
                            cx.notify();
                        }
                    });
                }),
                on_jump_to_bottom: Box::new(move |cx| {
                    e_jump.update(cx, |ws, cx| {
                        ws.force_scroll_agent_to_bottom();
                        cx.notify();
                    });
                }),
            },
        );

        // 5. 底部状态栏（含可点击 Python 内核状态指示与配额浮层）
        let status_bar = self.render_status_bar(&entity);

        let workspace_row = if self.agent_view_mode {
            let split_dragging = self
                .sidebar_resize_drag
                .is_some_and(|d| d.side == ActiveResizeSide::AgentViewSplit);

            let e_drag_split = entity.clone();
            let split_resize_handle = div()
                .id("resize-agent-view-split")
                .w(px(5.0))
                .h_full()
                .flex_shrink_0()
                .cursor_col_resize()
                .flex()
                .items_center()
                .justify_center()
                .group("agent-view-sash")
                .tooltip(|window, cx| {
                    Tooltip::new("左右拖拽调整对话栏宽度，双击恢复默认宽度").build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                    e_drag_split.update(cx, |ws, cx| {
                        if ev.click_count >= 2 {
                            ws.agent_view_chat_width = AGENT_VIEW_CHAT_DEFAULT_W;
                            ws.sidebar_resize_drag = None;
                        } else {
                            ws.sidebar_resize_drag = Some(SidebarResizeDrag {
                                side: ActiveResizeSide::AgentViewSplit,
                                start_mouse_x: f32::from(ev.position.x),
                                start_width: ws.agent_view_chat_width,
                            });
                        }
                        cx.notify();
                    });
                })
                .child(
                    div()
                        .w(px(2.0))
                        .h_full()
                        .bg(if split_dragging {
                            theme::border_focus()
                        } else {
                            theme::border_subtle()
                        })
                        .group_hover("agent-view-sash", |s| s.bg(theme::border_focus())),
                );

            let chart_snapshot = self.agent_stage.active_chart_symbol().map(|sym| {
                let norm = Self::normalize_symbol(sym);
                let st = self.symbol_states.get(&norm);
                StageChartSnapshot {
                    symbol: sym,
                    quote: self.quotes.get(&norm),
                    indicators: st.and_then(|s| s.indicators.as_ref()),
                    candles: st.map(|s| s.candles.as_slice()).unwrap_or(&[]),
                }
            });

            let e_st_step = entity.clone();
            let e_st_live = entity.clone();
            let e_st_term = entity.clone();
            let e_st_art = entity.clone();
            let e_st_retry_art = entity.clone();
            let e_st_session = entity.clone();
            let e_st_skill = entity.clone();
            let e_st_tool_json = entity.clone();
            let e_st_tool_args_json = entity.clone();
            let e_st_ap = entity.clone();

            let e_av_sel_ev = entity.clone();
            let e_av_exp_ev = entity.clone();
            let e_av_batch = entity.clone();
            let e_av_jump = entity.clone();
            let e_av_export = entity.clone();
            let e_av_ask = entity.clone();
            let e_av_json = entity.clone();
            let e_av_hover = entity.clone();
            let e_av_sup = entity.clone();
            let e_av_subtab = entity.clone();

            let stage_active_symbol = self
                .agent_view_include_stock_context
                .then_some(self.active_symbol.as_str());

            let stage_el = render_agent_stage(
                AgentStageViewProps {
                    stage: &self.agent_stage,
                    is_running: self.agent_running,
                    active_symbol: stage_active_symbol,
                    provider_label: &provider_label,
                    active_primary_model,
                    fast_model_label: &fast_model_label,
                    budget_tool_calls_limit: self.agent_budget.max_tool_calls,
                    budget_tokens_limit: self.agent_budget.max_total_tokens,
                    kernel_state: Some(&self.kernel_snapshot),
                    workspace_files: &self.workspace_files,
                    skills: &self.skills,
                    recent_sessions: &self.recent_sessions,
                    recent_artifacts: &self.recent_artifacts,
                    chart_snapshot,
                    stepper_scroll_handle: &self.agent_stepper_scroll_handle,
                },
                AgentStageActions {
                    on_select_step: std::rc::Rc::new(Box::new(move |step_id, cx| {
                        e_st_step.update(cx, |ws, cx| {
                            if ws.agent_stage.select_step(&step_id) {
                                ws.scroll_stepper_to_active();
                                if let Some(aid) =
                                    ws.agent_stage.active_artifact_id().map(str::to_string)
                                    && ws.agent_stage.needs_artifact_load(&aid)
                                {
                                    let hint = ws.lookup_artifact_title_hint(&aid);
                                    ws.load_stage_artifact(aid, hint, false, cx);
                                }
                                cx.notify();
                            }
                        });
                    })),
                    on_resume_live: Box::new(move |cx| {
                        e_st_live.update(cx, |ws, cx| {
                            ws.agent_stage.resume_live();
                            ws.scroll_stepper_to_active();
                            if let Some(aid) =
                                ws.agent_stage.active_artifact_id().map(str::to_string)
                                && ws.agent_stage.needs_artifact_load(&aid)
                            {
                                let hint = ws.lookup_artifact_title_hint(&aid);
                                ws.load_stage_artifact(aid, hint, false, cx);
                            }
                            cx.notify();
                        });
                    }),
                    on_open_in_terminal: Some(std::rc::Rc::new(Box::new(
                        move |target, window, cx| {
                            e_st_term.update(cx, |ws, cx| {
                                let artifact_to_open = ws.agent_stage.active_step().and_then(|s| {
                                    if let AgentStageKind::Artifact { artifact_id, .. } = &s.kind {
                                        Some(artifact_id.clone())
                                    } else {
                                        None
                                    }
                                });
                                ws.set_agent_view_mode(false, cx);
                                ws.show_layout_popover = false;
                                if let Some(aid) = artifact_to_open {
                                    ws.open_artifact(aid, window, cx);
                                } else {
                                    ws.open_stock_tab(target, Some(StockSubTab::Chart), window, cx);
                                }
                            });
                        },
                    ))),
                    on_open_artifact: std::rc::Rc::new(Box::new(
                        move |aid, title, kind, sym, cx| {
                            e_st_art.update(cx, |ws, cx| {
                                ws.focus_and_load_stage_artifact(aid, title, kind, sym, cx);
                            });
                        },
                    )),
                    on_retry_artifact: std::rc::Rc::new(Box::new(move |aid, cx| {
                        e_st_retry_art.update(cx, |ws, cx| {
                            let hint = ws.lookup_artifact_title_hint(&aid);
                            ws.load_stage_artifact(aid, hint, true, cx);
                        });
                    })),
                    on_select_session: std::rc::Rc::new(Box::new(move |sid, cx| {
                        e_st_session.update(cx, |ws, cx| {
                            ws.restore_history_session(sid, cx);
                        });
                    })),
                    on_trigger_skill: std::rc::Rc::new(Box::new(move |skill_id, prompt, cx| {
                        e_st_skill.update(cx, |ws, cx| {
                            ws.trigger_agent_prompt(prompt, Some(skill_id), cx);
                        });
                    })),
                    on_tool_json_action: std::rc::Rc::new(Box::new(
                        move |step_id, action, cx| {
                            e_st_tool_json.update(cx, |ws, cx| {
                                if ws.agent_stage.handle_tool_json_action(&step_id, action) {
                                    cx.notify();
                                }
                            });
                        },
                    )),
                    on_tool_args_json_action: std::rc::Rc::new(Box::new(
                        move |step_id, action, cx| {
                            e_st_tool_args_json.update(cx, |ws, cx| {
                                if ws
                                    .agent_stage
                                    .handle_tool_args_json_action(&step_id, action)
                                {
                                    cx.notify();
                                }
                            });
                        },
                    )),
                    on_resolve_approval: std::rc::Rc::new(Box::new(move |aid, decision, cx| {
                        e_st_ap.update(cx, |ws, cx| {
                            ws.resolve_pending_approval(aid, decision, cx);
                        });
                    })),
                    artifact_actions: artifact_view::ArtifactViewActions {
                        on_select_evidence: std::rc::Rc::new(Box::new(move |ev_id, cx| {
                            e_av_sel_ev.update(cx, |ws, cx| {
                                ws.agent_stage.select_artifact_evidence(ev_id);
                                cx.notify();
                            });
                        })),
                        on_explain_evidence: std::rc::Rc::new(Box::new(
                            move |ev_id, force, cx| {
                                e_av_exp_ev.update(cx, |ws, cx| {
                                    ws.explain_stage_evidence(ev_id, force, cx);
                                });
                            },
                        )),
                        on_batch_explain: Box::new(move |cx| {
                            e_av_batch.update(cx, |ws, cx| {
                                ws.batch_explain_stage_evidences(cx);
                            });
                        }),
                        on_jump_to_source: std::rc::Rc::new(Box::new(
                            move |sym, endpoint, window, cx| {
                                e_av_jump.update(cx, |ws, cx| {
                                    ws.set_agent_view_mode(false, cx);
                                    ws.jump_to_evidence_source(sym, endpoint, window, cx);
                                });
                            },
                        )),
                        on_export_markdown: Box::new(move |cx| {
                            e_av_export.update(cx, |ws, cx| {
                                ws.export_stage_artifact_markdown(cx);
                            });
                        }),
                        on_ask_agent: std::rc::Rc::new(Box::new(move |prompt, cx| {
                            e_av_ask.update(cx, |ws, cx| {
                                ws.trigger_agent_prompt(prompt, None, cx);
                            });
                        })),
                        on_json_action: std::rc::Rc::new(Box::new(move |action, cx| {
                            e_av_json.update(cx, |ws, cx| {
                                ws.agent_stage.handle_artifact_json_action(action);
                                cx.notify();
                            });
                        })),
                        on_series_hover: std::rc::Rc::new(Box::new(move |ev, cx| {
                            e_av_hover.update(cx, |ws, cx| {
                                if ws.agent_stage.handle_artifact_series_hover(ev) {
                                    cx.notify();
                                }
                            });
                        })),
                        on_select_supporting: std::rc::Rc::new(Box::new(move |sup_id, cx| {
                            e_av_sup.update(cx, |ws, cx| {
                                ws.agent_stage.select_artifact_supporting(sup_id);
                                cx.notify();
                            });
                        })),
                        on_select_sub_tab: std::rc::Rc::new(Box::new(move |tab, cx| {
                            e_av_subtab.update(cx, |ws, cx| {
                                ws.agent_stage.set_artifact_sub_tab(tab);
                                cx.notify();
                            });
                        })),
                    },
                },
            );

            div()
                .size_full()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .child(
                    div()
                        .w(px(self.agent_view_chat_width))
                        .flex_shrink_0()
                        .h_full()
                        .min_h_0()
                        .overflow_hidden()
                        .bg(theme::bg_root())
                        .child(agent_panel_inner),
                )
                .child(split_resize_handle)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .min_h_0()
                        .overflow_hidden()
                        .bg(theme::bg_root())
                        .child(stage_el),
                )
        } else {
            let right_panel_el = theme::sidebar_transition(
                ("right-sidebar-anim", self.right_sidebar_anim_seq),
                self.show_agent_panel,
                self.right_sidebar_anim_seq,
                self.right_sidebar_width,
                agent_panel_inner,
            );

            let left_dragging = self
                .sidebar_resize_drag
                .is_some_and(|d| d.side == ActiveResizeSide::Left);
            let right_dragging = self
                .sidebar_resize_drag
                .is_some_and(|d| d.side == ActiveResizeSide::Right);

            let e_drag_left = entity.clone();
            let left_resize_handle = div()
                .id("resize-left-sidebar")
                .w(px(5.0))
                .h_full()
                .flex_shrink_0()
                .cursor_col_resize()
                .flex()
                .items_center()
                .justify_center()
                .group("left-sash")
                .tooltip(|window, cx| {
                    Tooltip::new("左右拖拽调整宽度，双击恢复默认宽度").build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                    e_drag_left.update(cx, |ws, cx| {
                        ws.left_sidebar_anim_seq = 0;
                        if ev.click_count >= 2 {
                            ws.left_sidebar_width = LEFT_SIDEBAR_DEFAULT_W;
                            ws.sidebar_resize_drag = None;
                        } else {
                            ws.sidebar_resize_drag = Some(SidebarResizeDrag {
                                side: ActiveResizeSide::Left,
                                start_mouse_x: f32::from(ev.position.x),
                                start_width: ws.left_sidebar_width,
                            });
                        }
                        cx.notify();
                    });
                })
                .child(
                    div()
                        .w(px(2.0))
                        .h_full()
                        .bg(if left_dragging {
                            theme::border_focus()
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .group_hover("left-sash", |s| s.bg(theme::border_focus())),
                );

            let e_drag_right = entity.clone();
            let right_resize_handle = div()
                .id("resize-right-sidebar")
                .w(px(5.0))
                .h_full()
                .flex_shrink_0()
                .cursor_col_resize()
                .flex()
                .items_center()
                .justify_center()
                .group("right-sash")
                .tooltip(|window, cx| {
                    Tooltip::new("左右拖拽调整宽度，双击恢复默认宽度").build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                    e_drag_right.update(cx, |ws, cx| {
                        ws.right_sidebar_anim_seq = 0;
                        if ev.click_count >= 2 {
                            ws.right_sidebar_width = RIGHT_SIDEBAR_DEFAULT_W;
                            ws.sidebar_resize_drag = None;
                        } else {
                            ws.sidebar_resize_drag = Some(SidebarResizeDrag {
                                side: ActiveResizeSide::Right,
                                start_mouse_x: f32::from(ev.position.x),
                                start_width: ws.right_sidebar_width,
                            });
                        }
                        cx.notify();
                    });
                })
                .child(
                    div()
                        .w(px(2.0))
                        .h_full()
                        .bg(if right_dragging {
                            theme::border_focus()
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .group_hover("right-sash", |s| s.bg(theme::border_focus())),
                );

            let mut row = div()
                .size_full()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .child(left_sidebar_el);
            if self.show_left_sidebar {
                row = row.child(left_resize_handle);
            }
            row = row.child(center_pane);
            if self.show_agent_panel {
                row = row.child(right_resize_handle);
            }
            row.child(right_panel_el)
        };

        let mut workspace_shell = div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(theme::mode_switch_transition(
                ("workspace-mode-anim", self.agent_view_anim_seq),
                self.agent_view_anim_seq,
                workspace_row,
            ));
        if (!self.agent_view_mode && self.show_layout_popover) || self.show_kernel_popover {
            let e_dismiss = entity.clone();
            workspace_shell = workspace_shell.child(
                div()
                    .id("workspace-popover-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        e_dismiss.update(cx, |ws, cx| {
                            ws.show_layout_popover = false;
                            ws.show_kernel_popover = false;
                            cx.notify();
                        });
                    }),
            );
        }
        if !self.agent_view_mode && self.show_layout_popover {
            workspace_shell = workspace_shell.child(self.render_layout_popover(&entity, cx));
        }

        let e_esc = entity.clone();
        let e_move = entity.clone();
        let e_up = entity.clone();
        let mut root = div()
            .size_full()
            .relative()
            .bg(theme::bg_root())
            .flex()
            .flex_col()
            .drag_over::<ExternalPaths>(|style, _, _, _| {
                style.border_2().border_color(theme::border_focus())
            })
            .on_drop(cx.listener(|ws, paths: &ExternalPaths, _window, cx| {
                ws.import_local_paths(paths.paths().to_vec(), cx);
            }))
            .when(self.sidebar_resize_drag.is_some(), |el| {
                el.cursor_col_resize()
            })
            .on_mouse_move(move |ev: &MouseMoveEvent, window, cx| {
                e_move.update(cx, |ws, cx| {
                    let Some(drag) = ws.sidebar_resize_drag else {
                        return;
                    };
                    if ev.pressed_button != Some(MouseButton::Left) {
                        ws.sidebar_resize_drag = None;
                        cx.notify();
                        return;
                    }
                    let dx = f32::from(ev.position.x) - drag.start_mouse_x;
                    let win_w: f32 = window.viewport_size().width.into();
                    match drag.side {
                        ActiveResizeSide::Left => {
                            let other_w = if ws.show_agent_panel {
                                ws.right_sidebar_width
                            } else {
                                0.0
                            };
                            let max_w = LEFT_SIDEBAR_MAX_W
                                .min((win_w - other_w - CENTER_PANE_MIN_W).max(LEFT_SIDEBAR_MIN_W));
                            let next = (drag.start_width + dx)
                                .round()
                                .clamp(LEFT_SIDEBAR_MIN_W, max_w);
                            if (ws.left_sidebar_width - next).abs() >= 2.0 {
                                ws.left_sidebar_width = next;
                                cx.notify();
                            }
                        }
                        ActiveResizeSide::Right => {
                            let other_w = if ws.show_left_sidebar {
                                ws.left_sidebar_width
                            } else {
                                0.0
                            };
                            let max_w = RIGHT_SIDEBAR_MAX_W.min(
                                (win_w - other_w - CENTER_PANE_MIN_W).max(RIGHT_SIDEBAR_MIN_W),
                            );
                            let next = (drag.start_width - dx)
                                .round()
                                .clamp(RIGHT_SIDEBAR_MIN_W, max_w);
                            if (ws.right_sidebar_width - next).abs() >= 2.0 {
                                ws.right_sidebar_width = next;
                                cx.notify();
                            }
                        }
                        ActiveResizeSide::AgentViewSplit => {
                            let max_w = AGENT_VIEW_CHAT_MAX_W.min(
                                (win_w - AGENT_STAGE_MIN_W - 5.0).max(AGENT_VIEW_CHAT_MIN_W),
                            );
                            let next = (drag.start_width + dx)
                                .round()
                                .clamp(AGENT_VIEW_CHAT_MIN_W, max_w);
                            if (ws.agent_view_chat_width - next).abs() >= 2.0 {
                                ws.agent_view_chat_width = next;
                                cx.notify();
                            }
                        }
                    }
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                e_up.update(cx, |ws, cx| {
                    if ws.sidebar_resize_drag.take().is_some() {
                        cx.notify();
                    }
                });
            })
            .on_key_down(move |ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key.as_str().eq_ignore_ascii_case("escape") {
                    e_esc.update(cx, |ws, cx| {
                        if ws.show_layout_popover {
                            ws.show_layout_popover = false;
                            cx.notify();
                        } else if ws.show_kernel_popover {
                            ws.show_kernel_popover = false;
                            cx.notify();
                        } else if ws.show_model_picker {
                            ws.show_model_picker = false;
                            cx.notify();
                        } else if ws.show_usage_popover {
                            ws.show_usage_popover = false;
                            cx.notify();
                        } else if ws.show_history_drawer {
                            ws.show_history_drawer = false;
                            cx.notify();
                        } else if let Some(stock_panel) = ws
                            .open_panels
                            .get(&TabKey::Stock(ws.active_symbol.clone()))
                            .cloned()
                        {
                            stock_panel.update(cx, |panel, cx| {
                                panel.clear_inspected_cell(cx);
                            });
                        }
                    });
                }
            })
            .map(|this| match window.window_decorations() {
                Decorations::Client { .. } => this.child(
                    TitleBar::new()
                        .h(px(42.0))
                        .bg(theme::bg_sidebar())
                        .border_color(theme::border_subtle())
                        .on_close_window(|_, window, cx| {
                            window.remove_window();
                            cx.quit();
                        })
                        .child(top_command_bar),
                ),
                Decorations::Server => this.child(
                    div()
                        .h(px(42.0))
                        .px_3()
                        .overflow_hidden()
                        .bg(theme::bg_sidebar())
                        .border_b_1()
                        .border_color(theme::border_subtle())
                        .child(top_command_bar),
                ),
            })
            .child(workspace_shell)
            .child(status_bar);

        if self.show_kernel_popover {
            root = root.child(self.render_kernel_popover(&entity));
        }

        root
    }
}

impl FolioWorkspace {
    fn render_top_command_bar(&self, entity: &Entity<Self>) -> impl IntoElement {
        let region = self.active_market_region();
        let market_badge = format!(
            "{} · {}",
            region.label_zh(),
            if region.is_red_up() {
                "红涨"
            } else {
                "绿涨"
            }
        );
        let is_mock = self.services.finance.is_mock_mode();
        let is_dark = theme::is_dark();

        let center_company = localized_display_name(&self.active_symbol)
            .map(str::to_string)
            .or_else(|| self.current_profile().map(|p| p.company_name.clone()))
            .unwrap_or_else(|| self.active_symbol.clone());
        let center_meta = self.current_profile().and_then(|p| {
            let mut parts = Vec::new();
            if let Some(sec) = p.sector.as_deref().filter(|s| !s.is_empty()) {
                parts.push(sec.to_string());
            }
            if let Some(ex) = p.exchange.as_deref().filter(|s| !s.is_empty()) {
                parts.push(ex.to_string());
            }
            (!parts.is_empty()).then(|| parts.join(" · "))
        });

        let active_model_short = self
            .active_llm_cfg
            .as_ref()
            .map(|c| c.model.as_str())
            .unwrap_or("folio-mock-analyst-v1")
            .to_string();
        let agent_center_title = self
            .agent_stage
            .session_title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.agent_plan
                    .as_ref()
                    .map(|p| p.goal.as_str())
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or("Agent 工作台")
            .to_string();
        let agent_step_badge = self
            .agent_stage
            .active_step()
            .map(|step| format!("步骤 {} · {}", step.index, step.short_label));

        let e_left = entity.clone();
        let e_views = entity.clone();
        let e_refresh = entity.clone();
        let e_theme = entity.clone();
        let e_settings = entity.clone();
        let e_agent = entity.clone();
        let e_mode_switch = entity.clone();
        let settings_open =
            !self.agent_view_mode && self.visible_panel_keys.contains_key(&TabKey::Settings);

        let left_group = if self.agent_view_mode {
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2p5()
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_primary())
                                .child("Folio"),
                        ),
                )
                .child(
                    div()
                        .px_2p5()
                        .py_1()
                        .rounded_lg()
                        .bg(theme::bg_surface())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .child(if self.agent_running {
                            Spinner::new()
                                .with_size(Size::XSmall)
                                .color(theme::accent_text())
                                .into_any_element()
                        } else {
                            theme::icon_xs(IconName::Cpu, theme::accent_text()).into_any_element()
                        })
                        .child(
                            div()
                                .max_w(px(220.0))
                                .font_weight(FontWeight::MEDIUM)
                                .font_family(theme::mono_font())
                                .text_color(theme::text_secondary())
                                .truncate()
                                .child(active_model_short),
                        ),
                )
        } else {
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2p5()
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                })
                .child(
                    div()
                        .id("top-toggle-left")
                        .size(px(28.0))
                        .rounded_lg()
                        .cursor_pointer()
                        .bg(if self.show_left_sidebar {
                            theme::accent_bg()
                        } else {
                            theme::bg_surface()
                        })
                        .border_1()
                        .border_color(if self.show_left_sidebar {
                            theme::border_focus()
                        } else {
                            theme::border_subtle()
                        })
                        .hover(|s| s.bg(theme::bg_hover()))
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(move |_, _, cx| {
                            e_left.update(cx, |ws, cx| {
                                ws.show_left_sidebar = !ws.show_left_sidebar;
                                ws.left_sidebar_anim_seq =
                                    ws.left_sidebar_anim_seq.wrapping_add(1).max(1);
                                cx.notify();
                            });
                        })
                        .tooltip(|window, cx| {
                            Tooltip::new("展开或收起左侧自选股与研究产物栏").build(window, cx)
                        })
                        .child(theme::panel_left_icon(
                            self.show_left_sidebar,
                            14.0,
                            if self.show_left_sidebar {
                                theme::accent_text()
                            } else {
                                theme::text_secondary()
                            },
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_primary())
                                .child("Folio"),
                        ),
                )
                .child(
                    div()
                        .px_2p5()
                        .py_1()
                        .rounded_lg()
                        .bg(theme::bg_surface())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .font_family(theme::mono_font())
                                .text_color(theme::text_primary())
                                .child(self.active_symbol.clone()),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .px_1p5()
                                .py(px(1.0))
                                .rounded_full()
                                .bg(theme::accent_bg())
                                .text_color(theme::accent_text())
                                .child(market_badge),
                        )
                        .when(is_mock, |el| {
                            el.child(
                                div()
                                    .whitespace_nowrap()
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_full()
                                    .bg(theme::bg_elevated())
                                    .text_color(theme::text_muted())
                                    .child("演示"),
                            )
                        }),
                )
        };

        let center_group = if self.agent_view_mode {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .truncate()
                        .child(agent_center_title),
                )
                .when_some(agent_step_badge, |el, badge| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px_2()
                            .py(px(2.0))
                            .rounded_full()
                            .bg(theme::accent_bg())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .text_xs()
                            .font_family(theme::mono_font())
                            .text_color(theme::accent_text())
                            .child(badge),
                    )
                })
        } else {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_baseline()
                .justify_center()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_primary())
                        .truncate()
                        .child(center_company),
                )
                .when_some(center_meta, |el, meta| {
                    el.child(
                        div()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .truncate()
                            .child(meta),
                    )
                })
        };

        let mut right_group = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1p5()
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
            });

        if !self.agent_view_mode {
            right_group = right_group
                .child(
                    div()
                        .id("top-views-popover")
                        .whitespace_nowrap()
                        .px_2p5()
                        .py_1()
                        .rounded_lg()
                        .cursor_pointer()
                        .bg(if self.show_layout_popover {
                            theme::accent_bg()
                        } else {
                            theme::bg_surface()
                        })
                        .border_1()
                        .border_color(if self.show_layout_popover {
                            theme::border_focus()
                        } else {
                            theme::border_subtle()
                        })
                        .hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong()))
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_xs()
                        .text_color(if self.show_layout_popover {
                            theme::accent_text()
                        } else {
                            theme::text_secondary()
                        })
                        .on_click(move |_, _, cx| {
                            e_views.update(cx, |ws, cx| {
                                ws.show_layout_popover = !ws.show_layout_popover;
                                if ws.show_layout_popover {
                                    ws.show_kernel_popover = false;
                                }
                                cx.notify();
                            });
                        })
                        .tooltip(|window, cx| {
                            Tooltip::new("打开工作区视图与分屏布局管理").build(window, cx)
                        })
                        .child(theme::icon_xs(
                            IconName::LayoutGrid,
                            if self.show_layout_popover {
                                theme::accent_text()
                            } else {
                                theme::text_secondary()
                            },
                        ))
                        .child("视图"),
                )
                .child(
                    div()
                        .id("top-refresh-data")
                        .whitespace_nowrap()
                        .px_2p5()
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
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .on_click(move |_, _, cx| {
                            e_refresh.update(cx, |ws, cx| {
                                ws.force_refresh_active_and_watchlist(cx);
                            });
                        })
                        .tooltip(|window, cx| {
                            Tooltip::new("强制刷新当前标的与自选股最新行情，并增量同步 K 线")
                                .build(window, cx)
                        })
                        .child(theme::icon_xs(IconName::RefreshCw, theme::text_secondary()))
                        .child("刷新"),
                );
        }

        right_group = right_group
            .child(
                div()
                    .id("top-toggle-theme")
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
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .on_click(move |_, _, cx| {
                        e_theme.update(cx, |_, cx| {
                            theme::toggle_theme_mode(cx);
                            cx.notify();
                        });
                    })
                    .tooltip(|window, cx| {
                        Tooltip::new("切换深色终端主题与浅色研报主题").build(window, cx)
                    })
                    .child(theme::icon_xs(
                        if is_dark {
                            IconName::Sun
                        } else {
                            IconName::Moon
                        },
                        theme::text_secondary(),
                    ))
                    .child(if is_dark { "浅色" } else { "暗色" }),
            )
            .child(
                div()
                    .id("top-settings-btn")
                    .whitespace_nowrap()
                    .px_2p5()
                    .py_1()
                    .rounded_lg()
                    .cursor_pointer()
                    .bg(if settings_open {
                        theme::accent_bg()
                    } else {
                        theme::bg_surface()
                    })
                    .border_1()
                    .border_color(if settings_open {
                        theme::border_focus()
                    } else {
                        theme::border_subtle()
                    })
                    .hover(|s| s.bg(theme::bg_hover()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(if settings_open {
                        theme::accent_text()
                    } else {
                        theme::text_secondary()
                    })
                    .on_click(move |_, window, cx| {
                        e_settings.update(cx, |ws, cx| {
                            ws.set_agent_view_mode(false, cx);
                            ws.open_settings(None, window, cx);
                        });
                    })
                    .tooltip(|window, cx| {
                        Tooltip::new("打开数据源、模型供应商、Python 沙箱与本地缓存设置")
                            .build(window, cx)
                    })
                    .child(theme::icon_xs(
                        IconName::Settings,
                        if settings_open {
                            theme::accent_text()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child("设置"),
            );

        if !self.agent_view_mode {
            right_group = right_group.child(
                div()
                    .id("top-toggle-agent")
                    .whitespace_nowrap()
                    .px_2p5()
                    .py_1()
                    .rounded_lg()
                    .cursor_pointer()
                    .bg(if self.show_agent_panel {
                        theme::accent_bg()
                    } else {
                        theme::bg_surface()
                    })
                    .border_1()
                    .border_color(if self.show_agent_panel {
                        theme::border_focus()
                    } else {
                        theme::border_subtle()
                    })
                    .hover(|s| s.bg(theme::bg_hover()))
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(if self.show_agent_panel {
                        theme::accent_text()
                    } else {
                        theme::text_secondary()
                    })
                    .on_click(move |_, _, cx| {
                        e_agent.update(cx, |ws, cx| {
                            ws.show_agent_panel = !ws.show_agent_panel;
                            ws.right_sidebar_anim_seq =
                                ws.right_sidebar_anim_seq.wrapping_add(1).max(1);
                            cx.notify();
                        });
                    })
                    .tooltip(|window, cx| {
                        Tooltip::new("展开或收起右侧 Folio 投研智能体面板").build(window, cx)
                    })
                    .child(if self.agent_running {
                        Spinner::new()
                            .with_size(Size::XSmall)
                            .color(theme::accent_text())
                            .into_any_element()
                    } else {
                        theme::panel_right_icon(
                            self.show_agent_panel,
                            12.0,
                            if self.show_agent_panel {
                                theme::accent_text()
                            } else {
                                theme::text_secondary()
                            },
                        )
                        .into_any_element()
                    })
                    .child("智能体"),
            );
        }

        right_group = right_group
            .child(
                div()
                    .w(px(1.0))
                    .h(px(16.0))
                    .mx_0p5()
                    .flex_shrink_0()
                    .bg(theme::border_subtle()),
            )
            .child(
                Switch::new("top-agent-view-switch")
                    .small()
                    .checked(self.agent_view_mode)
                    .color(theme::accent_primary())
                    .label("Agent 视图")
                    .label_side(Side::Left)
                    .tooltip("切换行情终端视图与全宽 Agent 对话工作台视图")
                    .on_click(move |checked, _, cx| {
                        let enabled = *checked;
                        e_mode_switch.update(cx, |ws, cx| {
                            ws.set_agent_view_mode(enabled, cx);
                        });
                    }),
            );

        div()
            .w_full()
            .h_full()
            .min_w_0()
            .pr_2()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(left_group)
            .child(center_group)
            .child(right_group)
    }

    fn render_left_sidebar(&self, entity: &Entity<Self>) -> impl IntoElement + use<> {
        let mut left_sidebar = div()
            .w_full()
            .min_w_0()
            .h_full()
            .bg(theme::bg_sidebar())
            .border_r_1()
            .border_color(theme::border_subtle())
            .flex()
            .flex_col();

        // 分段切换按钮：自选股 / 产物
        let e_wl = entity.clone();
        let e_rs = entity.clone();
        let is_wl = self.sidebar_section == SidebarSection::Watchlist;
        left_sidebar = left_sidebar.child(
            div()
                .p_2()
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(
                    div()
                        .p_1()
                        .rounded_lg()
                        .bg(theme::bg_root())
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id("seg-watchlist")
                                .flex_1()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .font_weight(if is_wl {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .bg(if is_wl {
                                    theme::accent_bg()
                                } else {
                                    theme::bg_root()
                                })
                                .border_1()
                                .border_color(if is_wl {
                                    theme::border_focus()
                                } else {
                                    theme::bg_root()
                                })
                                .hover(|s| s.bg(theme::bg_hover()))
                                .active(|s| s.bg(theme::bg_active_tab()))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_1()
                                .text_xs()
                                .text_color(if is_wl {
                                    theme::accent_text()
                                } else {
                                    theme::text_muted()
                                })
                                .on_click(move |_, _, cx| {
                                    e_wl.update(cx, |ws, cx| {
                                        ws.sidebar_section = SidebarSection::Watchlist;
                                        cx.notify();
                                    });
                                })
                                .child(theme::icon_xs(
                                    IconName::TrendingUp,
                                    if is_wl {
                                        theme::accent_text()
                                    } else {
                                        theme::text_muted()
                                    },
                                ))
                                .child("自选股"),
                        )
                        .child(
                            div()
                                .id("seg-research")
                                .flex_1()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .font_weight(if !is_wl {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .bg(if !is_wl {
                                    theme::accent_bg()
                                } else {
                                    theme::bg_root()
                                })
                                .border_1()
                                .border_color(if !is_wl {
                                    theme::border_focus()
                                } else {
                                    theme::bg_root()
                                })
                                .hover(|s| s.bg(theme::bg_hover()))
                                .active(|s| s.bg(theme::bg_active_tab()))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_1()
                                .text_xs()
                                .text_color(if !is_wl {
                                    theme::accent_text()
                                } else {
                                    theme::text_muted()
                                })
                                .on_click(move |_, _, cx| {
                                    e_rs.update(cx, |ws, cx| {
                                        ws.sidebar_section = SidebarSection::Research;
                                        cx.notify();
                                    });
                                })
                                .child(theme::icon_xs(
                                    IconName::Bookmark,
                                    if !is_wl {
                                        theme::accent_text()
                                    } else {
                                        theme::text_muted()
                                    },
                                ))
                                .child(format!("报告 ({})", self.report_bundles.len())),
                        ),
                ),
        );

        let mut sidebar_scroll = div()
            .id("left-sidebar-scroll")
            .flex_1()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .when(!is_wl, |el| {
                el.p_2().pr(px(theme::SCROLLBAR_GUTTER_PX)).gap_1p5()
            });

        if is_wl {
            let e_add = entity.clone();
            let e_scan = entity.clone();
            sidebar_scroll = sidebar_scroll
                .child(
                    div()
                        .p_2()
                        .pr(px(theme::SCROLLBAR_GUTTER_PX))
                        .border_b_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(div().flex_1().min_w_0().child(
                            gpui_kit::component::input::Input::new(&self.watchlist_add_input),
                        ))
                        .child(
                            div()
                                .id("btn-add-wl")
                                .size(px(28.0))
                                .flex_shrink_0()
                                .rounded_lg()
                                .cursor_pointer()
                                .bg(theme::bg_elevated())
                                .border_1()
                                .border_color(theme::border_strong())
                                .hover(|s| s.bg(theme::bg_hover()))
                                .active(|s| s.bg(theme::bg_active_tab()))
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(move |_, window, cx| {
                                    e_add.update(cx, |ws, cx| ws.add_watchlist_symbol(window, cx));
                                })
                                .child(theme::icon_xs(IconName::Plus, theme::text_primary())),
                        ),
                )
                .child(
                    div()
                        .pl_2()
                        .pr(px(theme::SCROLLBAR_GUTTER_PX))
                        .py_1p5()
                        .border_b_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .gap_1()
                        .children(
                            [
                                MarketFilter::All,
                                MarketFilter::Us,
                                MarketFilter::Hk,
                                MarketFilter::Cn,
                            ]
                            .into_iter()
                            .map(|filter| {
                                let is_sel = self.market_filter == filter;
                                let e_f = entity.clone();
                                div()
                                    .id(("wl-filter", filter as usize))
                                    .flex_1()
                                    .py_0p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_center()
                                    .text_xs()
                                    .font_weight(if is_sel {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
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
                                    .text_color(if is_sel {
                                        theme::accent_text()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .active(|s| s.bg(theme::bg_active_tab()))
                                    .on_click(move |_, window, cx| {
                                        e_f.update(cx, |ws, cx| {
                                            ws.market_filter = filter;
                                            if filter != MarketFilter::All
                                                && !filter.matches(ws.active_market_region())
                                            {
                                                let next_sym = ws
                                                    .watchlist
                                                    .iter()
                                                    .find(|item| {
                                                        let quote = ws.quotes.get(&item.symbol);
                                                        let ex = item.exchange.as_deref().or_else(
                                                            || {
                                                                quote.and_then(|q| {
                                                                    q.exchange.as_deref()
                                                                })
                                                            },
                                                        );
                                                        let region = MarketRegion::detect(
                                                            &item.symbol,
                                                            ex,
                                                            None,
                                                        );
                                                        filter.matches(region)
                                                    })
                                                    .map(|item| item.symbol.clone());
                                                if let Some(sym) = next_sym {
                                                    ws.select_symbol(sym, window, cx);
                                                    return;
                                                }
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .child(filter.label())
                            }),
                        ),
                )
                .child(
                    div()
                        .pl_2()
                        .pr(px(theme::SCROLLBAR_GUTTER_PX))
                        .py_1p5()
                        .border_b_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .truncate()
                                .child("自选股异动快扫"),
                        )
                        .child(
                            div()
                                .id("btn-wl-fast-scan")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .h(px(24.0))
                                .px_2()
                                .rounded_full()
                                .cursor_pointer()
                                .bg(theme::button_surface())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .hover(|s| {
                                    s.bg(theme::button_surface_hover())
                                        .border_color(theme::border_strong())
                                })
                                .active(|s| s.bg(theme::button_surface_active()))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(theme::text_primary())
                                .on_click(move |_, window, cx| {
                                    e_scan.update(cx, |ws, cx| {
                                        ws.run_watchlist_fast_scan(window, cx);
                                    });
                                })
                                .tooltip(|window, cx| {
                                    Tooltip::new(
                                        "用高速轻量模型并发扫描自选股行情与新闻，生成一句话归因简报",
                                    )
                                    .build(window, cx)
                                })
                                .child(if self.watchlist_scanning {
                                    Spinner::new()
                                        .with_size(Size::XSmall)
                                        .color(theme::accent_text())
                                        .into_any_element()
                                } else {
                                    theme::icon_xs(IconName::Activity, theme::accent_text())
                                        .into_any_element()
                                })
                                .child(if self.watchlist_scanning {
                                    "巡检中..."
                                } else {
                                    "一键巡检"
                                }),
                        ),
                )
                .child(
                    div()
                        .pl_2p5()
                        .pr(px(theme::SCROLLBAR_GUTTER_PX))
                        .py_1()
                        .bg(theme::bg_root())
                        .border_b_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(div().flex_1().min_w_0().child("名称/代码"))
                        .child(
                            div()
                                .w(px(74.0))
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_right()
                                .child("最新价"),
                        )
                        .child(
                            div()
                                .w(px(60.0))
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_right()
                                .child("涨跌幅"),
                        )
                        .child(div().w(px(18.0)).flex_shrink_0()),
                );

            let quick_syms: &[&str] = match self.market_filter {
                MarketFilter::All => &[],
                MarketFilter::Us => &["NVDA", "AAPL", "MSFT"],
                MarketFilter::Hk => &["0700.HK", "9988.HK", "3690.HK", "1810.HK"],
                MarketFilter::Cn => &[
                    "600519.SS",
                    "601318.SS",
                    "600036.SS",
                    "601398.SS",
                    "300750.SZ",
                ],
            };

            let filtered_watchlist: Vec<(usize, &_)> = self
                .watchlist
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    let quote = self.quotes.get(&item.symbol);
                    let exchange = item
                        .exchange
                        .as_deref()
                        .or_else(|| quote.and_then(|q| q.exchange.as_deref()));
                    let region = MarketRegion::detect(&item.symbol, exchange, None);
                    self.market_filter.matches(region)
                })
                .collect();

            if filtered_watchlist.is_empty() {
                let filter_label = self.market_filter.label();
                let e_seed = entity.clone();

                sidebar_scroll = sidebar_scroll.child(
                    div()
                        .m_2()
                        .p_3()
                        .rounded_lg()
                        .bg(theme::bg_surface())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(if self.watchlist.is_empty() {
                                    "自选股列表为空".to_string()
                                } else {
                                    format!("当前「{filter_label}」自选为空")
                                }),
                        )
                        .child(div().text_xs().text_color(theme::text_muted()).child(
                            "支持美股（NVDA）、港股（0700.HK）、A股（600519.SS / 601318.SS）。",
                        ))
                        .when(!quick_syms.is_empty(), |el| {
                            let syms: Vec<String> =
                                quick_syms.iter().map(|s| (*s).to_string()).collect();
                            let btn_label = format!("一键添加{}示例标的", filter_label);
                            el.child(
                                div()
                                    .id("btn-seed-market-sample")
                                    .mt_1()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded_lg()
                                    .cursor_pointer()
                                    .bg(theme::accent_primary())
                                    .hover(|s| s.bg(theme::accent_hover()))
                                    .active(|s| s.bg(theme::accent_active()))
                                    .text_center()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::accent_on_fill())
                                    .on_click(move |_, window, cx| {
                                        let syms_batch = syms.clone();
                                        e_seed.update(cx, |ws, cx| {
                                            ws.add_watchlist_batch(syms_batch, true, window, cx);
                                        });
                                    })
                                    .child(btn_label),
                            )
                        }),
                );
            } else {
                let mut wl_list = div()
                    .w_full()
                    .min_w_0()
                    .px_2()
                    .py_1p5()
                    .pr(px(theme::SCROLLBAR_GUTTER_PX))
                    .flex()
                    .flex_col()
                    .gap_1();
                for (idx, item) in filtered_watchlist {
                    let is_active = item.symbol == self.active_symbol;
                    let quote = self.quotes.get(&item.symbol);
                    let exchange = item
                        .exchange
                        .as_deref()
                        .or_else(|| quote.and_then(|q| q.exchange.as_deref()));
                    let row_region = MarketRegion::detect(&item.symbol, exchange, None);
                    let row_tag = MarketRegion::short_tag(&item.symbol, exchange, None);
                    let row_cur = row_region.default_currency_symbol();
                    let display_label = localized_display_name(&item.symbol)
                        .or(item.display_name.as_deref())
                        .unwrap_or(&item.symbol)
                        .to_string();
                    let price_str = quote
                        .map(|q| format!("{row_cur}{:.2}", q.price))
                        .unwrap_or_else(|| theme::EMPTY_VALUE.to_string());
                    let chg_pct = quote.and_then(|q| q.change_percent).unwrap_or(0.0);
                    let is_up = chg_pct >= 0.0;
                    let chg_prefix = if is_up { "▲" } else { "▼" };
                    let sym = item.symbol.clone();
                    let sym_del = item.symbol.clone();
                    let note_opt = self.watchlist_notes.get(&item.symbol).cloned();
                    let e = entity.clone();
                    let e_del = entity.clone();

                    wl_list = wl_list.child(
                        div()
                            .id(("wl-row", idx))
                            .w_full()
                            .min_w_0()
                            .px_2p5()
                            .py_2()
                            .rounded_lg()
                            .cursor_pointer()
                            .bg(if is_active {
                                theme::accent_bg()
                            } else {
                                theme::bg_surface()
                            })
                            .border_1()
                            .border_color(if is_active {
                                theme::border_focus()
                            } else {
                                theme::border_subtle()
                            })
                            .hover(move |s| {
                                s.bg(if is_active {
                                    theme::accent_bg()
                                } else {
                                    theme::bg_hover()
                                })
                                .border_color(if is_active {
                                    theme::border_focus()
                                } else {
                                    theme::border_strong()
                                })
                            })
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .on_click(move |_, window, cx| {
                                e.update(cx, |ws, cx| ws.select_symbol(sym.clone(), window, cx));
                            })
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(if is_active {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(theme::text_primary())
                                                    .truncate()
                                                    .child(item.symbol.clone()),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .px_1()
                                                            .py(px(1.0))
                                                            .rounded_full()
                                                            .bg(theme::bg_elevated())
                                                            .font_family(theme::mono_font())
                                                            .text_xs()
                                                            .text_color(theme::text_muted())
                                                            .child(row_tag),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .text_xs()
                                                            .text_color(theme::text_muted())
                                                            .truncate()
                                                            .child(display_label),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w(px(74.0))
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .text_right()
                                            .text_color(theme::text_primary())
                                            .child(price_str),
                                    )
                                    .child(
                                        div()
                                            .w(px(60.0))
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_xs()
                                            .font_family(theme::mono_font())
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_right()
                                            .text_color(if is_up {
                                                theme::market_gain_color(row_region)
                                            } else {
                                                theme::market_loss_color(row_region)
                                            })
                                            .child(format!("{chg_prefix}{chg_pct:+.2}%")),
                                    )
                                    .child(
                                        div()
                                            .id(("wl-del", idx))
                                            .w(px(18.0))
                                            .flex_shrink_0()
                                            .py_0p5()
                                            .rounded_full()
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .hover(|s| s.bg(theme::loss_bg()))
                                            .active(|s| s.bg(theme::bg_active_tab()))
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                e_del.update(cx, |ws, cx| {
                                                    ws.remove_watchlist_symbol(sym_del.clone(), cx);
                                                });
                                            })
                                            .child(theme::icon_xs(
                                                IconName::X,
                                                theme::text_muted(),
                                            )),
                                    ),
                            )
                            .when_some(note_opt, |el, note| {
                                let badge_color = match note.sentiment.as_str() {
                                    "positive" => theme::status_ok(),
                                    "caution" => theme::status_err(),
                                    _ => theme::text_muted(),
                                };
                                let tip = format!(
                                    "{} (模型: {} · {})",
                                    note.summary_text,
                                    note.model_id,
                                    note.created_at.chars().take(16).collect::<String>()
                                );
                                el.child(
                                    div()
                                        .id(("wl-note", idx))
                                        .w_full()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(badge_color)
                                        .truncate()
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(tip.clone()).build(window, cx)
                                        })
                                        .child(note.summary_text),
                                )
                            }),
                    );
                }
                sidebar_scroll = sidebar_scroll.child(wl_list);

                if !quick_syms.is_empty() {
                    let missing_syms: Vec<String> = quick_syms
                        .iter()
                        .filter(|s| {
                            !self
                                .watchlist
                                .iter()
                                .any(|w| w.symbol.eq_ignore_ascii_case(s))
                        })
                        .map(|s| (*s).to_string())
                        .collect();
                    if !missing_syms.is_empty() {
                        let count = missing_syms.len();
                        let filter_label = self.market_filter.label();
                        let e_fill = entity.clone();
                        sidebar_scroll = sidebar_scroll.child(
                            div().p_2().child(
                                div()
                                    .id("btn-fill-market-samples")
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded_lg()
                                    .cursor_pointer()
                                    .bg(theme::button_surface())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .hover(|s| s.bg(theme::button_surface_hover()))
                                    .active(|s| s.bg(theme::button_surface_active()))
                                    .text_center()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .on_click(move |_, window, cx| {
                                        let batch = missing_syms.clone();
                                        e_fill.update(cx, |ws, cx| {
                                            ws.add_watchlist_batch(batch, false, window, cx);
                                        });
                                    })
                                    .child(format!("补全常见{filter_label}示例 (+{count})")),
                            ),
                        );
                    }
                }
            }
        } else {
            let e_import_sb = entity.clone();
            let mut files_card = div()
                .w_full()
                .rounded_lg()
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .child(
                    div()
                        .rounded_t_lg()
                        .px_2p5()
                        .py_1p5()
                        .border_b_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_secondary())
                                .child(format!("本地资料 ({})", self.workspace_files.len())),
                        )
                        .child(
                            div()
                                .id("sidebar-import-files")
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .cursor_pointer()
                                .bg(theme::bg_elevated())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .hover(|s| {
                                    s.bg(theme::bg_hover()).border_color(theme::border_strong())
                                })
                                .active(|s| s.bg(theme::bg_active_tab()))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(theme::accent_text())
                                .on_click(move |_, _, cx| {
                                    e_import_sb
                                        .update(cx, |ws, cx| ws.prompt_import_workspace_files(cx));
                                })
                                .child(theme::icon_xs(IconName::Plus, theme::accent_text()))
                                .child("导入"),
                        ),
                );
            if self.workspace_files.is_empty() {
                let e_imp_empty = entity.clone();
                files_card = files_card.child(
                    div()
                        .id("sidebar-import-files-empty")
                        .rounded_b_lg()
                        .px_2p5()
                        .py_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .text_xs()
                        .text_color(theme::text_muted())
                        .on_click(move |_, _, cx| {
                            e_imp_empty.update(cx, |ws, cx| ws.prompt_import_workspace_files(cx));
                        })
                        .child("拖入或导入 JSON / CSV / MD 资料"),
                );
            } else {
                let shown_files = self.workspace_files.len().min(12);
                for (f_idx, f) in self.workspace_files.iter().take(12).enumerate() {
                    let fid = f.id.clone();
                    let e_rm = entity.clone();
                    let tip = format!("{} · {}", f.id, f.summary);
                    let is_last_file = f_idx + 1 == shown_files;
                    files_card = files_card.child(
                        div()
                            .id(("sb-file-row", f_idx))
                            .w_full()
                            .min_w_0()
                            .px_2p5()
                            .py_1p5()
                            .when(is_last_file, |el| el.rounded_b_lg())
                            .when(!is_last_file, |el| {
                                el.border_b_1().border_color(theme::border_subtle())
                            })
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                            .child(theme::icon_xs(IconName::FileText, theme::accent_text()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(theme::text_primary())
                                    .truncate()
                                    .child(f.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(theme::mono_font())
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child(format_compact_bytes(f.size_bytes)),
                            )
                            .child(
                                div()
                                    .id(("sb-file-rm", f_idx))
                                    .flex_shrink_0()
                                    .p_0p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .active(|s| s.bg(theme::bg_active_tab()))
                                    .on_click(move |_, _, cx| {
                                        e_rm.update(cx, |ws, cx| {
                                            ws.remove_workspace_file(fid.clone(), cx);
                                        });
                                    })
                                    .child(theme::icon_xs(IconName::X, theme::text_muted())),
                            ),
                    );
                }
            }
            sidebar_scroll = sidebar_scroll.child(files_card);

            if self.report_bundles.is_empty() && self.ungrouped_artifacts.is_empty() {
                sidebar_scroll = sidebar_scroll.child(
                    div()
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
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child("暂无研究报告"),
                        )
                        .child(div().text_xs().text_color(theme::text_muted()).child(
                            "在右侧智能体发起深度研究或量化模拟后，报告与整条证据链会聚合在此处。",
                        )),
                );
            } else {
                for (idx, bundle) in self.report_bundles.iter().take(24).enumerate() {
                    let art = &bundle.primary;
                    let aid = art.id.clone();
                    let has_children = !bundle.supporting.is_empty();
                    let e_open = entity.clone();

                    let meta_summary = if has_children && bundle.evidence_count > 0 {
                        format!(
                            "{} 产物 · {} 证据",
                            bundle.supporting.len(),
                            bundle.evidence_count
                        )
                    } else if has_children {
                        format!("{} 产物", bundle.supporting.len())
                    } else if bundle.evidence_count > 0 {
                        format!("{} 证据", bundle.evidence_count)
                    } else {
                        String::new()
                    };

                    let kind_short = match art.kind.as_str() {
                        "quant_analysis" => "定量",
                        "research_report" => "报告",
                        "valuation_model" => "DCF",
                        "comparison_table" => "对标",
                        "chart_spec" => "图表",
                        "dataset_ref" => "数据",
                        _ => "产物",
                    };

                    let card = div()
                        .id(("res-art", idx))
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .px_2p5()
                        .py_2()
                        .rounded_lg()
                        .cursor_pointer()
                        .bg(theme::bg_surface())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .hover(|s| s.bg(theme::bg_hover()))
                        .active(|s| s.bg(theme::bg_active_tab()))
                        .on_click(move |_, window, cx| {
                            e_open.update(cx, |ws, cx| {
                                ws.open_report_with_supporting(aid.clone(), None, window, cx);
                            });
                        })
                        .flex()
                        .flex_col()
                        .gap_1()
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
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_1p5()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .child(format!(
                                            "{} · {kind_short}",
                                            art.symbol.as_deref().unwrap_or(theme::EMPTY_VALUE),
                                        )),
                                )
                                .when(!meta_summary.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .font_family(theme::mono_font())
                                            .text_color(theme::accent_text())
                                            .child(meta_summary),
                                    )
                                }),
                        );

                    sidebar_scroll = sidebar_scroll.child(card);
                }

                if !self.ungrouped_artifacts.is_empty() {
                    let e_toggle_raw = entity.clone();
                    let raw_expanded = self.show_ungrouped_artifacts;
                    let mut raw_drawer = div()
                        .w_full()
                        .min_w_0()
                        .rounded_lg()
                        .bg(theme::bg_surface())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id("sidebar-ungrouped-toggle")
                                .w_full()
                                .rounded_t_lg()
                                .when(!raw_expanded, |el| el.rounded_b_lg())
                                .px_2p5()
                                .py_1p5()
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()))
                                .on_click(move |_, _, cx| {
                                    e_toggle_raw.update(cx, |ws, cx| {
                                        ws.show_ungrouped_artifacts = !ws.show_ungrouped_artifacts;
                                        cx.notify();
                                    });
                                })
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
                                        .text_color(theme::text_muted())
                                        .child(theme::icon_xs(
                                            if raw_expanded {
                                                IconName::ChevronDown
                                            } else {
                                                IconName::ChevronRight
                                            },
                                            theme::text_muted(),
                                        ))
                                        .child(format!(
                                            "未归档过程数据 ({})",
                                            self.ungrouped_artifacts.len()
                                        )),
                                ),
                        );

                    if raw_expanded {
                        let mut raw_list = div()
                            .w_full()
                            .min_w_0()
                            .border_t_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .flex_col();
                        let shown_raw = self.ungrouped_artifacts.len().min(20);
                        for (r_idx, raw_art) in
                            self.ungrouped_artifacts.iter().take(20).enumerate()
                        {
                            let aid = raw_art.id.clone();
                            let e_raw = entity.clone();
                            let is_last_raw = r_idx + 1 == shown_raw;
                            raw_list = raw_list.child(
                                div()
                                    .id(("res-raw-art", r_idx))
                                    .w_full()
                                    .min_w_0()
                                    .px_2p5()
                                    .py_1p5()
                                    .when(is_last_raw, |el| el.rounded_b_lg())
                                    .when(!is_last_raw, |el| {
                                        el.border_b_1().border_color(theme::border_subtle())
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .active(|s| s.bg(theme::bg_active_tab()))
                                    .on_click(move |_, window, cx| {
                                        e_raw.update(cx, |ws, cx| {
                                            ws.open_artifact(aid.clone(), window, cx);
                                        });
                                    })
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .truncate()
                                            .child(raw_art.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .truncate()
                                            .child(format!(
                                                "{} · {}",
                                                raw_art
                                                    .symbol
                                                    .as_deref()
                                                    .unwrap_or(theme::EMPTY_VALUE),
                                                artifact_kind_label(&raw_art.kind)
                                            )),
                                    ),
                            );
                        }
                        raw_drawer = raw_drawer.child(theme::section_reveal_transition(
                            "sidebar-raw-drawer-reveal",
                            raw_list,
                        ));
                    }

                    sidebar_scroll = sidebar_scroll.child(raw_drawer);
                }
            }
        }

        left_sidebar.child(
            div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .child(theme::tab_switch_transition(
                    if is_wl {
                        "sidebar-tab-watchlist"
                    } else {
                        "sidebar-tab-research"
                    },
                    sidebar_scroll,
                )),
        )
    }

    fn render_status_bar(&self, entity: &Entity<Self>) -> impl IntoElement {
        let is_mock = self.services.finance.is_mock_mode();
        let data_mode = if is_mock {
            "数据源: 离线演示"
        } else {
            "数据源: FMP 实时"
        };

        let ks = &self.kernel_snapshot;
        let used_mb = ks.memory_bytes as f64 / (1024.0 * 1024.0);
        let kernel_label = if ks.alive {
            format!(
                "Python 内核 · {} 变量 · {:.0}/{} MB",
                ks.variables.len(),
                used_mb,
                ks.memory_limit_mb
            )
        } else if ks.last_release.is_some() {
            format!("Python 内核 · 已释放 · {} MB", ks.memory_limit_mb)
        } else {
            format!("Python 内核 · 待机 · {} MB", ks.memory_limit_mb)
        };
        let e_kernel = entity.clone();
        let e_data_settings = entity.clone();

        div()
            .h(px(26.0))
            .px_3()
            .bg(theme::bg_sidebar())
            .border_t_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .justify_between()
            .text_xs()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .id("sb-data-source")
                            .px_1p5()
                            .py(px(1.0))
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_hover()))
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .on_click(move |_, window, cx| {
                                e_data_settings.update(cx, |ws, cx| {
                                    ws.open_settings(
                                        Some(SettingsCategory::MarketData),
                                        window,
                                        cx,
                                    );
                                });
                            })
                            .child(theme::icon_xs(
                                IconName::Database,
                                if is_mock {
                                    theme::text_muted()
                                } else {
                                    theme::status_ok()
                                },
                            ))
                            .child(
                                div()
                                    .text_color(if is_mock {
                                        theme::text_secondary()
                                    } else {
                                        theme::status_ok()
                                    })
                                    .child(data_mode),
                            ),
                    )
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .child(if self.agent_view_mode {
                                "Agent 视图 · 左侧对话 · 右侧步骤工作台 · Esc 关闭浮层"
                            } else {
                                "Esc 关闭浮层 · 拖拽标签分屏"
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .when(
                        !self.agent_view_mode && !self.show_agent_panel && self.agent_running,
                        |el| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Spinner::new()
                                        .with_size(Size::XSmall)
                                        .color(theme::accent_text()),
                                )
                                .child(
                                    div().text_color(theme::accent_text()).child("智能体运行中"),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("sb-kernel-status")
                            .px_2()
                            .py(px(1.0))
                            .rounded_full()
                            .cursor_pointer()
                            .bg(if self.show_kernel_popover {
                                theme::accent_bg()
                            } else {
                                theme::bg_surface()
                            })
                            .border_1()
                            .border_color(if self.show_kernel_popover {
                                theme::border_focus()
                            } else if ks.alive {
                                theme::border_strong()
                            } else {
                                theme::border_subtle()
                            })
                            .hover(|s| s.bg(theme::bg_hover()))
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .on_click(move |_, _, cx| {
                                e_kernel.update(cx, |ws, cx| ws.toggle_kernel_popover(cx));
                            })
                            .child(if ks.alive && ks.busy {
                                Spinner::new()
                                    .with_size(Size::XSmall)
                                    .color(theme::accent_text())
                                    .into_any_element()
                            } else {
                                theme::icon_xs(
                                    IconName::Terminal,
                                    if ks.alive {
                                        theme::accent_text()
                                    } else {
                                        theme::text_muted()
                                    },
                                )
                                .into_any_element()
                            })
                            .child(
                                div()
                                    .font_family(theme::mono_font())
                                    .text_color(if self.show_kernel_popover {
                                        theme::accent_text()
                                    } else if ks.alive {
                                        theme::text_primary()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .child(kernel_label),
                            ),
                    ),
            )
    }

    fn render_kernel_popover(&self, entity: &Entity<Self>) -> impl IntoElement {
        let ks = &self.kernel_snapshot;
        let cfg = &self.sandbox_config;
        let used_mb = ks.memory_bytes as f64 / (1024.0 * 1024.0);
        let pct = if ks.memory_limit_mb > 0 {
            ((used_mb / ks.memory_limit_mb as f64) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };

        let status_badge = if ks.alive {
            if ks.busy {
                format!("运行中 · Cell #{}", ks.cell_index)
            } else {
                format!("常驻存活 · Cell #{}", ks.cell_index)
            }
        } else if ks.last_release.is_some() {
            "已释放".to_string()
        } else {
            "待机（首次运行自动启动）".to_string()
        };

        let mut vars_box = div()
            .id("pop-k-vars-scroll")
            .max_h(px(156.0))
            .overflow_y_scrollbar()
            .p_2()
            .pr(px(theme::SCROLLBAR_GUTTER_PX))
            .rounded_lg()
            .bg(theme::bg_root())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .flex_col()
            .gap_1();

        if ks.alive {
            if ks.variables.is_empty() {
                vars_box = vars_box.child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("当前命名空间暂无持久化变量。"),
                );
            } else {
                for (i, v) in ks.variables.iter().enumerate() {
                    let meta = match (&v.shape, v.columns.is_empty()) {
                        (Some(s), false) => {
                            format!("{} ({s}) [{}]", v.type_name, v.columns.join(", "))
                        }
                        (Some(s), true) => format!("{} ({s})", v.type_name),
                        (None, false) => format!("{} [{}]", v.type_name, v.columns.join(", ")),
                        (None, true) => v.type_name.clone(),
                    };
                    vars_box = vars_box.child(
                        div()
                            .id(("pop-k-var", i))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_xs()
                            .font_family(theme::mono_font())
                            .child(
                                div()
                                    .text_color(theme::text_primary())
                                    .child(v.name.clone()),
                            )
                            .child(div().text_color(theme::text_muted()).truncate().child(meta)),
                    );
                }
            }
        } else if let Some(notice) = &ks.last_release {
            let cleared = if notice.previous_variables.is_empty() {
                "无".to_string()
            } else {
                notice.previous_variables.join(", ")
            };
            vars_box = vars_box
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_primary())
                        .child(format!("释放原因: {}", notice.reason.label_zh())),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child(notice.detail.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(format!("已清空原变量: {cleared}")),
                );
        } else {
            vars_box = vars_box.child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("会话内核尚未启动；运行 Python 分析后将保留变量供后续复用。"),
            );
        }

        let e_close = entity.clone();
        let e_release = entity.clone();
        let e_settings = entity.clone();
        let can_release = ks.alive;

        let card = div()
            .id("kernel-status-popover")
            .occlude()
            .w(px(360.0))
            .p_3()
            .rounded_xl()
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::border_strong())
            .shadow_lg()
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
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(theme::icon_sm(IconName::Terminal, theme::accent_text()))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text_primary())
                                    .child("会话 Python 内核"),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py(px(1.0))
                                    .rounded_full()
                                    .bg(theme::bg_surface())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(status_badge),
                            ),
                    )
                    .child(
                        div()
                            .id("btn-close-kernel-popover")
                            .px_1p5()
                            .py_0p5()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_hover()))
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .text_xs()
                            .text_color(theme::text_muted())
                            .on_click(move |_, _, cx| {
                                e_close.update(cx, |ws, cx| {
                                    ws.show_kernel_popover = false;
                                    cx.notify();
                                });
                            })
                            .child("关闭 (Esc)"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(div().text_color(theme::text_secondary()).child("内存占用"))
                            .child(
                                div()
                                    .font_family(theme::mono_font())
                                    .text_color(theme::text_primary())
                                    .child(format!("{used_mb:.1} / {} MB", ks.memory_limit_mb)),
                            ),
                    )
                    .child(
                        div()
                            .h(px(4.0))
                            .w_full()
                            .rounded_full()
                            .bg(theme::bg_root())
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .w(px(((pct / 100.0) * 336.0) as f32))
                                    .bg(theme::accent_primary()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_family(theme::mono_font())
                            .text_color(theme::text_muted())
                            .child(format!(
                                "策略: {} MB · 超时 {}s · {}",
                                cfg.max_memory_mb,
                                cfg.timeout_secs,
                                if cfg.require_approval {
                                    "需人工审批"
                                } else {
                                    "自动放行"
                                }
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(if ks.alive {
                                format!("内存持久化变量 ({})", ks.variables.len())
                            } else {
                                "内核运行状态".to_string()
                            }),
                    )
                    .child(vars_box),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .id("btn-pop-release-kernel")
                            .px_2p5()
                            .py_1()
                            .rounded_lg()
                            .when(can_release, |s| {
                                s.cursor_pointer()
                                    .hover(|h| h.bg(theme::bg_hover()))
                                    .active(|a| a.bg(theme::bg_active_tab()))
                            })
                            .when(!can_release, |s| s.cursor_not_allowed())
                            .bg(if can_release {
                                theme::button_surface()
                            } else {
                                theme::bg_surface()
                            })
                            .border_1()
                            .border_color(if can_release {
                                theme::border_strong()
                            } else {
                                theme::border_subtle()
                            })
                            .text_xs()
                            .text_color(if can_release {
                                theme::text_primary()
                            } else {
                                theme::text_muted()
                            })
                            .when(can_release, |s| {
                                s.on_click(move |_, _, cx| {
                                    e_release.update(cx, |ws, cx| ws.release_active_kernel(cx));
                                })
                            })
                            .child("释放当前内核"),
                    )
                    .child(
                        div()
                            .id("btn-pop-open-sandbox-settings")
                            .px_2p5()
                            .py_1()
                            .rounded_lg()
                            .cursor_pointer()
                            .bg(theme::bg_surface())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .hover(|s| s.bg(theme::bg_hover()).border_color(theme::border_strong()))
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .on_click(move |_, window, cx| {
                                e_settings.update(cx, |ws, cx| {
                                    ws.show_kernel_popover = false;
                                    ws.open_settings(Some(SettingsCategory::Sandbox), window, cx);
                                });
                            })
                            .child("配置沙箱策略 →"),
                    ),
            );

        div()
            .absolute()
            .bottom(px(30.0))
            .right(px(12.0))
            .child(theme::popover_reveal_transition(
                "kernel-popover-reveal",
                6.0,
                card,
            ))
    }

    fn render_layout_popover(
        &self,
        entity: &Entity<Self>,
        cx: &gpui_kit::App,
    ) -> impl IntoElement {
        let e_close = entity.clone();
        let e_single = entity.clone();
        let e_split = entity.clone();

        let active_sym = self.active_symbol.clone();
        let active_stock_key = TabKey::Stock(active_sym.clone());
        let active_stock_open = self.open_panels.contains_key(&active_stock_key);
        let active_stock_visible = self.visible_panel_keys.contains_key(&active_stock_key);
        let active_sub_tab = self
            .open_panels
            .get(&active_stock_key)
            .and_then(|p| p.read(cx).active_stock_sub_tab());
        let settings_visible = self.visible_panel_keys.contains_key(&TabKey::Settings);
        let settings_open = self.open_panels.contains_key(&TabKey::Settings);

        enum PopoverTarget {
            StockSub(StockSubTab),
            Settings,
        }

        let view_items: Vec<(PopoverTarget, IconName, String, bool, bool)> = vec![
            (
                PopoverTarget::StockSub(StockSubTab::Chart),
                StockSubTab::Chart.icon(),
                format!("{} · 行情图表", active_sym),
                active_stock_visible && active_sub_tab == Some(StockSubTab::Chart),
                active_stock_open,
            ),
            (
                PopoverTarget::StockSub(StockSubTab::Financials),
                StockSubTab::Financials.icon(),
                format!("{} · 财务报表", active_sym),
                active_stock_visible && active_sub_tab == Some(StockSubTab::Financials),
                active_stock_open,
            ),
            (
                PopoverTarget::StockSub(StockSubTab::Valuation),
                StockSubTab::Valuation.icon(),
                format!("{} · DCF 与估值", active_sym),
                active_stock_visible && active_sub_tab == Some(StockSubTab::Valuation),
                active_stock_open,
            ),
            (
                PopoverTarget::Settings,
                TabKey::Settings.icon(),
                "工作区设置".to_string(),
                settings_visible,
                settings_open,
            ),
        ];

        let mut view_list = div().flex().flex_col().gap_1();
        for (idx, (target, icon, title, is_visible, is_open)) in
            view_items.into_iter().enumerate()
        {
            let status_text = if is_visible {
                "显示中"
            } else if is_open {
                "已打开"
            } else {
                "未打开"
            };
            let e_item = entity.clone();
            let sym_for_click = active_sym.clone();

            view_list = view_list.child(
                div()
                    .id(("layout-pop-view", idx))
                    .px_2p5()
                    .py_1p5()
                    .rounded_lg()
                    .cursor_pointer()
                    .bg(if is_visible {
                        theme::accent_bg()
                    } else {
                        theme::bg_surface()
                    })
                    .border_1()
                    .border_color(if is_visible {
                        theme::border_focus()
                    } else {
                        theme::border_subtle()
                    })
                    .hover(move |s| {
                        s.bg(if is_visible {
                            theme::accent_bg()
                        } else {
                            theme::bg_hover()
                        })
                        .border_color(if is_visible {
                            theme::border_focus()
                        } else {
                            theme::border_strong()
                        })
                    })
                    .active(|s| s.bg(theme::bg_active_tab()))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .on_click(move |_, window, cx| {
                        let sym = sym_for_click.clone();
                        match &target {
                            PopoverTarget::StockSub(sub) => {
                                let sub = *sub;
                                e_item.update(cx, |ws, cx| {
                                    ws.open_stock_tab(sym, Some(sub), window, cx);
                                });
                            }
                            PopoverTarget::Settings => {
                                e_item.update(cx, |ws, cx| {
                                    ws.open_settings(None, window, cx);
                                });
                            }
                        }
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .font_weight(if is_visible {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(theme::text_primary())
                            .child(theme::icon_xs(
                                icon,
                                if is_visible {
                                    theme::accent_text()
                                } else {
                                    theme::text_secondary()
                                },
                            ))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if is_visible {
                                theme::accent_text()
                            } else if is_open {
                                theme::text_secondary()
                            } else {
                                theme::text_muted()
                            })
                            .child(status_text),
                    ),
            );
        }

        let card = div()
            .id("layout-popover")
            .occlude()
            .w(px(286.0))
            .p_3()
            .rounded_xl()
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::border_strong())
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .pb_2()
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child(theme::icon_xs(IconName::LayoutGrid, theme::accent_text()))
                            .child("视图与工作区布局"),
                    )
                    .child(
                        div()
                            .id("layout-pop-close")
                            .size(px(20.0))
                            .rounded_full()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(theme::bg_hover()))
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .on_click(move |_, _, cx| {
                                e_close.update(cx, |ws, cx| {
                                    ws.show_layout_popover = false;
                                    cx.notify();
                                });
                            })
                            .child(theme::icon_xs(IconName::X, theme::text_muted())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_muted())
                            .child("核心视图与设置"),
                    )
                    .child(view_list),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_muted())
                            .child("快速布局预设"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("layout-preset-single")
                                    .flex_1()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded_lg()
                                    .cursor_pointer()
                                    .bg(theme::bg_surface())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .hover(|s| {
                                        s.bg(theme::bg_hover()).border_color(theme::border_strong())
                                    })
                                    .active(|s| s.bg(theme::bg_active_tab()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .text_color(theme::text_primary())
                                    .on_click(move |_, window, cx| {
                                        e_single.update(cx, |ws, cx| {
                                            ws.reset_center_layout(window, cx);
                                        });
                                    })
                                    .child(theme::icon_xs(IconName::Rows2, theme::text_secondary()))
                                    .child("单栏默认布局"),
                            )
                            .child(
                                div()
                                    .id("layout-preset-split")
                                    .flex_1()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded_lg()
                                    .cursor_pointer()
                                    .bg(theme::bg_surface())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .hover(|s| {
                                        s.bg(theme::bg_hover()).border_color(theme::border_strong())
                                    })
                                    .active(|s| s.bg(theme::bg_active_tab()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .text_color(theme::text_primary())
                                    .on_click(move |_, window, cx| {
                                        e_split.update(cx, |ws, cx| {
                                            ws.apply_split_preset(window, cx);
                                        });
                                    })
                                    .child(theme::icon_xs(IconName::Columns2, theme::accent_text()))
                                    .child("左右双栏对比"),
                            ),
                    ),
            );

        div()
            .absolute()
            .top(px(8.0))
            .right(px(12.0))
            .child(theme::popover_reveal_transition(
                "layout-popover-reveal",
                -6.0,
                card,
            ))
    }
}

fn artifact_kind_label(kind: &str) -> &str {
    match kind {
        "quant_analysis" => "Python 定量分析",
        "research_report" => "投研报告",
        "valuation_model" => "DCF 估值模型",
        "comparison_table" => "同业对标表",
        "chart_spec" => "图表规格",
        "dataset_ref" => "行情数据集",
        other => other,
    }
}

fn format_tool_args_preview(val: &serde_json::Value) -> String {
    let Some(map) = val.as_object() else {
        return String::new();
    };
    if map.is_empty() {
        return String::new();
    }
    let priority = [
        "symbol", "symbols", "title", "action", "period", "op", "ref",
    ];
    let mut parts = Vec::new();
    for key in priority {
        if let Some(v) = map.get(key) {
            parts.push(format!("{key}={}", compact_json_arg(v)));
            if parts.len() >= 3 {
                break;
            }
        }
    }
    if parts.is_empty() {
        for (k, v) in map.iter().take(2) {
            if k == "steps"
                && let Some(arr) = v.as_array()
            {
                parts.push(format!("steps={}项", arr.len()));
            } else {
                parts.push(format!("{k}={}", compact_json_arg(v)));
            }
        }
    }
    let joined = parts.join(" · ");
    let mut out = String::new();
    for (idx, ch) in joined.chars().enumerate() {
        if idx >= 60 {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

fn compact_json_arg(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(arr) => format!("[{}项]", arr.len()),
        serde_json::Value::Object(_) => "{...}".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_turn(turn_id: usize) -> AssistantTurnState {
        AssistantTurnState {
            turn_id,
            is_running: true,
            segments: Vec::new(),
            artifacts: Vec::new(),
            error: None,
            error_code: None,
            error_retryable: false,
            cancelled: false,
        }
    }

    fn pending_card(call_id: &str, tool_name: &str) -> ToolCardItem {
        ToolCardItem {
            call_id: call_id.to_string(),
            tool_name: tool_name.to_string(),
            args_preview: "symbol=NVDA".to_string(),
            status_text: "执行中...".to_string(),
            succeeded: None,
            duration_ms: None,
        }
    }

    #[test]
    fn tool_group_auto_collapses_when_single_and_multi_calls_complete() {
        let mut turn = new_turn(1);

        // 单工具开始 -> 展开；完成 -> 立即折叠
        FolioWorkspace::apply_tool_call_started_to_turn(&mut turn, 1, pending_card("c1", "get_quote"));
        assert!(matches!(
            &turn.segments[0],
            TimelineSegment::ToolGroup { expanded: true, calls, .. } if calls.len() == 1
        ));

        FolioWorkspace::apply_tool_call_completed_to_turn(&mut turn, "c1", true, "ok".into(), 42);
        assert!(matches!(
            &turn.segments[0],
            TimelineSegment::ToolGroup { expanded: false, calls, .. } if calls[0].succeeded == Some(true)
        ));

        // 追加第二个工具 -> 重新展开；完成第 2 个前仍展开；全部完成 -> 折叠
        FolioWorkspace::apply_tool_call_started_to_turn(&mut turn, 2, pending_card("c2", "get_candles"));
        FolioWorkspace::apply_tool_call_started_to_turn(&mut turn, 3, pending_card("c3", "get_profile"));
        assert!(matches!(
            &turn.segments[0],
            TimelineSegment::ToolGroup { expanded: true, calls, .. } if calls.len() == 3
        ));

        FolioWorkspace::apply_tool_call_completed_to_turn(&mut turn, "c2", true, "ok".into(), 100);
        assert!(matches!(
            &turn.segments[0],
            TimelineSegment::ToolGroup { expanded: true, .. }
        ));

        FolioWorkspace::apply_tool_call_completed_to_turn(&mut turn, "c3", false, "err".into(), 55);
        assert!(matches!(
            &turn.segments[0],
            TimelineSegment::ToolGroup { expanded: false, .. }
        ));
    }

    #[test]
    fn thinking_collapses_across_status_notice_on_text_tool_and_finalize() {
        // 1. TextDelta 场景（中间插入 StatusNotice）
        let mut turn = new_turn(1);
        let (t, s) = FolioWorkspace::apply_reasoning_delta_to_turn(&mut turn, 10, "第一步思考".into());
        assert_eq!((t, s), (1, 10));
        turn.segments.push(TimelineSegment::Status {
            stage: "retry".into(),
            message: "网络抖动重试".into(),
            retry_attempt: Some(1),
            retry_max_attempts: Some(3),
        });
        FolioWorkspace::apply_text_delta_to_turn(&mut turn, 11, "正式回答".into());
        assert!(matches!(
            &turn.segments[0],
            TimelineSegment::Thinking {
                finished: true,
                collapsed: true,
                ..
            }
        ));

        // 2. ToolCallStarted 场景（中间插入非尾部的 StatusNotice）
        let mut turn2 = new_turn(2);
        FolioWorkspace::apply_reasoning_delta_to_turn(&mut turn2, 20, "准备调用工具".into());
        turn2.segments.push(TimelineSegment::Status {
            stage: "prepare".into(),
            message: "等待沙箱".into(),
            retry_attempt: None,
            retry_max_attempts: None,
        });
        turn2.segments.push(TimelineSegment::Text {
            id: 21,
            text: "过渡说明".into(),
            streaming: true,
        });
        FolioWorkspace::apply_tool_call_started_to_turn(&mut turn2, 22, pending_card("c1", "get_quote"));
        assert!(matches!(
            &turn2.segments[0],
            TimelineSegment::Thinking {
                finished: true,
                collapsed: true,
                ..
            }
        ));

        // 3. finalize_turn_segments 场景（含完成但未折叠的 ToolGroup 与未结束的 Thinking）
        let mut turn3 = new_turn(3);
        FolioWorkspace::apply_reasoning_delta_to_turn(&mut turn3, 30, "收尾思考".into());
        turn3.segments.push(TimelineSegment::ToolGroup {
            id: 31,
            calls: vec![ToolCardItem {
                call_id: "done".into(),
                tool_name: "get_quote".into(),
                args_preview: String::new(),
                status_text: "ok".into(),
                succeeded: Some(true),
                duration_ms: Some(10),
            }],
            expanded: true,
        });
        FolioWorkspace::finalize_turn_segments(&mut turn3);
        assert!(matches!(
            &turn3.segments[0],
            TimelineSegment::Thinking {
                finished: true,
                collapsed: true,
                ..
            }
        ));
        assert!(matches!(
            &turn3.segments[1],
            TimelineSegment::ToolGroup { expanded: false, .. }
        ));
    }

    #[test]
    fn reasoning_delta_reuses_handle_key_for_same_unfinished_segment() {
        let mut turn = new_turn(7);
        let k1 = FolioWorkspace::apply_reasoning_delta_to_turn(&mut turn, 100, "前半".into());
        let k2 = FolioWorkspace::apply_reasoning_delta_to_turn(&mut turn, 101, "后半".into());
        assert_eq!(k1, (7, 100));
        assert_eq!(k2, (7, 100));
        assert!(matches!(
            &turn.segments[0],
            TimelineSegment::Thinking { text, finished: false, collapsed: false, .. } if text == "前半后半"
        ));
    }
}
