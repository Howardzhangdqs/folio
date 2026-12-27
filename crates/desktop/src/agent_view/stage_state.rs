use std::collections::HashMap;

use gpui_kit::assets::IconName;
use serde_json::Value;

use folio_agent::{
    AgentEvent, ApprovalDecision, ApprovalRequest, ArtifactSummary, PlanStepStatus, ResearchPlan,
    TokenUsage, WorkspaceCommand,
};
use folio_finance::EvidenceRef;
use folio_storage::{
    AgentEventRecord, ArtifactRecord, EvidenceExplanationRecord, EvidenceRefRecord, SessionRecord,
    SessionStatus,
};

use crate::charts::series_chart::{SeriesChartHoverState, SeriesHoverEvent};
use crate::workspace::artifact_view::{ArtifactSubTab, artifact_kind_short_label};
use crate::workspace::json_view::{JsonViewAction, JsonViewState};

/// Stage 步骤状态枚举（对应头部徽章、Stepper 状态图标与详情卡片状态）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStageStepStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

/// Stage 步骤语义分类。
#[derive(Clone)]
#[allow(clippy::large_enum_variant)]
pub enum AgentStageKind {
    Plan {
        plan: ResearchPlan,
    },
    Thinking {
        text: String,
        finished: bool,
    },
    ToolExecution {
        call_id: String,
        tool_name: String,
        args: Value,
        args_raw: Option<String>,
        args_json_view: JsonViewState,
        summary: Option<String>,
        succeeded: Option<bool>,
        duration_ms: Option<u64>,
        evidence: Vec<EvidenceRef>,
        artifact_ids: Vec<String>,
        structured_data: Option<Value>,
        structured_data_raw: Option<String>,
        json_view: JsonViewState,
    },
    Artifact {
        artifact_id: String,
        title: String,
        kind: String,
        symbol: Option<String>,
        evidence_count: usize,
    },
    ChartPreview {
        symbol: String,
        indicators: Vec<String>,
    },
    Approval {
        request: ApprovalRequest,
        decision: Option<ApprovalDecision>,
    },
    Status {
        stage: String,
        message: String,
        retry_attempt: Option<u32>,
        retry_max_attempts: Option<u32>,
    },
    Synthesis {
        text: String,
        streaming: bool,
        error: Option<String>,
        error_code: Option<String>,
        error_retryable: bool,
        cancelled: bool,
        artifacts: Vec<ArtifactSummary>,
        usage: TokenUsage,
    },
}

/// 右侧 Agent Stage 单个步骤节点。
#[derive(Clone)]
pub struct AgentStageStep {
    pub id: String,
    pub turn_id: usize,
    pub index: usize,
    pub title: String,
    pub short_label: String,
    pub status: AgentStageStepStatus,
    pub kind: AgentStageKind,
}

impl AgentStageStep {
    pub fn step_icon(&self) -> IconName {
        match &self.kind {
            AgentStageKind::Plan { .. } => IconName::Layers,
            AgentStageKind::Thinking { .. } => IconName::Brain,
            AgentStageKind::ToolExecution { tool_name, .. } => tool_icon(tool_name),
            AgentStageKind::Artifact { kind, .. } => {
                crate::workspace::artifact_view::artifact_kind_icon(kind)
            }
            AgentStageKind::ChartPreview { .. } => IconName::ChartCandlestick,
            AgentStageKind::Approval { .. } => IconName::ShieldCheck,
            AgentStageKind::Status { .. } => IconName::Info,
            AgentStageKind::Synthesis { .. } => IconName::FileText,
        }
    }

    pub fn tool_call_id(&self) -> Option<&str> {
        match &self.kind {
            AgentStageKind::ToolExecution { call_id, .. } => Some(call_id.as_str()),
            _ => None,
        }
    }

