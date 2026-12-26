use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::{
    App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement,
    ParentElement, Pixels, Point, Render, SharedString, Styled, Subscription, WeakEntity, Window,
    assets::IconName,
    component::dock::{BasePanel, PanelEvent, PanelId, TabGroup},
    component::spinner::Spinner,
    component::{Sizable as _, Size},
    div, px,
};
use tokio::sync::oneshot;

use folio_agent::BudgetPolicy;
use folio_finance::{
    Candle, MarketRegion, TechnicalIndicatorsSnapshot, aggregate_candles_monthly,
    aggregate_candles_weekly, calculate_technical_indicators, slice_latest_trading_days,
};
use folio_sandbox::SandboxConfig;
use folio_storage::{
    ArtifactRecord, EvidenceExplanationRecord, EvidenceRefRecord, FastInsightRecord,
};

use crate::charts::candlestick::ChartPeriod;
use crate::charts::intraday::{classify_point_session, compute_intraday_vwap};
use crate::charts::scale::{
    CandleF64, CandleStyle, MAX_VISIBLE_BARS, MIN_VISIBLE_BARS, PriceScaleMode,
    accumulate_zoom_step, extract_candles_f64, zoom_viewport_around_cursor,
};
use crate::charts::sub_chart::SubChartIndicator;
use crate::services::AppServices;
use crate::settings::{
    AgentSettingsCallbacks, AiSettingsCallbacks, MarketSettingsCallbacks, ModelWorkbenchCallbacks,
    SandboxSettingsCallbacks, SettingsCategory, SettingsViewProps, render_settings_view,
};
use crate::theme;

use super::FolioWorkspace;
use super::artifact_view::{ArtifactViewActions, ArtifactViewProps, render_artifact_view};
use super::chart_view::{ChartSideRailTab, ChartViewActions, ChartViewProps, render_chart_view};
use super::financials_view::{
    FinancialsQuickExplainProps, InspectedCellEvidence, StatementSubTab, render_financials_view,
};
use super::valuation_view::render_valuation_view;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TabKey {
    Chart,
    Financials,
    Valuation,
    Artifact(String),
    Settings,
}

impl TabKey {
    pub fn panel_name(&self) -> &'static str {
        match self {
            Self::Chart => "folio.chart",
            Self::Financials => "folio.financials",
            Self::Valuation => "folio.valuation",
            Self::Artifact(_) => "folio.artifact",
            Self::Settings => "folio.settings",
        }
    }

    pub fn is_symbol_bound(&self) -> bool {
        matches!(self, Self::Chart | Self::Financials | Self::Valuation)
    }

    pub fn icon(&self) -> IconName {
        match self {
            Self::Chart => IconName::ChartCandlestick,
            Self::Financials => IconName::Table,
            Self::Valuation => IconName::Calculator,
            Self::Artifact(_) => IconName::Bookmark,
            Self::Settings => IconName::Settings,
        }
    }

    pub fn format_title(&self, _active_symbol: &str, artifact_title: Option<&str>) -> String {
        match self {
            Self::Chart => "行情图表".to_string(),
            Self::Financials => "财务报表".to_string(),
            Self::Valuation => "DCF 与估值".to_string(),
            Self::Artifact(_) => {
                let raw = artifact_title.unwrap_or("研究产物");
                truncate_title(raw, 16)
            }
            Self::Settings => "工作区设置".to_string(),
        }
    }
}

