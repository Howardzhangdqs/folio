use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::{
    App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window,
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
    aggregate_candles_weekly, calculate_technical_indicators, localized_display_name,
    slice_latest_trading_days,
};
use folio_sandbox::SandboxConfig;
use folio_storage::{
    ArtifactRecord, EvidenceExplanationRecord, EvidenceRefRecord, FastInsightRecord,
};

use crate::charts::candlestick::ChartPeriod;
use crate::charts::series_chart::SeriesChartHoverState;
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
use super::artifact_view::{
    ArtifactSubTab, ArtifactViewActions, ArtifactViewProps, artifact_kind_icon,
    artifact_kind_short_label, render_artifact_view,
};
use super::chart_view::{ChartSideRailTab, ChartViewActions, ChartViewProps, render_chart_view};
use super::financials_view::{
    FinancialsQuickExplainProps, InspectedCellEvidence, StatementSubTab, render_financials_view,
};
use super::json_view::{JsonViewAction, JsonViewState};
use super::valuation_view::render_valuation_view;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TabKey {
    Stock(String),
    Artifact(String),
    Settings,
}

impl TabKey {
    pub fn panel_name(&self) -> &'static str {
        match self {
            Self::Stock(_) => "folio.stock",
            Self::Artifact(_) => "folio.artifact",
            Self::Settings => "folio.settings",
        }
    }

    #[cfg(test)]
    pub fn is_symbol_bound(&self) -> bool {
        matches!(self, Self::Stock(_))
    }

    pub fn symbol(&self) -> Option<&str> {
        match self {
            Self::Stock(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn icon(&self) -> IconName {
        match self {
            Self::Stock(_) => IconName::ChartCandlestick,
            Self::Artifact(_) => IconName::FileText,
            Self::Settings => IconName::Settings,
        }
    }

    pub fn format_title(&self, artifact_title: Option<&str>) -> String {
        match self {
            Self::Stock(sym) => sym.clone(),
            Self::Artifact(_) => {
                let raw = artifact_title.unwrap_or("研究报告");
                truncate_title(raw, 18)
            }
            Self::Settings => "工作区设置".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StockSubTab {
    Chart,
    Financials,
    Valuation,
}

impl StockSubTab {
    pub const ALL: [Self; 3] = [Self::Chart, Self::Financials, Self::Valuation];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Chart => "行情图表",
            Self::Financials => "财务报表",
            Self::Valuation => "DCF 与估值",
        }
    }

    pub fn icon(&self) -> IconName {
        match self {
            Self::Chart => IconName::ChartCandlestick,
            Self::Financials => IconName::Table,
            Self::Valuation => IconName::Calculator,
        }
    }
}

#[derive(Debug, Clone)]
pub enum TabHeaderMeta {
    Stock {
        symbol: String,
        short_name: Option<String>,
        region_short: &'static str,
        change_pct_text: Option<String>,
        change_color: Hsla,
        tooltip_text: String,
    },
    Report {
        icon: IconName,
        kind_label: &'static str,
        title: String,
        full_title: String,
    },
    Settings {
        title: String,
    },
}

fn market_region_short(region: MarketRegion) -> &'static str {
    match region {
        MarketRegion::Us => "美",
        MarketRegion::Hk => "港",
        MarketRegion::Cn => "A",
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

pub struct ChartLocalState {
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
}

impl Default for ChartLocalState {
    fn default() -> Self {
        Self {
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
        }
    }
}

pub struct FinancialsLocalState {
    sub_tab: StatementSubTab,
    inspected_cell: Option<InspectedCellEvidence>,
    quick_explain_loading: bool,
    quick_explain_result: Option<FastInsightRecord>,
}

impl Default for FinancialsLocalState {
    fn default() -> Self {
        Self {
            sub_tab: StatementSubTab::Income,
            inspected_cell: None,
            quick_explain_loading: false,
            quick_explain_result: None,
        }
    }
}

pub enum TabPanelLocalState {
    Stock {
        symbol: String,
        active_sub_tab: StockSubTab,
        chart: ChartLocalState,
        financials: FinancialsLocalState,
    },
    Artifact {
        title_hint: Option<String>,
        data: Option<(ArtifactRecord, Vec<EvidenceRefRecord>)>,
        supporting_artifacts: Vec<ArtifactRecord>,
        active_supporting_id: Option<String>,
        active_sub_tab: ArtifactSubTab,
        is_loading: bool,
        selected_evidence_id: Option<String>,
        explanations: HashMap<String, EvidenceExplanationRecord>,
        explaining_evidence_id: Option<String>,
        batch_explaining: bool,
        action_notice: Option<String>,
        json_view: JsonViewState,
        series_hover: SeriesChartHoverState,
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
    last_header_sig: String,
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
        let initial_title = key.format_title(title_hint.as_deref());
        let local = match &key {
            TabKey::Stock(sym) => TabPanelLocalState::Stock {
                symbol: {
                    let s = FolioWorkspace::normalize_symbol(sym);
                    if s.is_empty() {
                        FolioWorkspace::normalize_symbol(initial_symbol)
                    } else {
                        s
                    }
                },
                active_sub_tab: StockSubTab::Chart,
                chart: ChartLocalState::default(),
                financials: FinancialsLocalState::default(),
            },
            TabKey::Artifact(_) => TabPanelLocalState::Artifact {
                title_hint,
                data: None,
                supporting_artifacts: Vec::new(),
                active_supporting_id: None,
                active_sub_tab: ArtifactSubTab::Report,
                is_loading: services.is_some(),
                selected_evidence_id: None,
                explanations: HashMap::new(),
                explaining_evidence_id: None,
                batch_explaining: false,
                action_notice: None,
                json_view: JsonViewState::default(),
                series_hover: SeriesChartHoverState::default(),
            },
            TabKey::Settings => TabPanelLocalState::Settings,
        };

        let _ws_sub = cx.observe(ws_entity, |this, ws, cx| {
            let (rev, period, title, header_sig) = {
                let ws_ref = ws.read(cx);
                let rev = ws_ref.view_sync_rev(&this.key);
                let period = this
                    .key
                    .symbol()
                    .and_then(|sym| ws_ref.symbol_state(sym))
                    .map(|st| st.chart_period)
                    .unwrap_or(ChartPeriod::Daily);
                let art_title = match &this.local {
                    TabPanelLocalState::Artifact {
                        title_hint, data, ..
                    } => data
                        .as_ref()
                        .map(|(a, _)| a.title.clone())
                        .or_else(|| title_hint.clone()),
                    _ => None,
                };
                let title = this.key.format_title(art_title.as_deref());
                let header_sig = match &this.key {
                    TabKey::Stock(sym) => {
                        let q = ws_ref.quotes.get(sym);
                        let name = localized_display_name(sym).unwrap_or("");
                        format!(
                            "{sym}|{name}|{:?}|{:?}",
                            q.and_then(|q| q.change_percent),
                            ws_ref.market_region_for(sym)
                        )
                    }
                    _ => title.clone(),
                };
                (rev, period, title, header_sig)
            };

            let stamp = (rev, theme::is_dark(), theme::is_red_up());
            if stamp == this.last_sync_stamp && this.last_header_sig == header_sig {
                return;
            }
            this.last_sync_stamp = stamp;

            if let TabPanelLocalState::Stock { chart, .. } = &mut this.local
                && chart.last_period != period
            {
                chart.last_period = period;
                chart.pan_offset = 0;
                chart.pan_drag = None;
                chart.hover_pos = None;
                chart.hovered_idx = None;
                chart.zoom_scroll_accum = 0.0;
                chart.last_zoom_at = None;
            }

            if this.last_title != title || this.last_header_sig != header_sig {
                this.last_title = title;
                this.last_header_sig = header_sig;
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
            last_header_sig: String::new(),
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
            let detail = services.load_artifact_bundle(&artifact_id).await;
            let _ = tx.send(detail);
        });
        cx.spawn(async move |this, cx| {
            let detail = rx.await.ok().flatten();
            let _ = this.update(cx, |panel, cx| {
                if let TabPanelLocalState::Artifact {
                    data,
                    supporting_artifacts,
                    active_supporting_id,
                    active_sub_tab,
                    is_loading,
                    selected_evidence_id,
                    title_hint,
                    explanations,
                    json_view,
                    ..
                } = &mut panel.local
                {
                    *is_loading = false;
                    if let Some(bundle) = detail {
                        let art = bundle.artifact;
                        let evs = bundle.evidences;
                        *selected_evidence_id = evs.first().map(|e| e.id.clone());
                        *title_hint = Some(art.title.clone());
                        *explanations = bundle.explanations;
                        *supporting_artifacts = bundle.supporting_artifacts;
                        if let Some(active_id) = active_supporting_id.as_deref()
                            && !supporting_artifacts.iter().any(|s| s.id == active_id)
                        {
                            *active_supporting_id = None;
                        }
                        if active_supporting_id.is_none()
                            && let Some(first_sup) = supporting_artifacts.first()
                        {
                            *active_supporting_id = Some(first_sup.id.clone());
                        }
                        if *active_sub_tab == ArtifactSubTab::Supporting
                            && supporting_artifacts.is_empty()
                        {
                            *active_sub_tab = ArtifactSubTab::Report;
                        }
                        *json_view = JsonViewState::default();
                        let next_title = panel.key.format_title(Some(&art.title));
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

    pub fn select_supporting_artifact(
        &mut self,
        supporting_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let TabPanelLocalState::Artifact {
            active_supporting_id,
            active_sub_tab,
            json_view,
            series_hover,
            ..
        } = &mut self.local
        {
            if supporting_id.is_some() {
                *active_supporting_id = supporting_id;
                *active_sub_tab = ArtifactSubTab::Supporting;
            } else {
                *active_sub_tab = ArtifactSubTab::Report;
            }
            *json_view = JsonViewState::default();
            series_hover.clear();
            cx.notify();
        }
    }

    pub fn set_stock_sub_tab(&mut self, tab: StockSubTab, cx: &mut Context<Self>) {
        if let TabPanelLocalState::Stock { active_sub_tab, .. } = &mut self.local {
            *active_sub_tab = tab;
            cx.notify();
        }
    }

    pub fn active_stock_sub_tab(&self) -> Option<StockSubTab> {
        match &self.local {
            TabPanelLocalState::Stock { active_sub_tab, .. } => Some(*active_sub_tab),
            _ => None,
        }
    }

    pub fn set_financials_sub_tab(&mut self, tab: StatementSubTab, cx: &mut Context<Self>) {
        if let TabPanelLocalState::Stock { financials, .. } = &mut self.local {
            financials.sub_tab = tab;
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
            data: Some((art, evs)),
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
        let artifact_id = evs
            .iter()
            .find(|e| e.id == evidence_id)
            .map(|e| e.artifact_id.clone())
            .unwrap_or_else(|| art.id.clone());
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
        let TabPanelLocalState::Stock { financials, .. } = &mut self.local else {
            return;
        };
        if financials.quick_explain_loading {
            return;
        }
        financials.quick_explain_loading = true;
        financials.quick_explain_result = None;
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
                if let TabPanelLocalState::Stock { financials, .. } = &mut panel.local {
                    financials.quick_explain_loading = false;
                    match res {
                        Ok(rec) => financials.quick_explain_result = Some(rec),
                        Err(err) => {
                            financials.quick_explain_result = Some(FastInsightRecord {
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

    pub fn tab_meta(&self, cx: &App) -> TabHeaderMeta {
        match &self.key {
            TabKey::Stock(sym) => {
                let norm = FolioWorkspace::normalize_symbol(sym);
                let (region, short_name, change_pct_text, change_color, tooltip_text) = self
                    .workspace
                    .upgrade()
                    .map(|ws_entity| {
                        let ws = ws_entity.read(cx);
                        let region = ws.market_region_for(&norm);
                        let profile = ws.profile_for(&norm);
                        let loc_name = localized_display_name(&norm);
                        let short_name = loc_name.map(str::to_string).filter(|n| n != &norm);
                        let full_name = loc_name
                            .map(str::to_string)
                            .or_else(|| profile.map(|p| p.company_name.clone()))
                            .unwrap_or_else(|| norm.clone());
                        let (pct_text, pct_color) = match ws.quotes.get(&norm).and_then(|q| q.change_percent) {
                            Some(pct) => {
                                let text = format!("{pct:+.2}%");
                                let color = if pct > 0.0 {
                                    theme::market_gain_color(region)
                                } else if pct < 0.0 {
                                    theme::market_loss_color(region)
                                } else {
                                    theme::text_muted()
                                };
                                (Some(text), color)
                            }
                            None => (None, theme::text_muted()),
                        };
                        let tooltip = format!("{norm} · {full_name} ({})", region.label_zh());
                        (region, short_name, pct_text, pct_color, tooltip)
                    })
                    .unwrap_or_else(|| {
                        let region = MarketRegion::detect(&norm, None, None);
                        let short_name = localized_display_name(&norm)
                            .map(str::to_string)
                            .filter(|n| n != &norm);
                        (
                            region,
                            short_name,
                            None,
                            theme::text_muted(),
                            norm.clone(),
                        )
                    });
                TabHeaderMeta::Stock {
                    symbol: norm,
                    short_name,
                    region_short: market_region_short(region),
                    change_pct_text,
                    change_color,
                    tooltip_text,
                }
            }
            TabKey::Artifact(_) => {
                let (kind, full_title) = match &self.local {
                    TabPanelLocalState::Artifact {
                        title_hint, data, ..
                    } => {
                        if let Some((art, _)) = data {
                            (art.kind.as_str(), art.title.clone())
                        } else {
                            (
                                "research_report",
                                title_hint
                                    .clone()
                                    .unwrap_or_else(|| "研究报告".to_string()),
                            )
                        }
                    }
                    _ => ("research_report", self.last_title.clone()),
                };
                TabHeaderMeta::Report {
                    icon: artifact_kind_icon(kind),
                    kind_label: artifact_kind_short_label(kind),
                    title: truncate_title(&full_title, 18),
                    full_title,
                }
            }
            TabKey::Settings => TabHeaderMeta::Settings {
                title: "工作区设置".to_string(),
            },
        }
    }

    pub fn clear_inspected_cell(&mut self, cx: &mut Context<Self>) -> bool {
        if let TabPanelLocalState::Stock { financials, .. } = &mut self.local
            && financials.inspected_cell.take().is_some()
        {
            financials.quick_explain_loading = false;
            financials.quick_explain_result = None;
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
            TabPanelLocalState::Stock {
                symbol,
                active_sub_tab,
                chart,
                financials,
            } => {
                let sym = symbol.clone();
                let region = ws.market_region_for(&sym);
                let cur_sym = ws.currency_symbol_for(&sym);
                let stock_state = ws.symbol_state(&sym);
                let active_sub = *active_sub_tab;
                let company_hint = localized_display_name(&sym)
                    .map(str::to_string)
                    .or_else(|| ws.profile_for(&sym).map(|p| p.company_name.clone()))
                    .unwrap_or_else(|| region.label_zh().to_string());

                let mut sub_tab_bar = div()
                    .h(px(34.0))
                    .w_full()
                    .flex_shrink_0()
                    .px_3()
                    .bg(theme::bg_root())
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2();

                let mut left_tabs = div().h_full().flex_shrink_0().flex().items_stretch().gap_1();
                for sub in StockSubTab::ALL {
                    let is_active = sub == active_sub;
                    let self_sub = self_entity.downgrade();
                    left_tabs = left_tabs.child(
                        div()
                            .id((
                                SharedString::from(format!("stock-subtab-{sym}")),
                                sub as usize,
                            ))
                            .h_full()
                            .px_2p5()
                            .whitespace_nowrap()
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
                                gpui_kit::transparent_black()
                            })
                            .hover(|s| s.text_color(theme::text_primary()).bg(theme::bg_hover()))
                            .active(|s| s.bg(theme::bg_active_tab()))
                            .on_click(move |_, _, cx| {
                                let _ = self_sub.update(cx, |panel, cx| {
                                    panel.set_stock_sub_tab(sub, cx);
                                });
                            })
                            .child(theme::icon_xs(
                                sub.icon(),
                                if is_active {
                                    theme::accent_text()
                                } else {
                                    theme::text_muted()
                                },
                            ))
                            .child(sub.label()),
                    );
                }

                sub_tab_bar = sub_tab_bar.child(left_tabs).child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(theme::mono_font())
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .child(sym.clone()),
                        )
                        .child(div().truncate().child(company_hint)),
                );

                let body_el = match active_sub {
                    StockSubTab::Chart => {
                        let chart_period = stock_state
                            .map(|s| s.chart_period)
                            .unwrap_or(ChartPeriod::Daily);
                        let empty_candles: &[Candle] = &[];
                        let candles = stock_state
                            .map(|s| s.candles.as_slice())
                            .unwrap_or(empty_candles);
                        let intraday_candles = stock_state
                            .map(|s| s.intraday_candles.as_slice())
                            .unwrap_or(empty_candles);
                        let indicators = stock_state.and_then(|s| s.indicators.as_ref());
                        let is_loading_market =
                            stock_state.is_none_or(|s| s.is_loading_market);
                        let is_loading_intraday =
                            stock_state.is_some_and(|s| s.is_loading_intraday);
                        let market_error = stock_state.and_then(|s| s.market_error.as_deref());
                        let intraday_notice =
                            stock_state.and_then(|s| s.intraday_notice.as_deref());
                        let last_realtime_sync_at =
                            stock_state.and_then(|s| s.last_realtime_sync_at.as_deref());
                        let statements = stock_state.and_then(|s| s.statements.as_ref());
                        let show_sma5 = stock_state.is_none_or(|s| s.show_sma5);
                        let show_sma20 = stock_state.is_none_or(|s| s.show_sma20);
                        let show_sma50 = stock_state.is_none_or(|s| s.show_sma50);

                        let need_intraday_ind = chart_period.is_intraday()
                            && chart.sub_indicator != SubChartIndicator::Volume;
                        let cache_key = ChartSeriesCacheKey {
                            market_rev: ws.view_sync_rev(&self.key),
                            symbol: sym.clone(),
                            period: chart_period,
                            region,
                            show_extended_hours: chart.show_extended_hours,
                            need_intraday_indicators: need_intraday_ind,
                        };
                        if chart.series_cache.as_ref().is_none_or(|c| c.key != cache_key) {
                            let (all_bars_vec, indicators_opt, vwap_vec) = match chart_period {
                                ChartPeriod::Intraday => {
                                    let mut pts = slice_latest_trading_days(intraday_candles, 1);
                                    if !chart.show_extended_hours {
                                        let reg: Vec<Candle> = pts
                                            .iter()
                                            .filter(|c| {
                                                !classify_point_session(&c.date, region)
                                                    .is_extended()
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
                                    let mut pts = slice_latest_trading_days(intraday_candles, 5);
                                    if !chart.show_extended_hours {
                                        let reg: Vec<Candle> = pts
                                            .iter()
                                            .filter(|c| {
                                                !classify_point_session(&c.date, region)
                                                    .is_extended()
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
                                    candles.to_vec(),
                                    indicators.cloned().map(Arc::new),
                                    Vec::new(),
                                ),
                                ChartPeriod::Weekly => {
                                    let weekly_all = aggregate_candles_weekly(candles);
                                    let ind = (!weekly_all.is_empty()).then(|| {
                                        Arc::new(calculate_technical_indicators(&sym, &weekly_all))
                                    });
                                    (weekly_all, ind, Vec::new())
                                }
                                ChartPeriod::Monthly => {
                                    let monthly_all = aggregate_candles_monthly(candles);
                                    let ind = (!monthly_all.is_empty()).then(|| {
                                        Arc::new(calculate_technical_indicators(&sym, &monthly_all))
                                    });
                                    (monthly_all, ind, Vec::new())
                                }
                            };
                            let bars_f64 = Arc::new(extract_candles_f64(&all_bars_vec));
                            chart.series_cache = Some(ChartSeriesCache {
                                key: cache_key,
                                all_bars: Arc::new(all_bars_vec),
                                bars_f64,
                                indicators: indicators_opt,
                                intraday_vwap: Arc::new(vwap_vec),
                            });
                        }
                        let cached = chart.series_cache.as_ref().expect("series cache populated");
                        let cached_all_bars = Arc::clone(&cached.all_bars);
                        let cached_bars_f64 = Arc::clone(&cached.bars_f64);
                        let cached_indicators = cached.indicators.clone();
                        let cached_vwap = Arc::clone(&cached.intraday_vwap);
                        let is_zooming = chart
                            .last_zoom_at
                            .is_some_and(|t| t.elapsed() < Duration::from_millis(140));

                        let ws_period = ws_entity.downgrade();
                        let ws_sma5 = ws_entity.downgrade();
                        let ws_sma20 = ws_entity.downgrade();
                        let ws_sma50 = ws_entity.downgrade();
                        let ws_retry = ws_entity.downgrade();
                        let ws_agent = ws_entity.downgrade();
                        let sym_period = sym.clone();
                        let sym_sma5 = sym.clone();
                        let sym_sma20 = sym.clone();
                        let sym_sma50 = sym.clone();
                        let sym_retry = sym.clone();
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
                                symbol: &sym,
                                market_region: region,
                                currency_symbol: cur_sym,
                                is_mock_mode: ws.services.finance.is_mock_mode(),
                                last_realtime_sync_at,
                                quote: ws.quotes.get(&sym),
                                profile: ws.profile_for(&sym),
                                statements,
                                candles,
                                all_bars: cached_all_bars,
                                bars_f64: cached_bars_f64,
                                indicators: cached_indicators,
                                intraday_vwap: cached_vwap,
                                is_loading_market,
                                is_loading_intraday,
                                market_error,
                                intraday_notice,
                                chart_period,
                                candle_style: chart.candle_style,
                                price_scale_mode: chart.price_scale_mode,
                                sub_indicator: chart.sub_indicator,
                                show_sma5,
                                show_sma10: chart.show_sma10,
                                show_sma20,
                                show_sma50,
                                show_boll: chart.show_boll,
                                show_extended_hours: chart.show_extended_hours,
                                show_side_rail: chart.show_side_rail.unwrap_or(center_w >= 820.0),
                                side_rail_tab: chart.side_rail_tab,
                                visible_bars: chart.visible_bars,
                                pan_offset: chart.pan_offset,
                                is_panning: chart.pan_drag.is_some(),
                                is_zooming,
                                hover_pos: chart.hover_pos,
                                hovered_idx: chart.hovered_idx,
                                plot_bounds: Arc::clone(&chart.plot_bounds),
                            },
                            ChartViewActions {
                                on_select_period: Rc::new(move |period, cx| {
                                    let _ = self_period.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            chart.last_period = period;
                                            chart.pan_offset = 0;
                                            chart.pan_drag = None;
                                            chart.hover_pos = None;
                                            chart.hovered_idx = None;
                                            chart.zoom_scroll_accum = 0.0;
                                            chart.last_zoom_at = None;
                                        }
                                        cx.notify();
                                    });
                                    let s = sym_period.clone();
                                    let _ = ws_period.update(cx, |ws, cx| {
                                        ws.set_chart_period_for(&s, period, cx);
                                    });
                                }),
                                on_select_candle_style: Rc::new(move |style, cx| {
                                    let _ = self_style.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            chart.candle_style = style;
                                            cx.notify();
                                        }
                                    });
                                }),
                                on_select_price_scale_mode: Rc::new(move |mode, cx| {
                                    let _ = self_scale.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            chart.price_scale_mode = mode;
                                            cx.notify();
                                        }
                                    });
                                }),
                                on_apply_range_preset: Rc::new(move |preset, cx| {
                                    let _ = self_preset.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            let total_bars = chart
                                                .series_cache
                                                .as_ref()
                                                .map(|c| c.all_bars.len())
                                                .unwrap_or(0);
                                            let target = preset
                                                .bars()
                                                .min(total_bars.max(MIN_VISIBLE_BARS))
                                                .clamp(MIN_VISIBLE_BARS, MAX_VISIBLE_BARS);
                                            chart.visible_bars = target;
                                            chart.pan_offset = 0;
                                            chart.pan_drag = None;
                                            chart.hovered_idx = None;
                                            chart.hover_pos = None;
                                            cx.notify();
                                        }
                                    });
                                }),
                                on_select_sub_indicator: Rc::new(move |ind, cx| {
                                    let _ = self_sub.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            chart.sub_indicator = ind;
                                            cx.notify();
                                        }
                                    });
                                }),
                                on_toggle_sma5: Box::new(move |cx| {
                                    let s = sym_sma5.clone();
                                    let _ = ws_sma5.update(cx, |ws, cx| {
                                        ws.toggle_sma_for(&s, 5, cx);
                                    });
                                }),
                                on_toggle_sma10: Box::new(move |cx| {
                                    let _ = self_sma10.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            chart.show_sma10 = !chart.show_sma10;
                                            cx.notify();
                                        }
                                    });
                                }),
                                on_toggle_sma20: Box::new(move |cx| {
                                    let s = sym_sma20.clone();
                                    let _ = ws_sma20.update(cx, |ws, cx| {
                                        ws.toggle_sma_for(&s, 20, cx);
                                    });
                                }),
                                on_toggle_sma50: Box::new(move |cx| {
                                    let s = sym_sma50.clone();
                                    let _ = ws_sma50.update(cx, |ws, cx| {
                                        ws.toggle_sma_for(&s, 50, cx);
                                    });
                                }),
                                on_toggle_boll: Box::new(move |cx| {
                                    let _ = self_boll.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            chart.show_boll = !chart.show_boll;
                                            cx.notify();
                                        }
                                    });
                                }),
                                on_toggle_extended_hours: Box::new(move |cx| {
                                    let _ = self_ext.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            chart.show_extended_hours = !chart.show_extended_hours;
                                            chart.hover_pos = None;
                                            chart.hovered_idx = None;
                                            cx.notify();
                                        }
                                    });
                                }),
                                on_toggle_side_rail: Box::new(move |cx| {
                                    let _ = self_rail.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            let current =
                                                chart.show_side_rail.unwrap_or(center_w >= 820.0);
                                            chart.show_side_rail = Some(!current);
                                            cx.notify();
                                        }
                                    });
                                }),
                                on_select_side_rail_tab: Rc::new(move |tab, cx| {
                                    let _ = self_rail_tab.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            chart.side_rail_tab = tab;
                                            cx.notify();
                                        }
                                    });
                                }),
                                on_retry: Rc::new(move |is_intraday, cx| {
                                    let s = sym_retry.clone();
                                    let _ = ws_retry.update(cx, |ws, cx| {
                                        if is_intraday {
                                            ws.load_intraday_data(s, true, cx);
                                        } else {
                                            ws.load_symbol_data(s, cx);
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
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            let idx_changed = chart.hovered_idx != Some(idx);
                                            let y_moved = chart
                                                .hover_pos
                                                .map(|prev| (prev.y - pos.y).abs() >= px(2.0))
                                                .unwrap_or(true);
                                            if idx_changed || y_moved {
                                                chart.hovered_idx = Some(idx);
                                                chart.hover_pos = Some(pos);
                                                cx.notify();
                                            }
                                        }
                                    });
                                }),
                                on_hover_leave: Rc::new(move |cx| {
                                    let _ = self_leave.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            let changed = chart.hover_pos.take().is_some()
                                                || chart.hovered_idx.take().is_some()
                                                || chart.pan_drag.take().is_some();
                                            if changed {
                                                cx.notify();
                                            }
                                        }
                                    });
                                }),
                                on_zoom: Rc::new(move |delta_y, cursor_frac_x, cx| {
                                    let _ = self_zoom.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            let Some(step_delta) = accumulate_zoom_step(
                                                &mut chart.zoom_scroll_accum,
                                                delta_y,
                                            ) else {
                                                return;
                                            };
                                            let total_bars = chart
                                                .series_cache
                                                .as_ref()
                                                .map(|c| c.all_bars.len())
                                                .unwrap_or(0);
                                            let (next_vis, next_pan) = zoom_viewport_around_cursor(
                                                chart.visible_bars,
                                                chart.pan_offset,
                                                total_bars,
                                                step_delta,
                                                cursor_frac_x,
                                            );
                                            if next_vis != chart.visible_bars
                                                || next_pan != chart.pan_offset
                                            {
                                                chart.visible_bars = next_vis;
                                                chart.pan_offset = next_pan;
                                                chart.last_zoom_at = Some(Instant::now());
                                                cx.notify();
                                            }
                                        }
                                    });
                                }),
                                on_step_zoom: Rc::new(move |zoom_in, cx| {
                                    let _ = self_step_zoom.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            let total_bars = chart
                                                .series_cache
                                                .as_ref()
                                                .map(|c| c.all_bars.len())
                                                .unwrap_or(0);
                                            let delta = if zoom_in { 10.0 } else { -10.0 };
                                            let (next_vis, next_pan) = zoom_viewport_around_cursor(
                                                chart.visible_bars,
                                                chart.pan_offset,
                                                total_bars,
                                                delta,
                                                0.85,
                                            );
                                            if next_vis != chart.visible_bars
                                                || next_pan != chart.pan_offset
                                            {
                                                chart.visible_bars = next_vis;
                                                chart.pan_offset = next_pan;
                                                chart.last_zoom_at = Some(Instant::now());
                                                cx.notify();
                                            }
                                        }
                                    });
                                }),
                                on_pan_start: Rc::new(move |mouse_x, cx| {
                                    let _ = self_pan_start.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            chart.pan_drag = Some((mouse_x, chart.pan_offset));
                                            cx.notify();
                                        }
                                    });
                                }),
                                on_pan_move: Rc::new(move |mouse_x, plot_w, cx| {
                                    let _ = self_pan_move.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                            && let Some((start_x, start_pan)) = chart.pan_drag
                                        {
                                            let total_bars = chart
                                                .series_cache
                                                .as_ref()
                                                .map(|c| c.all_bars.len())
                                                .unwrap_or(0);
                                            let take_n = chart
                                                .visible_bars
                                                .clamp(MIN_VISIBLE_BARS, MAX_VISIBLE_BARS)
                                                .min(total_bars.max(1));
                                            let max_pan =
                                                total_bars.saturating_sub(take_n) as isize;
                                            let dx = mouse_x - start_x;
                                            let delta_bars =
                                                (dx / plot_w.max(120.0) * (take_n as f32)).round()
                                                    as isize;
                                            let next = ((start_pan as isize) + delta_bars)
                                                .clamp(0, max_pan)
                                                as usize;
                                            if next != chart.pan_offset {
                                                chart.pan_offset = next;
                                                chart.hovered_idx = None;
                                                cx.notify();
                                            }
                                        }
                                    });
                                }),
                                on_pan_end: Rc::new(move |cx| {
                                    let _ = self_pan_end.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                            && chart.pan_drag.take().is_some()
                                        {
                                            cx.notify();
                                        }
                                    });
                                }),
                                on_reset_viewport: Rc::new(move |cx| {
                                    let _ = self_reset_vp.update(cx, |panel, cx| {
                                        if let TabPanelLocalState::Stock { chart, .. } =
                                            &mut panel.local
                                        {
                                            chart.visible_bars = 90;
                                            chart.pan_offset = 0;
                                            chart.pan_drag = None;
                                            chart.hovered_idx = None;
                                            chart.hover_pos = None;
                                            cx.notify();
                                        }
                                    });
                                }),
                            },
                        )
                        .into_any_element()
                    }
                    StockSubTab::Financials => {
                        let s_tab = self_entity.downgrade();
                        let s_inspect = self_entity.downgrade();
                        let s_clear = self_entity.downgrade();
                        let s_quick = self_entity.downgrade();
                        let ws_retry = ws_entity.downgrade();
                        let ws_agent = ws_entity.downgrade();
                        let sym_retry = sym.clone();
                        let statements = stock_state.and_then(|s| s.statements.as_ref());
                        let is_loading_fundamentals =
                            stock_state.is_none_or(|s| s.is_loading_fundamentals);
                        let fundamentals_error =
                            stock_state.and_then(|s| s.fundamentals_error.as_deref());

                        render_financials_view(
                            &sym,
                            statements,
                            is_loading_fundamentals,
                            fundamentals_error,
                            financials.sub_tab,
                            financials.inspected_cell.as_ref(),
                            FinancialsQuickExplainProps {
                                loading: financials.quick_explain_loading,
                                result: financials.quick_explain_result.as_ref(),
                                on_quick_explain: Box::new(move |cell, cx| {
                                    let _ = s_quick.update(cx, |panel, cx| {
                                        panel.quick_explain_financial_cell(cell, cx);
                                    });
                                }),
                            },
                            move |tab, cx| {
                                let _ = s_tab.update(cx, |panel, cx| {
                                    if let TabPanelLocalState::Stock { financials, .. } =
                                        &mut panel.local
                                    {
                                        financials.sub_tab = tab;
                                        cx.notify();
                                    }
                                });
                            },
                            move |cell, cx| {
                                let _ = s_inspect.update(cx, |panel, cx| {
                                    if let TabPanelLocalState::Stock { financials, .. } =
                                        &mut panel.local
                                    {
                                        financials.inspected_cell = Some(cell);
                                        financials.quick_explain_loading = false;
                                        financials.quick_explain_result = None;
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
                                let s = sym_retry.clone();
                                let _ = ws_retry.update(cx, |ws, cx| {
                                    ws.load_symbol_data(s, cx);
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
                    StockSubTab::Valuation => {
                        let ws_wacc = ws_entity.downgrade();
                        let ws_growth = ws_entity.downgrade();
                        let ws_peers = ws_entity.downgrade();
                        let ws_retry = ws_entity.downgrade();
                        let ws_agent = ws_entity.downgrade();
                        let sym_wacc = sym.clone();
                        let sym_growth = sym.clone();
                        let sym_peers = sym.clone();
                        let sym_retry = sym.clone();
                        let wacc_pct = stock_state.map(|s| s.wacc_pct).unwrap_or(9.5);
                        let growth_pct = stock_state.map(|s| s.growth_pct).unwrap_or(14.0);
                        let terminal_pct = stock_state.map(|s| s.terminal_pct).unwrap_or(3.0);
                        let dcf_result = stock_state.and_then(|s| s.dcf_result.as_ref());
                        let is_loading_fundamentals =
                            stock_state.is_none_or(|s| s.is_loading_fundamentals);
                        let fundamentals_error =
                            stock_state.and_then(|s| s.fundamentals_error.as_deref());

                        render_valuation_view(
                            &sym,
                            cur_sym,
                            wacc_pct,
                            growth_pct,
                            terminal_pct,
                            dcf_result,
                            is_loading_fundamentals,
                            ws.is_loading_peers,
                            fundamentals_error,
                            &ws.peers,
                            move |delta, cx| {
                                let s = sym_wacc.clone();
                                let _ = ws_wacc.update(cx, |ws, cx| {
                                    let st = ws.symbol_state_mut(&s);
                                    st.wacc_pct = (st.wacc_pct + delta).clamp(4.0, 20.0);
                                    ws.recalculate_dcf_for(&s, cx);
                                });
                            },
                            move |delta, cx| {
                                let s = sym_growth.clone();
                                let _ = ws_growth.update(cx, |ws, cx| {
                                    let st = ws.symbol_state_mut(&s);
                                    st.growth_pct = (st.growth_pct + delta).clamp(-10.0, 45.0);
                                    ws.recalculate_dcf_for(&s, cx);
                                });
                            },
                            move |cx| {
                                let s = sym_peers.clone();
                                let _ = ws_peers.update(cx, |ws, cx| {
                                    ws.compare_active_peers_for(&s, cx);
                                });
                            },
                            move |cx| {
                                let s = sym_retry.clone();
                                let _ = ws_retry.update(cx, |ws, cx| {
                                    ws.load_symbol_data(s, cx);
                                });
                            },
                            move |prompt, cx| {
                                let _ = ws_agent.update(cx, |ws, cx| {
                                    ws.trigger_agent_prompt(
                                        prompt,
                                        Some("dcf-valuation".to_string()),
                                        cx,
                                    );
                                });
                            },
                        )
                        .into_any_element()
                    }
                };

                let body_el = theme::tab_switch_transition(
                    SharedString::from(format!("stock-subtab-body-{sym}-{active_sub:?}")),
                    body_el,
                );

                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .bg(theme::bg_root())
                    .child(sub_tab_bar)
                    .child(div().flex_1().min_h_0().w_full().overflow_hidden().child(body_el))
                    .into_any_element()
            }
            TabPanelLocalState::Artifact {
                data,
                supporting_artifacts,
                active_supporting_id,
                active_sub_tab,
                is_loading,
                selected_evidence_id,
                explanations,
                explaining_evidence_id,
                batch_explaining,
                action_notice,
                json_view,
                series_hover,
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
                let s_json = self_entity.downgrade();
                let s_series = self_entity.downgrade();
                let s_sup = self_entity.downgrade();
                let s_sub_tab = self_entity.downgrade();
                let ws_jump = ws_entity.downgrade();
                let ws_agent = ws_entity.downgrade();

                render_artifact_view(
                    ArtifactViewProps {
                        artifact: art_ref,
                        supporting_artifacts,
                        active_supporting_id: active_supporting_id.as_deref(),
                        active_sub_tab: *active_sub_tab,
                        json_view,
                        series_hover,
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
                        on_json_action: Rc::new(Box::new(move |action: JsonViewAction, cx| {
                            let _ = s_json.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Artifact { json_view, .. } =
                                    &mut panel.local
                                {
                                    json_view.apply(action);
                                    cx.notify();
                                }
                            });
                        })),
                        on_series_hover: Rc::new(Box::new(move |ev, cx| {
                            let _ = s_series.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Artifact { series_hover, .. } =
                                    &mut panel.local
                                    && series_hover.apply(ev)
                                {
                                    cx.notify();
                                }
                            });
                        })),
                        on_select_supporting: Rc::new(Box::new(move |sup_id, cx| {
                            let _ = s_sup.update(cx, |panel, cx| {
                                panel.select_supporting_artifact(sup_id, cx);
                            });
                        })),
                        on_select_sub_tab: Rc::new(Box::new(move |tab, cx| {
                            let _ = s_sub_tab.update(cx, |panel, cx| {
                                if let TabPanelLocalState::Artifact {
                                    active_sub_tab,
                                    series_hover,
                                    ..
                                } = &mut panel.local
                                {
                                    *active_sub_tab = tab;
                                    series_hover.clear();
                                    cx.notify();
                                }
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
        let nvda = TabKey::Stock("NVDA".to_string());
        assert!(nvda.is_symbol_bound());
        assert_eq!(nvda.symbol(), Some("NVDA"));
        assert!(!TabKey::Artifact("a1".to_string()).is_symbol_bound());
        assert!(!TabKey::Settings.is_symbol_bound());

        assert_eq!(nvda.format_title(None), "NVDA");
        assert_eq!(TabKey::Settings.format_title(None), "工作区设置");
        assert_eq!(StockSubTab::Chart.label(), "行情图表");
        assert_eq!(StockSubTab::Financials.label(), "财务报表");
        assert_eq!(StockSubTab::Valuation.label(), "DCF 与估值");

        let long_title = "英伟达 2026 财年第四季度业绩拆解与竞争壁垒备忘录";
        let formatted = TabKey::Artifact("a1".to_string()).format_title(Some(long_title));
        assert!(formatted.ends_with("..."));
        assert_eq!(formatted.chars().count(), 21);
    }
}