    pub fn artifact_id(&self) -> Option<&str> {
        match &self.kind {
            AgentStageKind::Artifact { artifact_id, .. } => Some(artifact_id.as_str()),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn symbol(&self) -> Option<&str> {
        match &self.kind {
            AgentStageKind::Artifact { symbol, .. } => symbol.as_deref(),
            AgentStageKind::ChartPreview { symbol, .. } => Some(symbol.as_str()),
            _ => None,
        }
    }
}

/// Stage 内嵌产物异步加载缓存条目。
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum LoadedStageArtifact {
    Loading {
        #[allow(dead_code)]
        artifact_id: String,
        #[allow(dead_code)]
        title_hint: String,
    },
    Ready {
        artifact: ArtifactRecord,
        supporting_artifacts: Vec<ArtifactRecord>,
        evidences: Vec<EvidenceRefRecord>,
        explanations: HashMap<String, EvidenceExplanationRecord>,
    },
    Failed {
        #[allow(dead_code)]
        artifact_id: String,
        error: String,
    },
}

/// Agent 视图右侧信息呈现侧边栏（Agent Stage）的完整状态机。
#[derive(Clone)]
pub struct AgentStageState {
    pub steps: Vec<AgentStageStep>,
    pub selected_step_id: Option<String>,
    pub follow_live: bool,
    pub is_running: bool,
    pub current_turn_id: usize,
    pub active_session_id: Option<String>,
    pub session_title: Option<String>,
    pub last_prompt: Option<String>,
    pub usage: TokenUsage,
    pub turn_artifacts: Vec<ArtifactSummary>,
    pub artifact_cache: HashMap<String, LoadedStageArtifact>,
    pub artifact_sub_tab: ArtifactSubTab,
    pub artifact_supporting_id: Option<String>,
    pub artifact_selected_evidence_id: Option<String>,
    pub artifact_json_view: JsonViewState,
    pub artifact_series_hover: SeriesChartHoverState,
    pub artifact_explaining_evidence_id: Option<String>,
    pub artifact_batch_explaining: bool,
    pub artifact_action_notice: Option<String>,
    next_step_seq: usize,
    active_artifact_view_id: Option<String>,
}

impl Default for AgentStageState {
    fn default() -> Self {
        Self {
            steps: Vec::new(),
            selected_step_id: None,
            follow_live: true,
            is_running: false,
            current_turn_id: 1,
            active_session_id: None,
            session_title: None,
            last_prompt: None,
            usage: TokenUsage::default(),
            turn_artifacts: Vec::new(),
            artifact_cache: HashMap::new(),
            artifact_sub_tab: ArtifactSubTab::Report,
            artifact_supporting_id: None,
            artifact_selected_evidence_id: None,
            artifact_json_view: JsonViewState::default(),
            artifact_series_hover: SeriesChartHoverState::default(),
            artifact_explaining_evidence_id: None,
            artifact_batch_explaining: false,
            artifact_action_notice: None,
            next_step_seq: 1,
            active_artifact_view_id: None,
        }
    }
}

impl AgentStageState {
    pub fn new() -> Self {
        Self::default()
    }

    /// 重置全部步骤、焦点、产物缓存与运行态（用于新建会话或清空对话）。
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// 开启新对话轮次并恢复实时跟随。
    pub fn on_new_turn(&mut self, turn_id: usize, prompt: impl Into<String>) {
        self.current_turn_id = turn_id;
        self.last_prompt = Some(prompt.into());
        self.is_running = true;
        self.follow_live = true;
        self.turn_artifacts.clear();
    }

    pub fn steps(&self) -> &[AgentStageStep] {
        &self.steps
    }

    pub fn step_count(&self) -> usize {
        self.steps.len()
    }

    #[allow(dead_code)]
    pub fn selected_step_id(&self) -> Option<&str> {
        self.selected_step_id.as_deref()
    }

    #[allow(dead_code)]
    pub fn is_follow_live(&self) -> bool {
        self.follow_live
    }

    pub fn active_step(&self) -> Option<&AgentStageStep> {
        if let Some(id) = self.selected_step_id.as_deref()
            && let Some(step) = self.steps.iter().find(|s| s.id == id)
        {
            return Some(step);
        }
        self.steps.last()
    }

    /// 当前聚焦步骤若为工具执行，返回其 call_id 供左侧时间线同步高亮。
    pub fn active_tool_call_id(&self) -> Option<&str> {
        self.active_step().and_then(|s| s.tool_call_id())
    }

    /// 当前聚焦步骤若为研究产物，返回其 artifact_id。
    pub fn active_artifact_id(&self) -> Option<&str> {
        self.active_step().and_then(|s| s.artifact_id())
    }

    /// 当前聚焦步骤若为行情预览，返回其 symbol。
    pub fn active_chart_symbol(&self) -> Option<&str> {
        match self.active_step().map(|s| &s.kind) {
            Some(AgentStageKind::ChartPreview { symbol, .. }) => Some(symbol.as_str()),
            _ => None,
        }
    }

    /// 手动切换至指定步骤（关闭实时跟随）。
    pub fn select_step(&mut self, step_id: &str) -> bool {
        let target_artifact = match self.steps.iter().find(|s| s.id == step_id) {
            Some(step) => step.artifact_id().map(|id| id.to_string()),
            None => return false,
        };
        self.selected_step_id = Some(step_id.to_string());
        self.follow_live = false;
        if let Some(art_id) = target_artifact {
            self.sync_active_artifact_ui(&art_id);
        }
        true
    }

    /// 恢复实时跟随并立即跳转至最新步骤。
    pub fn resume_live(&mut self) {
        self.follow_live = true;
        if let Some(last) = self.steps.last() {
            let last_id = last.id.clone();
            let art_id = last.artifact_id().map(|s| s.to_string());
            self.selected_step_id = Some(last_id);
            if let Some(id) = art_id {
                self.sync_active_artifact_ui(&id);
            }
        }
    }

    /// 左侧时间线点击工具卡时联动 Stage 聚焦对应工具步骤（关闭实时跟随）。
    pub fn select_tool_call(&mut self, call_id: &str) -> bool {
        let Some(step_id) = self
            .steps
            .iter()
            .find(|s| s.tool_call_id() == Some(call_id))
            .map(|s| s.id.clone())
        else {
            return false;
        };
        self.selected_step_id = Some(step_id);
        self.follow_live = false;
        true
    }

    /// 左侧产物卡或外部入口聚焦指定产物（不存在则追加 Artifact 步骤，关闭实时跟随）。
    pub fn focus_artifact(
        &mut self,
        artifact_id: &str,
        title_hint: &str,
        kind: &str,
        symbol: Option<&str>,
    ) -> String {
        let normalized_kind = if kind.trim().is_empty() {
            "research_report"
        } else {
            kind
        };
        let step_id = if let Some(existing) = self
            .steps
            .iter_mut()
            .find(|s| s.artifact_id() == Some(artifact_id))
        {
            if let AgentStageKind::Artifact {
                title,
                kind: existing_kind,
                symbol: existing_sym,
                ..
            } = &mut existing.kind
            {
                if title.trim().is_empty() && !title_hint.trim().is_empty() {
                    *title = title_hint.to_string();
                    existing.title = title_hint.to_string();
                }
                if existing_kind.trim().is_empty() {
                    *existing_kind = normalized_kind.to_string();
                    existing.short_label = artifact_kind_short_label(normalized_kind).to_string();
                }
                if existing_sym.is_none() && symbol.is_some() {
                    *existing_sym = symbol.map(|s| s.to_uppercase());
                }
            }
            existing.id.clone()
        } else {
            let display_title = if title_hint.trim().is_empty() {
                "研究产物".to_string()
            } else {
                title_hint.to_string()
            };
            self.push_step(
                display_title.clone(),
                artifact_kind_short_label(normalized_kind).to_string(),
                AgentStageStepStatus::Succeeded,
                AgentStageKind::Artifact {
                    artifact_id: artifact_id.to_string(),
                    title: display_title,
                    kind: normalized_kind.to_string(),
                    symbol: symbol.map(|s| s.to_uppercase()),
                    evidence_count: 0,
                },
            )
        };
        self.selected_step_id = Some(step_id.clone());
        self.follow_live = false;
        self.sync_active_artifact_ui(artifact_id);
        step_id
    }

    /// 标记审批请求已由用户处理（允许或拒绝）。
    pub fn mark_approval_resolved(&mut self, approval_id: &str, decision: ApprovalDecision) -> bool {
        for step in self.steps.iter_mut().rev() {
            if let AgentStageKind::Approval {
                request,
                decision: slot,
            } = &mut step.kind
                && request.approval_id == approval_id
            {
                *slot = Some(decision);
                step.status = match decision {
                    ApprovalDecision::Approve => AgentStageStepStatus::Succeeded,
                    ApprovalDecision::Deny => AgentStageStepStatus::Cancelled,
                };
                return true;
            }
        }
        false
    }

    /// 处理工作区命令流中的图表预览与产物打开指令。
    pub fn apply_workspace_command(&mut self, cmd: &WorkspaceCommand) {
        match cmd {
            WorkspaceCommand::OpenChart { symbol, indicators } => {
                let sym = symbol.trim().to_uppercase();
                if sym.is_empty() {
                    return;
                }
                let step_id = if let Some(existing) = self.steps.iter_mut().rev().find(|s| {
                    s.turn_id == self.current_turn_id
                        && matches!(&s.kind, AgentStageKind::ChartPreview { symbol: cur, .. } if cur == &sym)
                }) {
                    if let AgentStageKind::ChartPreview {
                        indicators: existing_ind,
                        ..
                    } = &mut existing.kind
                    {
                        *existing_ind = indicators.clone();
                    }
                    existing.status = AgentStageStepStatus::Succeeded;
                    existing.id.clone()
                } else {
                    self.push_step(
                        format!("{sym} 行情预览"),
                        sym.clone(),
                        AgentStageStepStatus::Succeeded,
                        AgentStageKind::ChartPreview {
                            symbol: sym,
                            indicators: indicators.clone(),
                        },
                    )
                };
                if self.follow_live {
                    self.selected_step_id = Some(step_id);
                }
            }
            WorkspaceCommand::OpenArtifact { artifact_id, title } => {
                self.focus_artifact(artifact_id, title, "research_report", None);
            }
            WorkspaceCommand::OpenFinancials { .. } | WorkspaceCommand::RefreshWatchlist => {}
        }
    }

    /// 消费单条 Agent 事件并增量更新/追加 Stage 步骤。
    pub fn apply_agent_event(&mut self, evt: &AgentEvent) {
        match evt {
            AgentEvent::RunStarted { session_id, title } => {
                self.active_session_id = Some(session_id.clone());
                if !title.trim().is_empty() {
                    self.session_title = Some(title.clone());
                }
                self.is_running = true;
            }
            AgentEvent::PlanUpdated(plan) => {
                let status = plan_overall_status(plan);
                let step_id = if let Some(existing) = self.steps.iter_mut().rev().find(|s| {
                    s.turn_id == self.current_turn_id
                        && matches!(s.kind, AgentStageKind::Plan { .. })
                }) {
                    existing.status = status;
                    existing.kind = AgentStageKind::Plan { plan: plan.clone() };
                    existing.id.clone()
                } else {
                    self.push_step(
                        "研究执行规划".to_string(),
                        "规划".to_string(),
                        status,
                        AgentStageKind::Plan { plan: plan.clone() },
                    )
                };
                self.auto_focus(&step_id, None);
            }
            AgentEvent::StatusNotice(notice) => {
                let step_id = if let Some(last) = self.steps.last_mut()
                    && last.turn_id == self.current_turn_id
                    && matches!(last.kind, AgentStageKind::Status { .. })
                {
                    last.status = AgentStageStepStatus::Running;
                    last.kind = AgentStageKind::Status {
                        stage: notice.stage.clone(),
                        message: notice.message.clone(),
                        retry_attempt: notice.retry_attempt,
                        retry_max_attempts: notice.retry_max_attempts,
                    };
                    last.id.clone()
                } else {
                    self.push_step(
                        "运行状态".to_string(),
                        "状态".to_string(),
                        AgentStageStepStatus::Running,
                        AgentStageKind::Status {
                            stage: notice.stage.clone(),
                            message: notice.message.clone(),
                            retry_attempt: notice.retry_attempt,
                            retry_max_attempts: notice.retry_max_attempts,
                        },
                    )
                };
                self.auto_focus(&step_id, None);
            }
            AgentEvent::ReasoningDelta(delta) => {
                let step_id = if let Some(last) = self.steps.last_mut()
                    && last.turn_id == self.current_turn_id
                    && let AgentStageKind::Thinking {
                        text,
                        finished: false,
                    } = &mut last.kind
                {
                    text.push_str(delta);
                    last.status = AgentStageStepStatus::Running;
                    last.id.clone()
                } else {
                    self.push_step(
                        "深度思考".to_string(),
                        "思考".to_string(),
                        AgentStageStepStatus::Running,
                        AgentStageKind::Thinking {
                            text: delta.clone(),
                            finished: false,
                        },
                    )
                };
                self.auto_focus(&step_id, None);
            }
            AgentEvent::TextDelta(delta) => {
                self.finish_active_thinking();
                let step_id = self.upsert_synthesis_step(|syn| {
                    syn.text.push_str(delta);
                    syn.streaming = true;
                }, AgentStageStepStatus::Running);
                self.auto_focus(&step_id, None);
            }
            AgentEvent::ToolCallStarted(tc) => {
                self.finish_active_thinking();
                if let Some(existing) = self
                    .steps
                    .iter()
                    .find(|s| s.tool_call_id() == Some(tc.call_id.as_str()))
                {
                    let id = existing.id.clone();
                    self.auto_focus(&id, None);
                    return;
                }
                let args_raw = (!tc.redacted_args.is_null())
                    .then(|| serde_json::to_string_pretty(&tc.redacted_args).ok())
                    .flatten();
                let step_id = self.push_step(
                    tool_display_name(&tc.tool_name).to_string(),
                    tool_short_label(&tc.tool_name).to_string(),
                    AgentStageStepStatus::Running,
                    AgentStageKind::ToolExecution {
                        call_id: tc.call_id.clone(),
                        tool_name: tc.tool_name.clone(),
                        args: tc.redacted_args.clone(),
                        args_raw,
                        args_json_view: JsonViewState::default(),
                        summary: None,
                        succeeded: None,
                        duration_ms: None,
                        evidence: Vec::new(),
                        artifact_ids: Vec::new(),
                        structured_data: None,
                        structured_data_raw: None,
                        json_view: JsonViewState::default(),
                    },
                );
                self.auto_focus(&step_id, None);
            }
            AgentEvent::ToolCallCompleted(tr) => {
                let raw_json = tr
                    .structured_data
                    .as_ref()
                    .and_then(|v| serde_json::to_string_pretty(v).ok());
                let new_status = if tr.succeeded {
                    AgentStageStepStatus::Succeeded
                } else {
                    AgentStageStepStatus::Failed
                };
                let step_id = if let Some(existing) = self
                    .steps
                    .iter_mut()
                    .find(|s| s.tool_call_id() == Some(tr.call_id.as_str()))
                {
                    existing.status = new_status;
                    if let AgentStageKind::ToolExecution {
                        summary,
                        succeeded,
                        duration_ms,
                        evidence,
                        artifact_ids,
                        structured_data,
                        structured_data_raw,
                        ..
                    } = &mut existing.kind
                    {
                        *summary = Some(tr.summary.clone());
                        *succeeded = Some(tr.succeeded);
                        *duration_ms = Some(tr.duration_ms);
                        *evidence = tr.evidence.clone();
                        *artifact_ids = tr.artifact_ids.clone();
                        *structured_data = tr.structured_data.clone();
                        *structured_data_raw = raw_json;
                    }
                    existing.id.clone()
                } else {
                    self.push_step(
                        tool_display_name(&tr.tool_name).to_string(),
                        tool_short_label(&tr.tool_name).to_string(),
                        new_status,
                        AgentStageKind::ToolExecution {
                            call_id: tr.call_id.clone(),
                            tool_name: tr.tool_name.clone(),
                            args: Value::Null,
                            args_raw: None,
                            args_json_view: JsonViewState::default(),
                            summary: Some(tr.summary.clone()),
                            succeeded: Some(tr.succeeded),
                            duration_ms: Some(tr.duration_ms),
                            evidence: tr.evidence.clone(),
                            artifact_ids: tr.artifact_ids.clone(),
                            structured_data: tr.structured_data.clone(),
                            structured_data_raw: raw_json,
                            json_view: JsonViewState::default(),
                        },
                    )
                };
                self.auto_focus(&step_id, None);
            }
            AgentEvent::ArtifactCreated(art) => {
                if !self.turn_artifacts.iter().any(|a| a.id == art.id) {
                    self.turn_artifacts.push(art.clone());
                }
                let step_id = if let Some(existing) = self
                    .steps
                    .iter_mut()
                    .find(|s| s.artifact_id() == Some(art.id.as_str()))
                {
                    existing.title = art.title.clone();
                    existing.short_label = artifact_kind_short_label(&art.kind).to_string();
                    existing.status = AgentStageStepStatus::Succeeded;
                    existing.kind = AgentStageKind::Artifact {
                        artifact_id: art.id.clone(),
                        title: art.title.clone(),
                        kind: art.kind.clone(),
                        symbol: art.symbol.clone(),
                        evidence_count: art.evidence_count,
                    };
                    existing.id.clone()
                } else {
                    self.push_step(
                        art.title.clone(),
                        artifact_kind_short_label(&art.kind).to_string(),
                        AgentStageStepStatus::Succeeded,
                        AgentStageKind::Artifact {
                            artifact_id: art.id.clone(),
                            title: art.title.clone(),
                            kind: art.kind.clone(),
                            symbol: art.symbol.clone(),
                            evidence_count: art.evidence_count,
                        },
                    )
                };
                // 更新当前轮次已有的 Synthesis 产物快捷列表
                if let Some(syn_step) = self.steps.iter_mut().rev().find(|s| {
                    s.turn_id == self.current_turn_id
                        && matches!(s.kind, AgentStageKind::Synthesis { .. })
                }) && let AgentStageKind::Synthesis { artifacts, .. } = &mut syn_step.kind
                    && !artifacts.iter().any(|a| a.id == art.id)
                {
                    artifacts.push(art.clone());
                }
                self.auto_focus(&step_id, Some(&art.id));
            }
            AgentEvent::ApprovalRequested(req) => {
                let step_id = if let Some(existing) = self.steps.iter().find(|s| {
                    matches!(&s.kind, AgentStageKind::Approval { request, .. } if request.approval_id == req.approval_id)
                }) {
                    existing.id.clone()
                } else {
                    self.push_step(
                        format!("待审批: {}", tool_display_name(&req.tool_name)),
                        "审批".to_string(),
                        AgentStageStepStatus::Running,
                        AgentStageKind::Approval {
                            request: req.clone(),
                            decision: None,
                        },
                    )
                };
                self.auto_focus(&step_id, None);
            }
            AgentEvent::UsageUpdated(usage) => {
                self.usage = usage.clone();
                if let Some(syn_step) = self.steps.iter_mut().rev().find(|s| {
                    s.turn_id == self.current_turn_id
                        && matches!(s.kind, AgentStageKind::Synthesis { .. })
                }) && let AgentStageKind::Synthesis { usage: slot, .. } = &mut syn_step.kind
                {
                    *slot = usage.clone();
                }
            }
            AgentEvent::RunCompleted {
                session_id,
                final_text,
            } => {
                self.is_running = false;
                self.active_session_id = Some(session_id.clone());
                self.finish_active_thinking();
                let turn_artifacts = self.turn_artifacts.clone();
                let usage = self.usage.clone();
                let step_id = self.upsert_synthesis_step(
                    |syn| {
                        if !final_text.trim().is_empty()
                            && (syn.text.trim().is_empty() || final_text.len() >= syn.text.len())
                        {
                            syn.text = final_text.clone();
                        }
                        syn.streaming = false;
                        syn.artifacts = turn_artifacts;
                        syn.usage = usage;
                    },
                    AgentStageStepStatus::Succeeded,
                );
                self.auto_focus(&step_id, None);
            }
            AgentEvent::RunFailed {
                session_id,
                error,
                error_code,
                retryable,
            } => {
                self.is_running = false;
                self.active_session_id = Some(session_id.clone());
                self.finish_active_thinking();
                let turn_artifacts = self.turn_artifacts.clone();
                let usage = self.usage.clone();
                let step_id = self.upsert_synthesis_step(
                    |syn| {
                        syn.streaming = false;
                        syn.error = Some(error.clone());
                        syn.error_code = error_code.clone();
                        syn.error_retryable = *retryable;
                        syn.artifacts = turn_artifacts;
                        syn.usage = usage;
                    },
                    AgentStageStepStatus::Failed,
                );
                self.auto_focus(&step_id, None);
            }
            AgentEvent::Cancelled { session_id } => {
                self.is_running = false;
                self.active_session_id = Some(session_id.clone());
                for step in &mut self.steps {
                    if step.turn_id == self.current_turn_id
                        && step.status == AgentStageStepStatus::Running
                    {
                        step.status = AgentStageStepStatus::Cancelled;
                        if let AgentStageKind::Thinking { finished, .. } = &mut step.kind {
                            *finished = true;
                        }
                    }
                }
                let turn_artifacts = self.turn_artifacts.clone();
                let usage = self.usage.clone();
                let step_id = self.upsert_synthesis_step(
                    |syn| {
                        syn.streaming = false;
                        syn.cancelled = true;
                        syn.artifacts = turn_artifacts;
                        syn.usage = usage;
                    },
                    AgentStageStepStatus::Cancelled,
                );
                self.auto_focus(&step_id, None);
            }
        }
    }

    /// 历史会话回放：重建全部步骤并聚焦最后一个产物或总结步骤。
    pub fn replay_session_events(&mut self, session: &SessionRecord, events: &[AgentEventRecord]) {
        self.reset();
        self.active_session_id = Some(session.id.clone());
        self.session_title = Some(session.title.clone());
        self.current_turn_id = 1;
        self.follow_live = true;

        for row in events {
            let Ok(evt) = serde_json::from_str::<AgentEvent>(&row.payload_json) else {
                continue;
            };
            self.apply_agent_event(&evt);
        }

        self.is_running = false;
        let session_status = SessionStatus::parse(&session.status);

        if self.usage.total_tokens == 0 && session.tokens_used > 0 {
            self.usage.total_tokens = session.tokens_used.max(0) as u64;
        }
        if self.usage.tool_calls_used == 0 && session.tool_calls_used > 0 {
            self.usage.tool_calls_used = session.tool_calls_used.max(0) as u32;
        }

        let terminal_status = match session_status {
            SessionStatus::Cancelled => AgentStageStepStatus::Cancelled,
            SessionStatus::Failed => AgentStageStepStatus::Failed,
            _ => AgentStageStepStatus::Succeeded,
        };

        for step in &mut self.steps {
            if step.status == AgentStageStepStatus::Running {
                step.status = terminal_status;
            }
            match &mut step.kind {
                AgentStageKind::Thinking { finished, .. } => *finished = true,
                AgentStageKind::Synthesis {
                    streaming, usage, ..
                } => {
                    *streaming = false;
                    if usage.total_tokens == 0 && self.usage.total_tokens > 0 {
                        *usage = self.usage.clone();
                    }
                }
                _ => {}
            }
        }

        if let Some(err) = session.error_message.as_ref().filter(|s| !s.trim().is_empty()) {
            let has_error = self.steps.iter().any(|s| {
                matches!(&s.kind, AgentStageKind::Synthesis { error: Some(_), .. })
            });
            if !has_error {
                let turn_artifacts = self.turn_artifacts.clone();
                let usage = self.usage.clone();
                self.upsert_synthesis_step(
                    |syn| {
                        syn.streaming = false;
                        syn.error = Some(err.clone());
                        syn.artifacts = turn_artifacts;
                        syn.usage = usage;
                    },
                    AgentStageStepStatus::Failed,
                );
            }
        }

        // 优先聚焦最后一个 Artifact 或 Synthesis 步骤，否则回退到最后一步。
        let focus_target = self
            .steps
            .iter()
            .rev()
            .find(|s| {
                matches!(
                    s.kind,
                    AgentStageKind::Artifact { .. } | AgentStageKind::Synthesis { .. }
                )
            })
            .or_else(|| self.steps.last())
            .map(|s| (s.id.clone(), s.artifact_id().map(|id| id.to_string())));

        if let Some((step_id, art_id)) = focus_target {
            let is_last = self.steps.last().is_some_and(|s| s.id == step_id);
            self.selected_step_id = Some(step_id);
            self.follow_live = is_last;
            if let Some(id) = art_id {
                self.sync_active_artifact_ui(&id);
            }
        }
    }

    /// 转发工具执行步骤内 JSON 查看器的交互操作。
    pub fn handle_tool_json_action(&mut self, step_id: &str, action: JsonViewAction) -> bool {
        let Some(step) = self.steps.iter_mut().find(|s| s.id == step_id) else {
            return false;
        };
        let AgentStageKind::ToolExecution { json_view, .. } = &mut step.kind else {
            return false;
        };
        json_view.apply(action);
        true
    }

    /// 转发工具执行步骤内「请求参数」JSON 查看器的交互操作。
    pub fn handle_tool_args_json_action(&mut self, step_id: &str, action: JsonViewAction) -> bool {
        let Some(step) = self.steps.iter_mut().find(|s| s.id == step_id) else {
            return false;
        };
        let AgentStageKind::ToolExecution { args_json_view, .. } = &mut step.kind else {
            return false;
        };
        args_json_view.apply(action);
        true
    }

    /// 标记指定产物为加载中（若已 Ready 则不覆盖）。
    pub fn set_artifact_loading(
        &mut self,
        artifact_id: impl Into<String>,
        title_hint: impl Into<String>,
    ) {
        let id = artifact_id.into();
        if matches!(
            self.artifact_cache.get(&id),
            Some(LoadedStageArtifact::Ready { .. })
        ) {
            return;
        }
        self.artifact_cache.insert(
            id.clone(),
            LoadedStageArtifact::Loading {
                artifact_id: id,
                title_hint: title_hint.into(),
            },
        );
    }

    /// 写入或更新已完整加载的研究产物（含支撑产物、证据与 AI 核验解释）。
    pub fn upsert_loaded_artifact(
        &mut self,
        artifact: ArtifactRecord,
        supporting_artifacts: Vec<ArtifactRecord>,
        evidences: Vec<EvidenceRefRecord>,
        explanations: HashMap<String, EvidenceExplanationRecord>,
    ) {
        let id = artifact.id.clone();
        self.artifact_cache.insert(
            id,
            LoadedStageArtifact::Ready {
                artifact,
                supporting_artifacts,
                evidences,
                explanations,
            },
        );
    }

    /// 增量更新已加载产物的单条证据核验解释。
    pub fn upsert_artifact_explanation(
        &mut self,
        artifact_id: &str,
        explanation: EvidenceExplanationRecord,
    ) {
        if let Some(LoadedStageArtifact::Ready { explanations, .. }) =
            self.artifact_cache.get_mut(artifact_id)
        {
            explanations.insert(explanation.evidence_id.clone(), explanation);
        }
    }

    /// 标记指定产物加载失败并记录错误信息。
    pub fn mark_artifact_failed(
        &mut self,
        artifact_id: impl Into<String>,
        error: impl Into<String>,
    ) {
        let id = artifact_id.into();
        self.artifact_cache.insert(
            id.clone(),
            LoadedStageArtifact::Failed {
                artifact_id: id,
                error: error.into(),
            },
        );
    }

    pub fn get_loaded_artifact(&self, artifact_id: &str) -> Option<&LoadedStageArtifact> {
        self.artifact_cache.get(artifact_id)
    }

    #[allow(dead_code)]
    pub fn is_artifact_ready(&self, artifact_id: &str) -> bool {
        matches!(
            self.artifact_cache.get(artifact_id),
            Some(LoadedStageArtifact::Ready { .. })
        )
    }

    pub fn needs_artifact_load(&self, artifact_id: &str) -> bool {
        matches!(
            self.artifact_cache.get(artifact_id),
            None | Some(LoadedStageArtifact::Failed { .. })
        )
    }

    pub fn handle_artifact_json_action(&mut self, action: JsonViewAction) {
        self.artifact_json_view.apply(action);
    }

    pub fn handle_artifact_series_hover(&mut self, ev: SeriesHoverEvent) -> bool {
        self.artifact_series_hover.apply(ev)
    }

    pub fn set_artifact_sub_tab(&mut self, tab: ArtifactSubTab) {
        self.artifact_sub_tab = tab;
    }

    pub fn select_artifact_supporting(&mut self, supporting_id: Option<String>) {
        self.artifact_supporting_id = supporting_id;
    }

    pub fn select_artifact_evidence(&mut self, evidence_id: String) {
        self.artifact_selected_evidence_id = Some(evidence_id);
    }

    pub fn set_artifact_explaining(&mut self, evidence_id: Option<String>, batch: bool) {
        self.artifact_explaining_evidence_id = evidence_id;
        self.artifact_batch_explaining = batch;
    }

    pub fn set_artifact_action_notice(&mut self, notice: Option<String>) {
        self.artifact_action_notice = notice;
    }

    fn sync_active_artifact_ui(&mut self, artifact_id: &str) {
        if self.active_artifact_view_id.as_deref() != Some(artifact_id) {
            self.active_artifact_view_id = Some(artifact_id.to_string());
            self.artifact_sub_tab = ArtifactSubTab::Report;
            self.artifact_supporting_id = None;
            self.artifact_selected_evidence_id = None;
            self.artifact_json_view = JsonViewState::default();
            self.artifact_series_hover.clear();
            self.artifact_action_notice = None;
        }
    }

    fn push_step(
        &mut self,
        title: String,
        short_label: String,
        status: AgentStageStepStatus,
        kind: AgentStageKind,
    ) -> String {
        let seq = self.next_step_seq;
        self.next_step_seq += 1;
        let id = format!("stage-step-{seq}");
        let index = self.steps.len() + 1;
        self.steps.push(AgentStageStep {
            id: id.clone(),
            turn_id: self.current_turn_id,
            index,
            title,
            short_label,
            status,
            kind,
        });
        id
    }

    fn auto_focus(&mut self, step_id: &str, artifact_id: Option<&str>) {
        if self.follow_live {
            self.selected_step_id = Some(step_id.to_string());
            if let Some(id) = artifact_id {
                self.sync_active_artifact_ui(id);
            }
        }
    }

    fn finish_active_thinking(&mut self) {
        for step in self.steps.iter_mut().rev() {
            if step.turn_id != self.current_turn_id {
                break;
            }
            if let AgentStageKind::Thinking { finished, .. } = &mut step.kind
                && !*finished
            {
                *finished = true;
                if step.status == AgentStageStepStatus::Running {
                    step.status = AgentStageStepStatus::Succeeded;
                }
            }
        }
    }

    fn upsert_synthesis_step(
        &mut self,
        mutate: impl FnOnce(&mut SynthesisDraft),
        status: AgentStageStepStatus,
    ) -> String {
        if let Some(existing) = self.steps.iter_mut().rev().find(|s| {
            s.turn_id == self.current_turn_id && matches!(s.kind, AgentStageKind::Synthesis { .. })
        }) {
            existing.status = status;
            if let AgentStageKind::Synthesis {
                text,
                streaming,
                error,
                error_code,
                error_retryable,
                cancelled,
                artifacts,
                usage,
            } = &mut existing.kind
            {
                let mut draft = SynthesisDraft {
                    text: std::mem::take(text),
                    streaming: *streaming,
                    error: std::mem::take(error),
                    error_code: std::mem::take(error_code),
                    error_retryable: *error_retryable,
                    cancelled: *cancelled,
                    artifacts: std::mem::take(artifacts),
                    usage: std::mem::take(usage),
                };
                mutate(&mut draft);
                *text = draft.text;
                *streaming = draft.streaming;
                *error = draft.error;
                *error_code = draft.error_code;
                *error_retryable = draft.error_retryable;
                *cancelled = draft.cancelled;
                *artifacts = draft.artifacts;
                *usage = draft.usage;
            }
            existing.id.clone()
        } else {
            let mut draft = SynthesisDraft {
                text: String::new(),
                streaming: false,
                error: None,
                error_code: None,
                error_retryable: false,
                cancelled: false,
                artifacts: self.turn_artifacts.clone(),
                usage: self.usage.clone(),
            };
            mutate(&mut draft);
            self.push_step(
                "最终总结".to_string(),
                "总结".to_string(),
                status,
                AgentStageKind::Synthesis {
                    text: draft.text,
                    streaming: draft.streaming,
                    error: draft.error,
                    error_code: draft.error_code,
                    error_retryable: draft.error_retryable,
                    cancelled: draft.cancelled,
                    artifacts: draft.artifacts,
                    usage: draft.usage,
                },
            )
        }
    }
}

struct SynthesisDraft {
    text: String,
    streaming: bool,
    error: Option<String>,
    error_code: Option<String>,
    error_retryable: bool,
    cancelled: bool,
    artifacts: Vec<ArtifactSummary>,
    usage: TokenUsage,
}

fn plan_overall_status(plan: &ResearchPlan) -> AgentStageStepStatus {
    if plan.steps.is_empty() {
        return AgentStageStepStatus::Pending;
    }
    if plan
        .steps
        .iter()
        .any(|s| s.status == PlanStepStatus::InProgress)
    {
        return AgentStageStepStatus::Running;
    }
    if plan
        .steps
        .iter()
        .any(|s| s.status == PlanStepStatus::Failed)
    {
        return AgentStageStepStatus::Failed;
    }
    if plan
        .steps
        .iter()
        .all(|s| matches!(s.status, PlanStepStatus::Done | PlanStepStatus::Skipped))
    {
        return AgentStageStepStatus::Succeeded;
    }
    AgentStageStepStatus::Running
}

pub fn stage_step_status_label(status: AgentStageStepStatus) -> &'static str {
    match status {
        AgentStageStepStatus::Pending => "待开始",
        AgentStageStepStatus::Running => "执行中",
        AgentStageStepStatus::Succeeded => "已完成",
        AgentStageStepStatus::Failed => "失败",
        AgentStageStepStatus::Cancelled => "已取消",
    }
}

pub fn tool_display_name(tool_name: &str) -> &str {
    match tool_name {
        "search_stock" => "标的检索",
        "get_company_profile" => "公司概况",
        "get_quote" => "实时行情报价",
        "get_historical_prices" => "历史 K 线数据",
        "get_income_statement" => "利润表",
        "get_balance_sheet" => "资产负债表",
        "get_cash_flow_statement" => "现金流量表",
        "get_key_metrics" => "核心财务指标",
        "get_financial_ratios" => "财务比率",
        "screen_stocks" => "股票筛选",
        "get_stock_news" => "标的新闻动态",
        "compare_companies" => "同业横向对标",
        "calculate_dcf" => "DCF 现金流估值",
        "calculate_growth_rates" => "成长性测算",
        "calculate_technical_indicators" => "技术指标计算",
        "create_chart" => "创建图表视图",
        "create_research_report" => "生成研究报告",
        "update_watchlist" => "更新自选股",
        "get_watchlist" => "读取自选股",
        "list_artifacts" => "检索研究产物",
        "read_artifact" => "读取产物详情",
        "list_workspace_files" => "列出工作区资料",
        "query_workspace_file" => "检索本地资料",
        "output_query" => "检索大输出缓存",
        "run_python_analysis" => "Python 沙箱建模",
        "update_todo_list" => "更新研究规划",
        other => other,
    }
}

pub fn tool_short_label(tool_name: &str) -> &str {
    match tool_name {
        "search_stock" => "搜股",
        "get_company_profile" => "公司概况",
        "get_quote" => "行情报价",
        "get_historical_prices" => "历史 K 线",
        "get_income_statement" => "利润表",
        "get_balance_sheet" => "负债表",
        "get_cash_flow_statement" => "现金流",
        "get_key_metrics" => "关键指标",
        "get_financial_ratios" => "财务比率",
        "screen_stocks" => "股票筛选",
        "get_stock_news" => "新闻动态",
        "compare_companies" => "同业对标",
        "calculate_dcf" => "DCF 估值",
        "calculate_growth_rates" => "成长测算",
        "calculate_technical_indicators" => "技术指标",
        "create_chart" => "行情图表",
        "create_research_report" => "研究报告",
        "update_watchlist" => "改自选",
        "get_watchlist" => "自选股",
        "list_artifacts" => "产物列表",
        "read_artifact" => "读产物",
        "list_workspace_files" => "资料列表",
        "query_workspace_file" => "查资料",
        "output_query" => "查缓存",
        "run_python_analysis" => "Python 建模",
        "update_todo_list" => "更新规划",
        other => other,
    }
}

pub fn tool_icon(tool_name: &str) -> IconName {
    match tool_name {
        "search_stock" | "screen_stocks" => IconName::Compass,
        "get_company_profile" | "get_stock_news" => IconName::BookOpen,
        "get_quote" | "get_historical_prices" | "calculate_technical_indicators"
        | "create_chart" => IconName::ChartCandlestick,
        "get_income_statement"
        | "get_balance_sheet"
        | "get_cash_flow_statement"
        | "get_key_metrics"
        | "get_financial_ratios"
        | "compare_companies" => IconName::Table,
        "calculate_dcf" | "calculate_growth_rates" => IconName::Calculator,
        "create_research_report" | "read_artifact" => IconName::FileText,
        "list_artifacts" | "get_watchlist" => IconName::Bookmark,
        "update_watchlist" => IconName::ShieldCheck,
        "list_workspace_files" | "query_workspace_file" | "output_query" => IconName::Database,
        "run_python_analysis" => IconName::Terminal,
        "update_todo_list" => IconName::Layers,
        _ => IconName::Wrench,
    }
}

pub fn skill_zh_name<'a>(id: &str, fallback: &'a str) -> &'a str {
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