pub fn truncate_title(raw: &str, max_chars: usize) -> String {
    if raw.chars().count() > max_chars {
        format!("{}...", raw.chars().take(max_chars).collect::<String>())
    } else {
        raw.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ChartSeriesCacheKey {
    market_rev: u64,
    symbol: String,
    period: ChartPeriod,
    region: MarketRegion,
    show_extended_hours: bool,
    need_intraday_indicators: bool,
}

pub struct ChartSeriesCache {
    key: ChartSeriesCacheKey,
    all_bars: Arc<Vec<Candle>>,
    bars_f64: Arc<Vec<CandleF64>>,
    indicators: Option<Arc<TechnicalIndicatorsSnapshot>>,
    intraday_vwap: Arc<Vec<f64>>,
}

pub enum TabPanelLocalState {
    Chart {
        last_symbol: String,
        last_period: ChartPeriod,
        candle_style: CandleStyle,
        price_scale_mode: PriceScaleMode,
        sub_indicator: SubChartIndicator,
        show_sma10: bool,
        show_boll: bool,
        show_extended_hours: bool,
        show_side_rail: Option<bool>,
        side_rail_tab: ChartSideRailTab,
        visible_bars: usize,
        pan_offset: usize,
        pan_drag: Option<(f32, usize)>,
        hover_pos: Option<Point<Pixels>>,
        hovered_idx: Option<usize>,
        plot_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
        series_cache: Option<ChartSeriesCache>,
        zoom_scroll_accum: f32,
        last_zoom_at: Option<Instant>,
    },
    Financials {
        last_symbol: String,
        sub_tab: StatementSubTab,
        inspected_cell: Option<InspectedCellEvidence>,
        quick_explain_loading: bool,
        quick_explain_result: Option<FastInsightRecord>,
    },
    Valuation,
    Artifact {
        title_hint: Option<String>,
        data: Option<(ArtifactRecord, Vec<EvidenceRefRecord>)>,
        is_loading: bool,
        selected_evidence_id: Option<String>,
        explanations: HashMap<String, EvidenceExplanationRecord>,
        explaining_evidence_id: Option<String>,
        batch_explaining: bool,
        action_notice: Option<String>,
    },
    Settings,
}

pub struct WorkspaceTabPanel {
    key: TabKey,
    local: TabPanelLocalState,
    workspace: WeakEntity<FolioWorkspace>,
    tab_group: Option<WeakEntity<TabGroup>>,
    focus_handle: FocusHandle,
    last_title: String,
    last_sync_stamp: (u64, bool, bool),
    _ws_sub: Subscription,
}

impl WorkspaceTabPanel {
    pub fn new(
        key: TabKey,
        initial_symbol: &str,
        title_hint: Option<String>,
        ws_entity: &Entity<FolioWorkspace>,
        services: Option<Arc<AppServices>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_title = key.format_title(initial_symbol, title_hint.as_deref());
        let local = match &key {
            TabKey::Chart => TabPanelLocalState::Chart {
                last_symbol: initial_symbol.to_string(),
                last_period: ChartPeriod::Daily,
                candle_style: CandleStyle::Solid,
                price_scale_mode: PriceScaleMode::Linear,
                sub_indicator: SubChartIndicator::Volume,
                show_sma10: false,
                show_boll: false,
                show_extended_hours: true,
                show_side_rail: None,
                side_rail_tab: ChartSideRailTab::Tape,
                visible_bars: 90,
                pan_offset: 0,
                pan_drag: None,
                hover_pos: None,
                hovered_idx: None,
                plot_bounds: Arc::new(Mutex::new(None)),
                series_cache: None,
                zoom_scroll_accum: 0.0,
                last_zoom_at: None,
            },
            TabKey::Financials => TabPanelLocalState::Financials {
                last_symbol: initial_symbol.to_string(),
                sub_tab: StatementSubTab::Income,
                inspected_cell: None,
                quick_explain_loading: false,
                quick_explain_result: None,
            },
            TabKey::Valuation => TabPanelLocalState::Valuation,
            TabKey::Artifact(_) => TabPanelLocalState::Artifact {
                title_hint,
                data: None,
                is_loading: services.is_some(),
                selected_evidence_id: None,
                explanations: HashMap::new(),
                explaining_evidence_id: None,
                batch_explaining: false,
                action_notice: None,
            },
            TabKey::Settings => TabPanelLocalState::Settings,
        };

        let _ws_sub = cx.observe(ws_entity, |this, ws, cx| {
            let (rev, sym, period, title) = {
                let ws_ref = ws.read(cx);
                let rev = ws_ref.view_sync_rev(&this.key);
                let sym = ws_ref.active_symbol.clone();
                let period = ws_ref.chart_period;
                let art_title = match &this.local {
                    TabPanelLocalState::Artifact {
                        title_hint, data, ..
                    } => data
                        .as_ref()
                        .map(|(a, _)| a.title.clone())
                        .or_else(|| title_hint.clone()),
                    _ => None,
                };
                let title = this.key.format_title(&sym, art_title.as_deref());
                (rev, sym, period, title)
            };

            let stamp = (rev, theme::is_dark(), theme::is_red_up());
            if stamp == this.last_sync_stamp {
                return;
            }
            this.last_sync_stamp = stamp;

            match &mut this.local {
                TabPanelLocalState::Chart {
                    last_symbol,
                    last_period,
                    pan_offset,
                    pan_drag,
                    hover_pos,
                    hovered_idx,
                    zoom_scroll_accum,
                    last_zoom_at,
                    ..
                } => {
                    if *last_symbol != sym || *last_period != period {
                        *last_symbol = sym;
                        *last_period = period;
                        *pan_offset = 0;
                        *pan_drag = None;
                        *hover_pos = None;
                        *hovered_idx = None;
                        *zoom_scroll_accum = 0.0;
                        *last_zoom_at = None;
                    }
                }
                TabPanelLocalState::Financials {
                    last_symbol,
                    inspected_cell,
                    quick_explain_loading,
                    quick_explain_result,
                    ..
                } => {
                    if *last_symbol != sym {
                        *last_symbol = sym;
                        *inspected_cell = None;
                        *quick_explain_loading = false;
                        *quick_explain_result = None;
                    }
                }
                TabPanelLocalState::Valuation
                | TabPanelLocalState::Artifact { .. }
                | TabPanelLocalState::Settings => {}
            }

            if this.last_title != title {
                this.last_title = title;
                if let Some(group) = &this.tab_group {
                    let _ = group.update(cx, |_, cx| cx.notify());
                }
            }
            cx.notify();
        });

        let mut panel = Self {
            key,
            local,
            workspace: ws_entity.downgrade(),
            tab_group: None,
            focus_handle: cx.focus_handle(),
            last_title: initial_title,
            // 使用哨兵值确保首次 workspace 变动或初始化同步必能触发一次校准
            last_sync_stamp: (u64::MAX, theme::is_dark(), theme::is_red_up()),
            _ws_sub,
        };

        if let (TabKey::Artifact(artifact_id), Some(svc)) = (&panel.key, services) {
            panel.start_load_artifact(artifact_id.clone(), svc, cx);
        }

        panel
    }

    fn start_load_artifact(
        &mut self,
        artifact_id: String,
        services: Arc<AppServices>,
        cx: &mut Context<Self>,
    ) {
        let (tx, rx) = oneshot::channel();
        let runtime = Arc::clone(&services.runtime);
        runtime.spawn(async move {
            let detail = services
                .load_artifact_detail_with_explanations(&artifact_id)
                .await;
            let _ = tx.send(detail);
        });
        cx.spawn(async move |this, cx| {
            let detail = rx.await.ok().flatten();
            let _ = this.update(cx, |panel, cx| {
                if let TabPanelLocalState::Artifact {
                    data,
                    is_loading,
                    selected_evidence_id,
                    title_hint,
                    explanations,
                    ..
                } = &mut panel.local
                {
                    *is_loading = false;
                    if let Some((art, evs, exps)) = detail {
                        *selected_evidence_id = evs.first().map(|e| e.id.clone());
                        *title_hint = Some(art.title.clone());
                        *explanations = exps;
                        let next_title = panel.key.format_title("", Some(&art.title));
                        *data = Some((art, evs));
                        if panel.last_title != next_title {
                            panel.last_title = next_title;
                            if let Some(group) = &panel.tab_group {
                                let _ = group.update(cx, |_, cx| cx.notify());
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn set_financials_sub_tab(&mut self, tab: StatementSubTab, cx: &mut Context<Self>) {
        if let TabPanelLocalState::Financials { sub_tab, .. } = &mut self.local {
            *sub_tab = tab;
            cx.notify();
        }
    }

    fn explain_evidence(
        &mut self,
        evidence_id: String,
        force_refresh: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = self.workspace.upgrade() else {
            return;
        };
        let services = Arc::clone(&ws.read(cx).services);
        let TabPanelLocalState::Artifact {
            data: Some((art, _)),
            explaining_evidence_id,
            action_notice,
            ..
        } = &mut self.local
        else {
            return;
        };
        if explaining_evidence_id.is_some() {
            return;
        }
        let artifact_id = art.id.clone();
        *explaining_evidence_id = Some(evidence_id.clone());
        *action_notice = None;
        cx.notify();

        let (tx, rx) = oneshot::channel();
        let runtime = Arc::clone(&services.runtime);
        runtime.spawn(async move {
            let res = services
                .explain_artifact_evidence(&artifact_id, &evidence_id, force_refresh)
                .await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let res = match rx.await {
                Ok(r) => r,
                Err(_) => Err("证据解读后台任务意外中断".to_string()),
            };
            let _ = this.update(cx, |panel, cx| {
                if let TabPanelLocalState::Artifact {
                    explaining_evidence_id,
                    explanations,
                    action_notice,
                    ..
                } = &mut panel.local
                {
                    *explaining_evidence_id = None;
                    match res {
                        Ok(rec) => {
                            explanations.insert(rec.evidence_id.clone(), rec);
                        }
                        Err(err) => {
                            *action_notice = Some(format!("证据快速解读失败: {err}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn batch_explain_evidences(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.upgrade() else {
            return;
        };
        let services = Arc::clone(&ws.read(cx).services);
        let TabPanelLocalState::Artifact {
            data: Some((art, _)),
            batch_explaining,
            action_notice,
            ..
        } = &mut self.local
        else {
            return;
        };
        if *batch_explaining {
            return;
        }
        let artifact_id = art.id.clone();
        *batch_explaining = true;
        *action_notice = Some("正在调用轻量高速模型并发审计并解读所有证据...".to_string());
        cx.notify();

        let (tx, rx) = oneshot::channel();
        let runtime = Arc::clone(&services.runtime);
        runtime.spawn(async move {
            let res = services
                .batch_explain_artifact_evidences(&artifact_id)
                .await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let res = match rx.await {
                Ok(r) => r,
                Err(_) => Err("批量解读后台任务意外中断".to_string()),
            };
            let _ = this.update(cx, |panel, cx| {
                if let TabPanelLocalState::Artifact {
                    batch_explaining,
                    explanations,
                    action_notice,
                    ..
                } = &mut panel.local
                {
                    *batch_explaining = false;
                    match res {
                        Ok(recs) => {
                            let count = recs.len();
                            for r in recs {
                                explanations.insert(r.evidence_id.clone(), r);
                            }
                            *action_notice =
                                Some(format!("已完成全部 {count} 条证据链核验与解读。"));
                        }
                        Err(err) => {
                            *action_notice = Some(format!("批量解读失败: {err}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn export_artifact_markdown(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.upgrade() else {
            return;
        };
        let services = Arc::clone(&ws.read(cx).services);
        let TabPanelLocalState::Artifact {
            data: Some((art, _)),
            action_notice,
            ..
        } = &mut self.local
        else {
            return;
        };
        let artifact_id = art.id.clone();
        *action_notice = Some("正在导出 Markdown 报告与完整证据链附录...".to_string());
        cx.notify();

        let (tx, rx) = oneshot::channel();
        let runtime = Arc::clone(&services.runtime);
        runtime.spawn(async move {
            let res = services.export_artifact_markdown(&artifact_id).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |panel, cx| {
                    if let TabPanelLocalState::Artifact { action_notice, .. } = &mut panel.local {
                        *action_notice = Some(match res {
                            Ok(path) => format!("已导出研究报告至: {}", path.display()),
                            Err(err) => format!("导出失败: {err}"),
                        });
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn quick_explain_financial_cell(
        &mut self,
        cell: InspectedCellEvidence,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = self.workspace.upgrade() else {
            return;
        };
        let services = Arc::clone(&ws.read(cx).services);
        let TabPanelLocalState::Financials {
            quick_explain_loading,
            quick_explain_result,
            ..
        } = &mut self.local
        else {
            return;
        };
        if *quick_explain_loading {
            return;
        }
        *quick_explain_loading = true;
        *quick_explain_result = None;
        cx.notify();

        let sym = cell.symbol.clone();
        let metric = cell.metric.clone();
        let period = cell.period.clone();
        let value = cell.value.clone();
        let history_summary = format!("数据来源: {} (/{})", cell.source, cell.endpoint);
        let (tx, rx) = oneshot::channel();
        let runtime = Arc::clone(&services.runtime);
        runtime.spawn(async move {
            let res = services
                .quick_explain_financial_cell(&sym, &metric, &period, &value, &history_summary)
                .await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let res = match rx.await {
                Ok(r) => r,
                Err(_) => Err("单元格快解后台任务意外中断".to_string()),
            };
            let _ = this.update(cx, |panel, cx| {
                if let TabPanelLocalState::Financials {
                    quick_explain_loading,
                    quick_explain_result,
                    ..
                } = &mut panel.local
                {
                    *quick_explain_loading = false;
                    match res {
                        Ok(rec) => *quick_explain_result = Some(rec),
                        Err(err) => {
                            *quick_explain_result = Some(FastInsightRecord {
                                cache_key: String::new(),
                                task_kind: "financial_cell".to_string(),
                                symbol: Some(cell.symbol),
                                summary_text: format!("快速解读失败: {err}"),
                                sentiment: Some("caution".to_string()),
                                model_id: "error".to_string(),
                                created_at: String::new(),
                                expires_at: String::new(),
                            });
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn tab_header(&self, cx: &App) -> (IconName, SharedString) {
        let title = self
            .workspace
            .upgrade()
            .map(|ws| {
                let sym = &ws.read(cx).active_symbol;
                let art_title = match &self.local {
                    TabPanelLocalState::Artifact {
                        title_hint, data, ..
                    } => data
                        .as_ref()
                        .map(|(a, _)| a.title.as_str())
                        .or(title_hint.as_deref()),
                    _ => None,
                };
                self.key.format_title(sym, art_title)
            })
            .unwrap_or_else(|| self.last_title.clone());
        (self.key.icon(), SharedString::from(title))
    }

    pub fn clear_inspected_cell(&mut self, cx: &mut Context<Self>) -> bool {
        if let TabPanelLocalState::Financials {
            inspected_cell,
            quick_explain_loading,
            quick_explain_result,
            ..
        } = &mut self.local
            && inspected_cell.take().is_some()
        {
            *quick_explain_loading = false;
            *quick_explain_result = None;
            cx.notify();
            return true;
        }
        false
    }
}

impl EventEmitter<PanelEvent> for WorkspaceTabPanel {}

impl Focusable for WorkspaceTabPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for WorkspaceTabPanel {
    fn panel_name(&self) -> &'static str {
        self.key.panel_name()
    }

    fn closable(&self, _cx: &App) -> bool {
        true
    }

    fn zoomable(&self, _cx: &App) -> bool {
        true
    }

    fn set_active(&mut self, active: bool, _window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.clone();
        let panel_id = PanelId::from(cx.entity_id());
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |ws, cx| {
                ws.on_panel_active_changed(&key, panel_id, active, cx);
            });
        }
    }

    fn on_added_to(
        &mut self,
        group: WeakEntity<TabGroup>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.tab_group = Some(group);
    }

    fn on_removed(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.clone();
        let panel_id = PanelId::from(cx.entity_id());
        self.tab_group = None;
        if let Some(ws) = self.workspace.upgrade() {
            ws.update(cx, |ws, cx| {
                ws.on_panel_removed(&key, panel_id, cx);
            });
        }
    }
}

impl Render for WorkspaceTabPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(ws_entity) = self.workspace.upgrade() else {
            return div().size_full().bg(theme::bg_root()).into_any_element();
        };
        let self_entity = cx.entity().clone();
        let ws = ws_entity.read(cx);
        let win_w: f32 = window.viewport_size().width.into();
        let center_w = (win_w - ws.sidebar_occupied_width()).max(0.0);

        match &mut self.local {
            TabPanelLocalState::Chart {
                candle_style,
                price_scale_mode,
                sub_indicator,
                show_sma10,
                show_boll,
                show_extended_hours,
                show_side_rail,
                side_rail_tab,
                visible_bars,
                pan_offset,
                pan_drag,
                hover_pos,
                hovered_idx,
                plot_bounds,
                series_cache,
                last_zoom_at,
                ..
            } => {
                let region = ws.active_market_region();
                let need_intraday_ind =
                    ws.chart_period.is_intraday() && *sub_indicator != SubChartIndicator::Volume;
                let cache_key = ChartSeriesCacheKey {
                    market_rev: ws.view_sync_rev(&self.key),
                    symbol: ws.active_symbol.clone(),
                    period: ws.chart_period,
                    region,
                    show_extended_hours: *show_extended_hours,
                    need_intraday_indicators: need_intraday_ind,
                };
                if series_cache.as_ref().is_none_or(|c| c.key != cache_key) {
                    let (all_bars_vec, indicators_opt, vwap_vec) = match ws.chart_period {
                        ChartPeriod::Intraday => {
                            let mut pts = slice_latest_trading_days(&ws.intraday_candles, 1);
                            if !*show_extended_hours {
                                let reg: Vec<Candle> = pts
                                    .iter()
                                    .filter(|c| {
                                        !classify_point_session(&c.date, region).is_extended()
                                    })
                                    .cloned()
                                    .collect();
                                if !reg.is_empty() {
                                    pts = reg;
                                }
                            }
                            let vw = compute_intraday_vwap(&pts);
                            let ind = (need_intraday_ind && !pts.is_empty()).then(|| {
                                Arc::new(calculate_technical_indicators("INTRADAY", &pts))
                            });
                            (pts, ind, vw)
                        }
                        ChartPeriod::FiveDay => {
                            let mut pts = slice_latest_trading_days(&ws.intraday_candles, 5);
                            if !*show_extended_hours {
                                let reg: Vec<Candle> = pts
                                    .iter()
                                    .filter(|c| {
                                        !classify_point_session(&c.date, region).is_extended()
                                    })
                                    .cloned()
                                    .collect();
                                if !reg.is_empty() {
                                    pts = reg;
                                }
                            }
                            let vw = compute_intraday_vwap(&pts);
                            let ind = (need_intraday_ind && !pts.is_empty()).then(|| {
                                Arc::new(calculate_technical_indicators("INTRADAY", &pts))
                            });
                            (pts, ind, vw)
                        }
                        ChartPeriod::Daily => (
                            ws.candles.clone(),
                            ws.indicators.clone().map(Arc::new),
                            Vec::new(),
                        ),
                        ChartPeriod::Weekly => {
                            let weekly_all = aggregate_candles_weekly(&ws.candles);
                            let ind = (!weekly_all.is_empty()).then(|| {
                                Arc::new(calculate_technical_indicators(
                                    &ws.active_symbol,
                                    &weekly_all,
                                ))
                            });
                            (weekly_all, ind, Vec::new())
                        }
                        ChartPeriod::Monthly => {
                            let monthly_all = aggregate_candles_monthly(&ws.candles);
                            let ind = (!monthly_all.is_empty()).then(|| {
                                Arc::new(calculate_technical_indicators(
                                    &ws.active_symbol,
                                    &monthly_all,
                                ))
                            });
                            (monthly_all, ind, Vec::new())
                        }
                    };
                    let bars_f64 = Arc::new(extract_candles_f64(&all_bars_vec));
                    *series_cache = Some(ChartSeriesCache {
                        key: cache_key,
                        all_bars: Arc::new(all_bars_vec),
                        bars_f64,
                        indicators: indicators_opt,
                        intraday_vwap: Arc::new(vwap_vec),
                    });
                }
                let cached = series_cache.as_ref().expect("series cache populated");
                let cached_all_bars = Arc::clone(&cached.all_bars);
                let cached_bars_f64 = Arc::clone(&cached.bars_f64);
                let cached_indicators = cached.indicators.clone();
                let cached_vwap = Arc::clone(&cached.intraday_vwap);
                let is_zooming =
                    last_zoom_at.is_some_and(|t| t.elapsed() < Duration::from_millis(140));

                let ws_period = ws_entity.downgrade();
                let ws_sma5 = ws_entity.downgrade();
                let ws_sma20 = ws_entity.downgrade();
                let ws_sma50 = ws_entity.downgrade();
                let ws_retry = ws_entity.downgrade();
                let ws_agent = ws_entity.downgrade();
                let self_period = self_entity.downgrade();
                let self_style = self_entity.downgrade();
                let self_scale = self_entity.downgrade();
                let self_preset = self_entity.downgrade();
                let self_sub = self_entity.downgrade();
                let self_sma10 = self_entity.downgrade();
                let self_boll = self_entity.downgrade();
                let self_ext = self_entity.downgrade();
                let self_rail = self_entity.downgrade();
                let self_rail_tab = self_entity.downgrade();
                let self_hover = self_entity.downgrade();
                let self_leave = self_entity.downgrade();
                let self_zoom = self_entity.downgrade();
                let self_step_zoom = self_entity.downgrade();
                let self_pan_start = self_entity.downgrade();
                let self_pan_move = self_entity.downgrade();
                let self_pan_end = self_entity.downgrade();
                let self_reset_vp = self_entity.downgrade();

                render_chart_view(
                    ChartViewProps {
                        symbol: &ws.active_symbol,
                        market_region: region,
                        currency_symbol: ws.active_currency_symbol(),
                        is_mock_mode: ws.services.finance.is_mock_mode(),
                        last_realtime_sync_at: ws.last_realtime_sync_at.as_deref(),
                        quote: ws.quotes.get(&ws.active_symbol),
                        profile: ws.current_profile(),
                        statements: ws.statements.as_ref(),
                        candles: &ws.candles,
                        all_bars: cached_all_bars,
                        bars_f64: cached_bars_f64,
                        indicators: cached_indicators,
                        intraday_vwap: cached_vwap,
                        is_loading_market: ws.is_loading_market,
                        is_loading_intraday: ws.is_loading_intraday,
                        market_error: ws.market_error.as_deref(),
                        intraday_notice: ws.intraday_notice.as_deref(),
                        chart_period: ws.chart_period,
                        candle_style: *candle_style,
                        price_scale_mode: *price_scale_mode,
                        sub_indicator: *sub_indicator,
                        show_sma5: ws.show_sma5,
                        show_sma10: *show_sma10,
                        show_sma20: ws.show_sma20,
                        show_sma50: ws.show_sma50,
                        show_boll: *show_boll,
                        show_extended_hours: *show_extended_hours,
                        show_side_rail: show_side_rail.unwrap_or(center_w >= 820.0),
                        side_rail_tab: *side_rail_tab,
                        visible_bars: *visible_bars,
                        pan_offset: *pan_offset,
                        is_panning: pan_drag.is_some(),
                        is_zooming,
                        hover_pos: *hover_pos,
                        hovered_idx: *hovered_idx,
                        plot_bounds: Arc::clone(plot_bounds),
                    },
                    ChartViewActions {
                        on_select_period: Rc::new(move |period, cx| {
                            let _ = self_period.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart {
                                    last_period,
                                    pan_offset,
                                    pan_drag,
                                    hover_pos,
                                    hovered_idx,
                                    zoom_scroll_accum,
                                    last_zoom_at,
                                    ..
                                } = &mut panel.local
                                {
                                    *last_period = period;
                                    *pan_offset = 0;
                                    *pan_drag = None;
                                    *hover_pos = None;
                                    *hovered_idx = None;
                                    *zoom_scroll_accum = 0.0;
                                    *last_zoom_at = None;
                                }
                                cx.notify();
                            });
                            let _ = ws_period.update(cx, |ws, cx| {
                                ws.set_chart_period(period, cx);
                            });
                        }),
                        on_select_candle_style: Rc::new(move |style, cx| {
                            let _ = self_style.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart { candle_style, .. } =
                                    &mut panel.local
                                {
                                    *candle_style = style;
                                    cx.notify();
                                }
                            });
                        }),
                        on_select_price_scale_mode: Rc::new(move |mode, cx| {
                            let _ = self_scale.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart {
                                    price_scale_mode, ..
                                } = &mut panel.local
                                {
                                    *price_scale_mode = mode;
                                    cx.notify();
                                }
                            });
                        }),
                        on_apply_range_preset: Rc::new(move |preset, cx| {
                            let _ = self_preset.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart {
                                    visible_bars,
                                    pan_offset,
                                    pan_drag,
                                    hovered_idx,
                                    hover_pos,
                                    series_cache,
                                    ..
                                } = &mut panel.local
                                {
                                    let total_bars = series_cache
                                        .as_ref()
                                        .map(|c| c.all_bars.len())
                                        .unwrap_or(0);
                                    let target = preset
                                        .bars()
                                        .min(total_bars.max(MIN_VISIBLE_BARS))
                                        .clamp(MIN_VISIBLE_BARS, MAX_VISIBLE_BARS);
                                    *visible_bars = target;
                                    *pan_offset = 0;
                                    *pan_drag = None;
                                    *hovered_idx = None;
                                    *hover_pos = None;
                                    cx.notify();
                                }
                            });
                        }),
                        on_select_sub_indicator: Rc::new(move |ind, cx| {
                            let _ = self_sub.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart { sub_indicator, .. } =
                                    &mut panel.local
                                {
                                    *sub_indicator = ind;
                                    cx.notify();
                                }
                            });
                        }),
                        on_toggle_sma5: Box::new(move |cx| {
                            let _ = ws_sma5.update(cx, |ws, cx| {
                                ws.show_sma5 = !ws.show_sma5;
                                ws.mark_market_dirty();
                                cx.notify();
                            });
                        }),
                        on_toggle_sma10: Box::new(move |cx| {
                            let _ = self_sma10.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart { show_sma10, .. } =
                                    &mut panel.local
                                {
                                    *show_sma10 = !*show_sma10;
                                    cx.notify();
                                }
                            });
                        }),
                        on_toggle_sma20: Box::new(move |cx| {
                            let _ = ws_sma20.update(cx, |ws, cx| {
                                ws.show_sma20 = !ws.show_sma20;
                                ws.mark_market_dirty();
                                cx.notify();
                            });
                        }),
                        on_toggle_sma50: Box::new(move |cx| {
                            let _ = ws_sma50.update(cx, |ws, cx| {
                                ws.show_sma50 = !ws.show_sma50;
                                ws.mark_market_dirty();
                                cx.notify();
                            });
                        }),
                        on_toggle_boll: Box::new(move |cx| {
                            let _ = self_boll.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart { show_boll, .. } =
                                    &mut panel.local
                                {
                                    *show_boll = !*show_boll;
                                    cx.notify();
                                }
                            });
                        }),
                        on_toggle_extended_hours: Box::new(move |cx| {
                            let _ = self_ext.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart {
                                    show_extended_hours,
                                    hover_pos,
                                    hovered_idx,
                                    ..
                                } = &mut panel.local
                                {
                                    *show_extended_hours = !*show_extended_hours;
                                    *hover_pos = None;
                                    *hovered_idx = None;
                                    cx.notify();
                                }
                            });
                        }),
                        on_toggle_side_rail: Box::new(move |cx| {
                            let _ = self_rail.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart { show_side_rail, .. } =
                                    &mut panel.local
                                {
                                    let current = show_side_rail.unwrap_or(center_w >= 820.0);
                                    *show_side_rail = Some(!current);
                                    cx.notify();
                                }
                            });
                        }),
                        on_select_side_rail_tab: Rc::new(move |tab, cx| {
                            let _ = self_rail_tab.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart { side_rail_tab, .. } =
                                    &mut panel.local
                                {
                                    *side_rail_tab = tab;
                                    cx.notify();
                                }
                            });
                        }),
                        on_retry: Rc::new(move |is_intraday, cx| {
                            let _ = ws_retry.update(cx, |ws, cx| {
                                let sym = ws.active_symbol.clone();
                                if is_intraday {
                                    ws.load_intraday_data(sym, true, cx);
                                } else {
                                    ws.load_symbol_data(sym, cx);
                                }
                            });
                        }),
                        on_ask_agent: Box::new(move |prompt, cx| {
                            let _ = ws_agent.update(cx, |ws, cx| {
                                ws.trigger_agent_prompt(
                                    prompt,
                                    Some("technical-analysis".to_string()),
                                    cx,
                                );
                            });
                        }),
                        on_hover_change: Rc::new(move |idx, pos, cx| {
                            let _ = self_hover.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart {
                                    hover_pos,
                                    hovered_idx,
                                    ..
                                } = &mut panel.local
                                {
                                    let idx_changed = *hovered_idx != Some(idx);
                                    let y_moved = hover_pos
                                        .map(|prev| (prev.y - pos.y).abs() >= px(2.0))
                                        .unwrap_or(true);
                                    if idx_changed || y_moved {
                                        *hovered_idx = Some(idx);
                                        *hover_pos = Some(pos);
                                        cx.notify();
                                    }
                                }
                            });
                        }),
                        on_hover_leave: Rc::new(move |cx| {
                            let _ = self_leave.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart {
                                    hover_pos,
                                    hovered_idx,
                                    pan_drag,
                                    ..
                                } = &mut panel.local
                                {
                                    let changed = hover_pos.take().is_some()
                                        || hovered_idx.take().is_some()
                                        || pan_drag.take().is_some();
                                    if changed {
                                        cx.notify();
                                    }
                                }
                            });
                        }),
                        on_zoom: Rc::new(move |delta_y, cursor_frac_x, cx| {
                            let _ = self_zoom.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart {
                                    visible_bars,
                                    pan_offset,
                                    series_cache,
                                    zoom_scroll_accum,
                                    last_zoom_at,
                                    ..
                                } = &mut panel.local
                                {
                                    let Some(step_delta) =
                                        accumulate_zoom_step(zoom_scroll_accum, delta_y)
                                    else {
                                        return;
                                    };
                                    let total_bars = series_cache
                                        .as_ref()
                                        .map(|c| c.all_bars.len())
                                        .unwrap_or(0);
                                    let (next_vis, next_pan) = zoom_viewport_around_cursor(
                                        *visible_bars,
                                        *pan_offset,
                                        total_bars,
                                        step_delta,
                                        cursor_frac_x,
                                    );
                                    if next_vis != *visible_bars || next_pan != *pan_offset {
                                        *visible_bars = next_vis;
                                        *pan_offset = next_pan;
                                        *last_zoom_at = Some(Instant::now());
                                        cx.notify();
                                    }
                                }
                            });
                        }),
                        on_step_zoom: Rc::new(move |zoom_in, cx| {
                            let _ = self_step_zoom.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart {
                                    visible_bars,
                                    pan_offset,
                                    series_cache,
                                    last_zoom_at,
                                    ..
                                } = &mut panel.local
                                {
                                    let total_bars = series_cache
                                        .as_ref()
                                        .map(|c| c.all_bars.len())
                                        .unwrap_or(0);
                                    let delta = if zoom_in { 10.0 } else { -10.0 };
                                    let (next_vis, next_pan) = zoom_viewport_around_cursor(
                                        *visible_bars,
                                        *pan_offset,
                                        total_bars,
                                        delta,
                                        0.85,
                                    );
                                    if next_vis != *visible_bars || next_pan != *pan_offset {
                                        *visible_bars = next_vis;
                                        *pan_offset = next_pan;
                                        *last_zoom_at = Some(Instant::now());
                                        cx.notify();
                                    }
                                }
                            });
                        }),
                        on_pan_start: Rc::new(move |mouse_x, cx| {
                            let _ = self_pan_start.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart {
                                    pan_offset,
                                    pan_drag,
                                    ..
                                } = &mut panel.local
                                {
                                    *pan_drag = Some((mouse_x, *pan_offset));
                                    cx.notify();
                                }
                            });
                        }),
                        on_pan_move: Rc::new(move |mouse_x, plot_w, cx| {
                            let _ = self_pan_move.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart {
                                    visible_bars,
                                    pan_offset,
                                    pan_drag: Some((start_x, start_pan)),
                                    hovered_idx,
                                    series_cache,
                                    ..
                                } = &mut panel.local
                                {
                                    let total_bars = series_cache
                                        .as_ref()
                                        .map(|c| c.all_bars.len())
                                        .unwrap_or(0);
                                    let take_n = (*visible_bars)
                                        .clamp(MIN_VISIBLE_BARS, MAX_VISIBLE_BARS)
                                        .min(total_bars.max(1));
                                    let max_pan = total_bars.saturating_sub(take_n) as isize;
                                    let dx = mouse_x - *start_x;
                                    let delta_bars =
                                        (dx / plot_w.max(120.0) * (take_n as f32)).round() as isize;
                                    let next = ((*start_pan as isize) + delta_bars)
                                        .clamp(0, max_pan)
                                        as usize;
                                    if next != *pan_offset {
                                        *pan_offset = next;
                                        *hovered_idx = None;
                                        cx.notify();
                                    }
                                }
                            });
                        }),
                        on_pan_end: Rc::new(move |cx| {
                            let _ = self_pan_end.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart { pan_drag, .. } = &mut panel.local
                                    && pan_drag.take().is_some()
                                {
                                    cx.notify();
                                }
                            });
                        }),
                        on_reset_viewport: Rc::new(move |cx| {
                            let _ = self_reset_vp.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Chart {
                                    visible_bars,
                                    pan_offset,
                                    pan_drag,
                                    hovered_idx,
                                    hover_pos,
                                    ..
                                } = &mut panel.local
                                {
                                    *visible_bars = 90;
                                    *pan_offset = 0;
                                    *pan_drag = None;
                                    *hovered_idx = None;
                                    *hover_pos = None;
                                    cx.notify();
                                }
                            });
                        }),
                    },
                )
                .into_any_element()
            }
            TabPanelLocalState::Financials {
                sub_tab,
                inspected_cell,
                quick_explain_loading,
                quick_explain_result,
                ..
            } => {
                let s_tab = self_entity.downgrade();
                let s_inspect = self_entity.downgrade();
                let s_clear = self_entity.downgrade();
                let s_quick = self_entity.downgrade();
                let ws_retry = ws_entity.downgrade();
                let ws_agent = ws_entity.downgrade();

                render_financials_view(
                    &ws.active_symbol,
                    ws.statements.as_ref(),
                    ws.is_loading_fundamentals,
                    ws.fundamentals_error.as_deref(),
                    *sub_tab,
                    inspected_cell.as_ref(),
                    FinancialsQuickExplainProps {
                        loading: *quick_explain_loading,
                        result: quick_explain_result.as_ref(),
                        on_quick_explain: Box::new(move |cell, cx| {
                            let _ = s_quick.update(cx, |panel, cx| {
                                panel.quick_explain_financial_cell(cell, cx);
                            });
                        }),
                    },
                    move |tab, cx| {
                        let _ = s_tab.update(cx, |panel, cx| {
                            if let TabPanelLocalState::Financials { sub_tab, .. } = &mut panel.local
                            {
                                *sub_tab = tab;
                                cx.notify();
                            }
                        });
                    },
                    move |cell, cx| {
                        let _ = s_inspect.update(cx, |panel, cx| {
                            if let TabPanelLocalState::Financials {
                                inspected_cell,
                                quick_explain_loading,
                                quick_explain_result,
                                ..
                            } = &mut panel.local
                            {
                                *inspected_cell = Some(cell);
                                *quick_explain_loading = false;
                                *quick_explain_result = None;
                                cx.notify();
                            }
                        });
                    },
                    move |cx| {
                        let _ = s_clear.update(cx, |panel, cx| {
                            panel.clear_inspected_cell(cx);
                        });
                    },
                    move |cx| {
                        let _ = ws_retry.update(cx, |ws, cx| {
                            let sym = ws.active_symbol.clone();
                            ws.load_symbol_data(sym, cx);
                        });
                    },
                    move |prompt, cx| {
                        let _ = ws_agent.update(cx, |ws, cx| {
                            ws.trigger_agent_prompt(
                                prompt,
                                Some("fundamental-analysis".to_string()),
                                cx,
                            );
                        });
                    },
                )
                .into_any_element()
            }
            TabPanelLocalState::Valuation => {
                let ws_wacc = ws_entity.downgrade();
                let ws_growth = ws_entity.downgrade();
                let ws_peers = ws_entity.downgrade();
                let ws_retry = ws_entity.downgrade();
                let ws_agent = ws_entity.downgrade();

                render_valuation_view(
                    &ws.active_symbol,
                    ws.active_currency_symbol(),
                    ws.wacc_pct,
                    ws.growth_pct,
                    ws.terminal_pct,
                    ws.dcf_result.as_ref(),
                    ws.is_loading_fundamentals,
                    ws.is_loading_peers,
                    ws.fundamentals_error.as_deref(),
                    &ws.peers,
                    move |delta, cx| {
                        let _ = ws_wacc.update(cx, |ws, cx| {
                            ws.wacc_pct = (ws.wacc_pct + delta).clamp(4.0, 20.0);
                            ws.recalculate_dcf(cx);
                        });
                    },
                    move |delta, cx| {
                        let _ = ws_growth.update(cx, |ws, cx| {
                            ws.growth_pct = (ws.growth_pct + delta).clamp(-10.0, 45.0);
                            ws.recalculate_dcf(cx);
                        });
                    },
                    move |cx| {
                        let _ = ws_peers.update(cx, |ws, cx| {
                            ws.compare_active_peers(cx);
                        });
                    },
                    move |cx| {
                        let _ = ws_retry.update(cx, |ws, cx| {
                            let sym = ws.active_symbol.clone();
                            ws.load_symbol_data(sym, cx);
                        });
                    },
                    move |prompt, cx| {
                        let _ = ws_agent.update(cx, |ws, cx| {
                            ws.trigger_agent_prompt(prompt, Some("dcf-valuation".to_string()), cx);
                        });
                    },
                )
                .into_any_element()
            }
            TabPanelLocalState::Artifact {
                data,
                is_loading,
                selected_evidence_id,
                explanations,
                explaining_evidence_id,
                batch_explaining,
                action_notice,
                ..
            } => {
                if *is_loading && data.is_none() {
                    return div()
                        .size_full()
                        .bg(theme::bg_root())
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_2p5()
                        .child(
                            Spinner::new()
                                .with_size(Size::Medium)
                                .color(theme::accent_text()),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child("正在加载研究产物与证据链..."),
                        )
                        .into_any_element();
                }

                let (art_ref, evs_slice): (Option<&ArtifactRecord>, &[EvidenceRefRecord]) =
                    match data {
                        Some((a, e)) => (Some(a), e.as_slice()),
                        None => (None, &[]),
                    };
                let fast_model_label = ws
                    .fast_llm_cfg
                    .as_ref()
                    .map(|c| c.model.as_str())
                    .unwrap_or("fast-model");
                let s_ev = self_entity.downgrade();
                let s_exp = self_entity.downgrade();
                let s_batch = self_entity.downgrade();
                let s_export = self_entity.downgrade();
                let ws_jump = ws_entity.downgrade();
                let ws_agent = ws_entity.downgrade();

                render_artifact_view(
                    ArtifactViewProps {
                        artifact: art_ref,
                        evidences: evs_slice,
                        selected_evidence_id: selected_evidence_id.as_deref(),
                        explanations,
                        explaining_evidence_id: explaining_evidence_id.as_deref(),
                        batch_explaining: *batch_explaining,
                        action_notice: action_notice.as_deref(),
                        fast_model_label,
                    },
                    ArtifactViewActions {
                        on_select_evidence: Rc::new(Box::new(move |ev_id, cx| {
                            let _ = s_ev.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Artifact {
                                    selected_evidence_id,
                                    ..
                                } = &mut panel.local
                                {
                                    *selected_evidence_id = Some(ev_id);
                                    cx.notify();
                                }
                            });
                        })),
                        on_explain_evidence: Rc::new(Box::new(move |ev_id, force, cx| {
                            let _ = s_exp.update(cx, |panel, cx| {
                                panel.explain_evidence(ev_id, force, cx);
                            });
                        })),
                        on_batch_explain: Box::new(move |cx| {
                            let _ = s_batch.update(cx, |panel, cx| {
                                panel.batch_explain_evidences(cx);
                            });
                        }),
                        on_jump_to_source: Rc::new(Box::new(move |sym, ep, window, cx| {
                            let _ = ws_jump.update(cx, |ws, cx| {
                                ws.jump_to_evidence_source(sym, ep, window, cx);
                            });
                        })),
                        on_export_markdown: Box::new(move |cx| {
                            let _ = s_export.update(cx, |panel, cx| {
                                panel.export_artifact_markdown(cx);
                            });
                        }),
                        on_ask_agent: Rc::new(Box::new(move |prompt, cx| {
                            let _ = ws_agent.update(cx, |ws, cx| {
                                ws.trigger_agent_prompt(prompt, None, cx);
                            });
                        })),
                    },
                )
                .into_any_element()
            }
            TabPanelLocalState::Settings => {
                let cred_status = ws.services.credential_status();
                let db_path = ws.services.db_path.display().to_string();
                let w_cat = ws_entity.downgrade();
                let w_theme = ws_entity.downgrade();
                let w_new_prof = ws_entity.downgrade();
                let w_sel_prof = ws_entity.downgrade();
                let w_proto = ws_entity.downgrade();
                let w_fetch = ws_entity.downgrade();
                let w_add_custom = ws_entity.downgrade();
                let w_add_fetched = ws_entity.downgrade();
                let w_rm_model = ws_entity.downgrade();
                let w_toggle_cap = ws_entity.downgrade();
                let w_open_wb = ws_entity.downgrade();
                let w_wb_sel = ws_entity.downgrade();
                let w_wb_assign = ws_entity.downgrade();
                let w_wb_clear = ws_entity.downgrade();
                let w_wb_all_light = ws_entity.downgrade();
                let w_wb_goto_ai = ws_entity.downgrade();
                let w_save = ws_entity.downgrade();
                let w_test = ws_entity.downgrade();
                let w_delete = ws_entity.downgrade();
                let w_fmp = ws_entity.downgrade();
                let w_mock = ws_entity.downgrade();
                let w_clear_mc = ws_entity.downgrade();
                let w_mem = ws_entity.downgrade();
                let w_sbx_install = ws_entity.downgrade();
                let w_sbx_verify = ws_entity.downgrade();
                let w_sbx_clear = ws_entity.downgrade();
                let w_sbx_cfg = ws_entity.downgrade();
                let w_budget = ws_entity.downgrade();

                render_settings_view(
                    SettingsViewProps {
                        category: ws.settings_category,
                        is_dark_theme: theme::is_dark(),
                        is_mock_data: ws.services.finance.is_mock_mode(),
                        fmp_caps: &ws.fmp_caps,
                        fmp_masked_preview: ws.fmp_masked_preview.as_deref(),
                        fmp_status_msg: ws.fmp_status_msg.as_deref(),
                        fmp_key_input: &ws.fmp_key_input,
                        llm_profiles: &ws.llm_profiles,
                        active_primary_llm: ws.active_llm_cfg.as_ref(),
                        active_fast_llm: ws.fast_llm_cfg.as_ref(),
                        editing_profile_id: ws.editing_profile_id.as_deref(),
                        selected_llm_kind: ws.selected_llm_kind,
                        llm_name_input: &ws.llm_name_input,
                        llm_model_input: &ws.llm_model_input,
                        llm_base_url_input: &ws.llm_base_url_input,
                        llm_key_input: &ws.llm_key_input,
                        llm_custom_model_input: &ws.llm_custom_model_input,
                        editing_profile_models: &ws.editing_profile_models,
                        fetched_remote_models: &ws.fetched_remote_models,
                        llm_fetching_models: ws.llm_fetching_models,
                        llm_testing: ws.llm_testing,
                        llm_test_report: ws.llm_test_report.as_ref(),
                        llm_status_msg: ws.llm_status_msg.as_deref(),
                        model_task_assignments: &ws.model_task_assignments,
                        selected_workbench_task: ws.selected_workbench_task,
                        workbench_status_msg: ws.workbench_status_msg.as_deref(),
                        credential_status: &cred_status,
                        db_path: &db_path,
                        sandbox_status: &ws.sandbox_status,
                        sandbox_config: &ws.sandbox_config,
                        sandbox_status_msg: ws.sandbox_status_msg.as_deref(),
                        sandbox_busy: ws.sandbox_busy,
                        market_cache_stats: ws.market_cache_stats,
                        agent_budget: &ws.agent_budget,
                        skills: &ws.skills,
                    },
                    move |cat, cx| {
                        let _ = w_cat.update(cx, |ws, cx| {
                            ws.settings_category = cat;
                            ws.sandbox_status = ws.services.sandbox_status();
                            if cat == SettingsCategory::MarketData {
                                ws.refresh_market_cache_stats(cx);
                            }
                            ws.mark_settings_dirty();
                            cx.notify();
                        });
                    },
                    move |mode, cx| {
                        let _ = w_theme.update(cx, |ws, cx| {
                            theme::apply_folio_theme(mode, cx);
                            ws.mark_settings_dirty();
                            cx.notify();
                        });
                    },
                    AiSettingsCallbacks {
                        on_new_profile: Box::new(move |window, cx| {
                            let _ = w_new_prof.update(cx, |ws, cx| {
                                ws.start_new_llm_profile(window, cx);
                            });
                        }),
                        on_select_profile: Rc::new(Box::new(move |id, window, cx| {
                            let _ = w_sel_prof.update(cx, |ws, cx| {
                                ws.select_llm_profile_to_edit(id, window, cx);
                            });
                        })),
                        on_select_protocol: Rc::new(Box::new(move |kind, window, cx| {
                            let _ = w_proto.update(cx, |ws, cx| {
                                ws.select_llm_protocol(kind, window, cx);
                            });
                        })),
                        on_fetch_models: Box::new(move |cx| {
                            let _ = w_fetch.update(cx, |ws, cx| {
                                ws.fetch_remote_models_for_editing(cx);
                            });
                        }),
                        on_add_custom_model: Box::new(move |window, cx| {
                            let _ = w_add_custom.update(cx, |ws, cx| {
                                ws.add_custom_model_to_editing(window, cx);
                            });
                        }),
                        on_add_fetched_model: Rc::new(Box::new(move |m, window, cx| {
                            let _ = w_add_fetched.update(cx, |ws, cx| {
                                ws.add_fetched_model_to_editing(m, window, cx);
                            });
                        })),
                        on_remove_model: Rc::new(Box::new(move |m, cx| {
                            let _ = w_rm_model.update(cx, |ws, cx| {
                                ws.remove_model_from_editing(m, cx);
                            });
                        })),
                        on_toggle_model_capability: Rc::new(Box::new(
                            move |pid, model, caps, cx| {
                                let _ = w_toggle_cap.update(cx, |ws, cx| {
                                    ws.toggle_model_capability(pid, model, caps, cx);
                                });
                            },
                        )),
                        on_open_workbench: Box::new(move |cx| {
                            let _ = w_open_wb.update(cx, |ws, cx| {
                                ws.settings_category = SettingsCategory::ModelWorkbench;
                                ws.mark_settings_dirty();
                                cx.notify();
                            });
                        }),
                        on_save_profile: Box::new(move |set_primary, set_fast, window, cx| {
                            let _ = w_save.update(cx, |ws, cx| {
                                ws.save_llm_profile(set_primary, set_fast, window, cx);
                            });
                        }),
                        on_test_connection: Box::new(move |cx| {
                            let _ = w_test.update(cx, |ws, cx| {
                                ws.test_llm_connection(cx);
                            });
                        }),
                        on_delete_profile: Box::new(move |window, cx| {
                            let _ = w_delete.update(cx, |ws, cx| {
                                ws.delete_editing_llm_profile(window, cx);
                            });
                        }),
                    },
                    ModelWorkbenchCallbacks {
                        on_select_task: Rc::new(Box::new(move |task, cx| {
                            let _ = w_wb_sel.update(cx, |ws, cx| {
                                ws.select_workbench_task(task, cx);
                            });
                        })),
                        on_assign_task_model: Rc::new(Box::new(move |task, pid, model, cx| {
                            let _ = w_wb_assign.update(cx, |ws, cx| {
                                ws.assign_workbench_task_model(task, pid, model, cx);
                            });
                        })),
                        on_clear_task_model: Rc::new(Box::new(move |task, cx| {
                            let _ = w_wb_clear.update(cx, |ws, cx| {
                                ws.clear_workbench_task_model(task, cx);
                            });
                        })),
                        on_apply_all_lightweight: Rc::new(Box::new(move |pid, model, cx| {
                            let _ = w_wb_all_light.update(cx, |ws, cx| {
                                ws.apply_workbench_model_to_all_lightweight(pid, model, cx);
                            });
                        })),
                        on_open_model_settings: Box::new(move |cx| {
                            let _ = w_wb_goto_ai.update(cx, |ws, cx| {
                                ws.settings_category = SettingsCategory::AiProviders;
                                ws.mark_settings_dirty();
                                cx.notify();
                            });
                        }),
                    },
                    MarketSettingsCallbacks {
                        on_verify_fmp: Box::new(move |window, cx| {
                            let _ = w_fmp.update(cx, |ws, cx| ws.verify_fmp_key(window, cx));
                        }),
                        on_switch_mock_data: Box::new(move |window, cx| {
                            let _ = w_mock.update(cx, |ws, cx| ws.switch_to_mock_data(window, cx));
                        }),
                        on_clear_market_cache: Box::new(move |cx| {
                            let _ = w_clear_mc.update(cx, |ws, cx| ws.clear_market_cache(cx));
                        }),
                        on_enable_memory_mode: Box::new(move |cx| {
                            let _ = w_mem.update(cx, |ws, cx| {
                                let _ = ws.services.enable_memory_credentials();
                                ws.mark_settings_dirty();
                                cx.notify();
                            });
                        }),
                    },
                    SandboxSettingsCallbacks {
                        on_install: Box::new(move |cx| {
                            let _ = w_sbx_install.update(cx, |ws, cx| {
                                ws.install_sandbox_runtime(cx);
                            });
                        }),
                        on_verify: Box::new(move |cx| {
                            let _ = w_sbx_verify.update(cx, |ws, cx| {
                                ws.verify_sandbox_runtime(cx);
                            });
                        }),
                        on_clear_cache: Box::new(move |cx| {
                            let _ = w_sbx_clear.update(cx, |ws, cx| {
                                ws.clear_sandbox_cwasm_cache(cx);
                            });
                        }),
                        on_update_config: Rc::new(Box::new(move |cfg: SandboxConfig, cx| {
                            let _ = w_sbx_cfg.update(cx, |ws, cx| {
                                ws.update_sandbox_config(cfg, cx);
                            });
                        })),
                    },
                    AgentSettingsCallbacks {
                        on_update_budget: Rc::new(Box::new(move |policy: BudgetPolicy, cx| {
                            let _ = w_budget.update(cx, |ws, cx| {
                                ws.update_agent_budget(policy, cx);
                            });
                        })),
                    },
                )
                .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_key_symbol_binding_and_title_formatting() {
        assert!(TabKey::Chart.is_symbol_bound());
        assert!(TabKey::Financials.is_symbol_bound());
        assert!(TabKey::Valuation.is_symbol_bound());
        assert!(!TabKey::Artifact("a1".to_string()).is_symbol_bound());
        assert!(!TabKey::Settings.is_symbol_bound());

        assert_eq!(TabKey::Chart.format_title("NVDA", None), "行情图表");
        assert_eq!(TabKey::Financials.format_title("0700.HK", None), "财务报表");
        assert_eq!(
            TabKey::Valuation.format_title("600519.SS", None),
            "DCF 与估值"
        );
        assert_eq!(TabKey::Settings.format_title("NVDA", None), "工作区设置");

        let long_title = "英伟达 2026 财年第四季度业绩拆解与竞争壁垒备忘录";
        let formatted = TabKey::Artifact("a1".to_string()).format_title("NVDA", Some(long_title));
        assert!(formatted.ends_with("..."));
        assert_eq!(formatted.chars().count(), 19);
    }
}