pub fn skill_icon(id: &str) -> IconName {
    match id {
        "dcf-valuation" => IconName::Calculator,
        "earnings-analysis" | "fundamental-analysis" => IconName::Table,
        "investment-memo" => IconName::FileText,
        "portfolio-analysis" => IconName::Layers,
        "quant-analysis" => IconName::Terminal,
        "sector-research" => IconName::Compass,
        "technical-analysis" => IconName::ChartCandlestick,
        _ => IconName::BookOpen,
    }
}

pub fn skill_default_prompt(id: &str, name: &str) -> String {
    match id {
        "fundamental-analysis" => {
            "请围绕核心财务三张表、盈利质量、现金流兑现与风险项，执行一次完整的基本面深度研究。".to_string()
        }
        "technical-analysis" => {
            "请拉取近期历史 K 线并计算均线、RSI、MACD 与关键支撑阻力位，给出量价结构解读。".to_string()
        }
        "dcf-valuation" => {
            "请搭建两阶段自由现金流折现模型 (DCF)，输出内在价值估计与 WACC/永续增长率敏感性矩阵。".to_string()
        }
        "earnings-analysis" => {
            "请围绕最新报告期拆解营收增速、毛利率与净利率变化、自由现金流表现与关键风险提示。".to_string()
        }
        "sector-research" => {
            "请筛选行业可比公司，横向对比估值倍数、盈利能力、成长性与竞争格局，输出对标表。".to_string()
        }
        "portfolio-analysis" => {
            "请读取当前自选股清单，在 Python 沙箱中评估收益波动、相关性矩阵与集中度风险。".to_string()
        }
        "investment-memo" => {
            "请串联基本面、同业对标与 DCF 估值，生成一篇带完整可追溯证据链的投研备忘录报告。".to_string()
        }
        "quant-analysis" => {
            "请在 Python 沙箱中运行定量分析（如收益分布、回撤或蒙特卡洛模拟），输出关键指标与可视化序列。".to_string()
        }
        _ => format!("请使用「{name}」投研方法论完成一次结构化分析并产出研究产物。"),
    }
}

pub fn format_bytes_human(bytes: u64) -> String {
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", b / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.2} MB", b / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", b / (1024.0 * 1024.0 * 1024.0))
    }
}

pub fn format_token_count(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.2}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}K", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use folio_agent::{
        PlanStep, StatusNoticeEvent, ToolCallEvent, ToolResultEvent,
    };
    use folio_finance::DataOriginKind;
    use serde_json::json;

    use super::*;

    fn sample_evidence(metric: &str, value: &str) -> EvidenceRef {
        EvidenceRef {
            id: format!("ev-{metric}"),
            symbol: "AAPL".to_string(),
            metric: metric.to_string(),
            value_text: value.to_string(),
            currency: Some("USD".to_string()),
            period: Some("FY2025".to_string()),
            fiscal_year: Some(2025),
            formula: None,
            source: "FMP".to_string(),
            endpoint: "/income-statement".to_string(),
            origin_kind: DataOriginKind::LiveQuote,
            retrieved_at: Utc::now(),
        }
    }

    fn sample_artifact_record(id: &str, title: &str) -> ArtifactRecord {
        ArtifactRecord {
            id: id.to_string(),
            session_id: Some("sess-1".to_string()),
            symbol: Some("AAPL".to_string()),
            kind: "research_report".to_string(),
            title: title.to_string(),
            content_json: r#"{"ok":true}"#.to_string(),
            markdown_body: Some("# 结论".to_string()),
            created_at: "2026-12-27T00:00:00Z".to_string(),
            updated_at: "2026-12-27T00:00:00Z".to_string(),
            report_id: None,
            thread_id: None,
        }
    }

    fn sample_session_record(id: &str, status: &str, err: Option<&str>) -> SessionRecord {
        SessionRecord {
            id: id.to_string(),
            workspace_id: None,
            title: "AAPL 深度研究".to_string(),
            symbol: Some("AAPL".to_string()),
            skill_name: Some("investment-memo".to_string()),
            provider_id: Some("mock-demo".to_string()),
            status: status.to_string(),
            token_budget: 200_000,
            tool_call_budget: 32,
            tokens_used: 12_345,
            tool_calls_used: 4,
            error_message: err.map(|s| s.to_string()),
            created_at: "2026-12-27T00:00:00Z".to_string(),
            updated_at: "2026-12-27T00:01:00Z".to_string(),
        }
    }

    fn event_row(seq: i64, evt: &AgentEvent) -> AgentEventRecord {
        AgentEventRecord {
            id: seq,
            session_id: "sess-1".to_string(),
            seq,
            event_type: evt.event_type().to_string(),
            payload_json: serde_json::to_string(evt).unwrap(),
            created_at: "2026-12-27T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn event_progression_and_live_follow() {
        let mut state = AgentStageState::new();
        state.on_new_turn(1, "分析苹果公司");

        state.apply_agent_event(&AgentEvent::PlanUpdated(ResearchPlan {
            goal: "完成 AAPL 估值".to_string(),
            task_type: Some("dcf-valuation".to_string()),
            steps: vec![PlanStep {
                id: "p1".to_string(),
                title: "读取行情".to_string(),
                status: PlanStepStatus::InProgress,
                detail: None,
            }],
        }));
        assert_eq!(state.step_count(), 1);
        assert!(matches!(
            state.active_step().unwrap().kind,
            AgentStageKind::Plan { .. }
        ));

        state.apply_agent_event(&AgentEvent::ReasoningDelta("先查看".to_string()));
        state.apply_agent_event(&AgentEvent::ReasoningDelta("最新股价".to_string()));
        assert_eq!(state.step_count(), 2);
        match &state.active_step().unwrap().kind {
            AgentStageKind::Thinking { text, finished } => {
                assert_eq!(text, "先查看最新股价");
                assert!(!finished);
            }
            _ => panic!("expected Thinking step"),
        }

        state.apply_agent_event(&AgentEvent::ToolCallStarted(ToolCallEvent {
            call_id: "call-1".to_string(),
            tool_name: "get_quote".to_string(),
            redacted_args: json!({"symbol": "AAPL"}),
            started_at: Utc::now(),
        }));
        assert_eq!(state.step_count(), 3);
        assert_eq!(state.active_tool_call_id(), Some("call-1"));
        assert!(matches!(
            state.steps[1].kind,
            AgentStageKind::Thinking { finished: true, .. }
        ));

        state.apply_agent_event(&AgentEvent::ToolCallCompleted(ToolResultEvent {
            call_id: "call-1".to_string(),
            tool_name: "get_quote".to_string(),
            succeeded: true,
            summary: "AAPL 最新价 225.10".to_string(),
            artifact_ids: vec![],
            evidence: vec![sample_evidence("price", "225.10")],
            duration_ms: 142,
            structured_data: Some(json!({"symbol": "AAPL", "price": 225.1})),
        }));
        assert_eq!(state.step_count(), 3);
        assert_eq!(state.active_step().unwrap().status, AgentStageStepStatus::Succeeded);
        if let AgentStageKind::ToolExecution {
            args_raw,
            structured_data_raw,
            duration_ms,
            evidence,
            ..
        } = &state.active_step().unwrap().kind
        {
            assert!(args_raw.as_deref().unwrap().contains("AAPL"));
            assert!(structured_data_raw.as_deref().unwrap().contains("225.1"));
            assert_eq!(*duration_ms, Some(142));
            assert_eq!(evidence.len(), 1);
        } else {
            panic!("expected ToolExecution step");
        }
        let tool_step_id = state.active_step().unwrap().id.clone();
        assert!(state.handle_tool_args_json_action(&tool_step_id, JsonViewAction::ToggleFormat));

        state.apply_agent_event(&AgentEvent::ArtifactCreated(ArtifactSummary {
            id: "art-1".to_string(),
            symbol: Some("AAPL".to_string()),
            kind: "research_report".to_string(),
            title: "AAPL 投研报告".to_string(),
            evidence_count: 5,
        }));
        assert_eq!(state.active_artifact_id(), Some("art-1"));

        state.apply_agent_event(&AgentEvent::TextDelta("核心结论如下。".to_string()));
        state.apply_agent_event(&AgentEvent::UsageUpdated(TokenUsage {
            input_tokens: 1000,
            output_tokens: 500,
            cached_input_tokens: 400,
            cache_creation_input_tokens: 100,
            total_tokens: 1500,
            tool_calls_used: 1,
        }));
        state.apply_agent_event(&AgentEvent::RunCompleted {
            session_id: "sess-1".to_string(),
            final_text: "核心结论如下。估值合理。".to_string(),
        });
        assert!(!state.is_running);
        match &state.active_step().unwrap().kind {
            AgentStageKind::Synthesis {
                text,
                streaming,
                artifacts,
                usage,
                ..
            } => {
                assert_eq!(text, "核心结论如下。估值合理。");
                assert!(!streaming);
                assert_eq!(artifacts.len(), 1);
                assert_eq!(usage.total_tokens, 1500);
            }
            _ => panic!("expected Synthesis step"),
        }
    }

    #[test]
    fn manual_review_disables_live_follow_until_resumed() {
        let mut state = AgentStageState::new();
        state.apply_agent_event(&AgentEvent::StatusNotice(StatusNoticeEvent {
            stage: "init".to_string(),
            message: "初始化".to_string(),
            retry_attempt: None,
            retry_max_attempts: None,
        }));
        let first_id = state.steps[0].id.clone();

        state.apply_agent_event(&AgentEvent::ToolCallStarted(ToolCallEvent {
            call_id: "c1".to_string(),
            tool_name: "get_quote".to_string(),
            redacted_args: json!({}),
            started_at: Utc::now(),
        }));
        assert!(state.select_step(&first_id));
        assert!(!state.is_follow_live());
        assert_eq!(state.selected_step_id(), Some(first_id.as_str()));

        state.apply_agent_event(&AgentEvent::ArtifactCreated(ArtifactSummary {
            id: "art-2".to_string(),
            symbol: Some("MSFT".to_string()),
            kind: "valuation_model".to_string(),
            title: "MSFT DCF".to_string(),
            evidence_count: 3,
        }));
        // follow_live=false 时不应抢夺焦点
        assert_eq!(state.selected_step_id(), Some(first_id.as_str()));

        state.resume_live();
        assert!(state.is_follow_live());
        assert_eq!(state.active_artifact_id(), Some("art-2"));
    }

    #[test]
    fn tool_call_and_artifact_linking_and_cache() {
        let mut state = AgentStageState::new();
        state.apply_agent_event(&AgentEvent::ToolCallStarted(ToolCallEvent {
            call_id: "call-py".to_string(),
            tool_name: "run_python_analysis".to_string(),
            redacted_args: json!({"code": "print(1)"}),
            started_at: Utc::now(),
        }));
        let py_step_id = state.steps[0].id.clone();

        let art_step_id = state.focus_artifact("art-99", "定量分析报告", "quant_analysis", Some("nvda"));
        assert!(!state.is_follow_live());
        assert_eq!(state.active_artifact_id(), Some("art-99"));
        assert_eq!(state.active_tool_call_id(), None);
        assert!(state.needs_artifact_load("art-99"));

        state.set_artifact_loading("art-99", "定量分析报告");
        assert!(!state.needs_artifact_load("art-99"));
        assert!(!state.is_artifact_ready("art-99"));

        state.mark_artifact_failed("art-99", "timeout");
        assert!(state.needs_artifact_load("art-99"));

        state.upsert_loaded_artifact(
            sample_artifact_record("art-99", "定量分析报告"),
            vec![],
            vec![],
            HashMap::new(),
        );
        assert!(state.is_artifact_ready("art-99"));
        assert!(!state.needs_artifact_load("art-99"));

        assert!(state.select_tool_call("call-py"));
        assert_eq!(state.selected_step_id(), Some(py_step_id.as_str()));
        assert_eq!(state.active_tool_call_id(), Some("call-py"));

        assert!(state.handle_tool_json_action(&py_step_id, JsonViewAction::ToggleFormat));
        assert!(!state.handle_tool_json_action(&art_step_id, JsonViewAction::ToggleFormat));
    }

    #[test]
    fn approval_request_and_resolution() {
        let mut state = AgentStageState::new();
        state.apply_agent_event(&AgentEvent::ApprovalRequested(ApprovalRequest {
            approval_id: "appr-1".to_string(),
            tool_name: "update_watchlist".to_string(),
            reason: "添加 NVDA 到自选股".to_string(),
            preview_args: json!({"symbol": "NVDA"}),
        }));
        assert_eq!(state.active_step().unwrap().status, AgentStageStepStatus::Running);
        assert!(state.mark_approval_resolved("appr-1", ApprovalDecision::Approve));
        assert_eq!(state.active_step().unwrap().status, AgentStageStepStatus::Succeeded);

        state.apply_agent_event(&AgentEvent::ApprovalRequested(ApprovalRequest {
            approval_id: "appr-2".to_string(),
            tool_name: "update_watchlist".to_string(),
            reason: "移除 TSLA".to_string(),
            preview_args: json!({"symbol": "TSLA"}),
        }));
        assert!(state.mark_approval_resolved("appr-2", ApprovalDecision::Deny));
        assert_eq!(state.active_step().unwrap().status, AgentStageStepStatus::Cancelled);
        assert!(!state.mark_approval_resolved("missing", ApprovalDecision::Approve));
    }

    #[test]
    fn workspace_commands_open_chart_and_artifact() {
        let mut state = AgentStageState::new();
        state.apply_workspace_command(&WorkspaceCommand::OpenChart {
            symbol: "tsla".to_string(),
            indicators: vec!["SMA".to_string(), "RSI".to_string()],
        });
        assert_eq!(state.step_count(), 1);
        assert_eq!(state.active_chart_symbol(), Some("TSLA"));

        state.apply_workspace_command(&WorkspaceCommand::OpenChart {
            symbol: "TSLA".to_string(),
            indicators: vec!["MACD".to_string()],
        });
        assert_eq!(state.step_count(), 1);
        match &state.active_step().unwrap().kind {
            AgentStageKind::ChartPreview { indicators, .. } => {
                assert_eq!(indicators, &vec!["MACD".to_string()]);
            }
            _ => panic!("expected ChartPreview"),
        }

        state.apply_workspace_command(&WorkspaceCommand::OpenArtifact {
            artifact_id: "art-ws-1".to_string(),
            title: "外部打开报告".to_string(),
        });
        assert_eq!(state.active_artifact_id(), Some("art-ws-1"));
        assert!(!state.is_follow_live());

        let count_before = state.step_count();
        state.apply_workspace_command(&WorkspaceCommand::RefreshWatchlist);
        assert_eq!(state.step_count(), count_before);
    }

    #[test]
    fn replay_session_events_rebuilds_and_focuses_last_artifact_or_synthesis() {
        let session = sample_session_record("sess-1", "completed", None);
        let events = vec![
            event_row(
                1,
                &AgentEvent::RunStarted {
                    session_id: "sess-1".to_string(),
                    title: "AAPL 深度研究".to_string(),
                },
            ),
            event_row(
                2,
                &AgentEvent::ToolCallStarted(ToolCallEvent {
                    call_id: "c1".to_string(),
                    tool_name: "get_income_statement".to_string(),
                    redacted_args: json!({"symbol": "AAPL"}),
                    started_at: Utc::now(),
                }),
            ),
            event_row(
                3,
                &AgentEvent::ToolCallCompleted(ToolResultEvent {
                    call_id: "c1".to_string(),
                    tool_name: "get_income_statement".to_string(),
                    succeeded: true,
                    summary: "已获取利润表".to_string(),
                    artifact_ids: vec![],
                    evidence: vec![],
                    duration_ms: 88,
                    structured_data: Some(json!({"rows": []})),
                }),
            ),
            event_row(
                4,
                &AgentEvent::ArtifactCreated(ArtifactSummary {
                    id: "art-hist-1".to_string(),
                    symbol: Some("AAPL".to_string()),
                    kind: "research_report".to_string(),
                    title: "历史报告".to_string(),
                    evidence_count: 8,
                }),
            ),
            AgentEventRecord {
                id: 99,
                session_id: "sess-1".to_string(),
                seq: 99,
                event_type: "corrupt".to_string(),
                payload_json: "{not valid json".to_string(),
                created_at: "2026-12-27T00:00:00Z".to_string(),
            },
        ];

        let mut state = AgentStageState::new();
        state.replay_session_events(&session, &events);
        assert_eq!(state.step_count(), 2);
        assert_eq!(state.active_artifact_id(), Some("art-hist-1"));
        assert!(!state.is_running);
        assert_eq!(state.usage.total_tokens, 12_345);
        assert_eq!(state.usage.tool_calls_used, 4);

        let failed_session = sample_session_record("sess-2", "failed", Some("API limit"));
        let mut failed_state = AgentStageState::new();
        failed_state.replay_session_events(&failed_session, &events);
        match &failed_state.active_step().unwrap().kind {
            AgentStageKind::Synthesis { error, .. } => {
                assert_eq!(error.as_deref(), Some("API limit"));
            }
            _ => panic!("expected Synthesis error step"),
        }

        failed_state.reset();
        assert_eq!(failed_state.step_count(), 0);
        assert!(failed_state.is_follow_live());
        assert!(failed_state.active_session_id.is_none());
    }
}
