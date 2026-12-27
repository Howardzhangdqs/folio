use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use folio_finance::EvidenceRef;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStepStatus {
    Pending,
    InProgress,
    Done,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanStep {
    pub id: String,
    pub title: String,
    pub status: PlanStepStatus,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ResearchPlan {
    pub goal: String,
    #[serde(default)]
    pub task_type: Option<String>,
    pub steps: Vec<PlanStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallEvent {
    pub call_id: String,
    pub tool_name: String,
    pub redacted_args: serde_json::Value,
    pub started_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResultEvent {
    pub call_id: String,
    pub tool_name: String,
    pub succeeded: bool,
    pub summary: String,
    pub artifact_ids: Vec<String>,
    pub evidence: Vec<EvidenceRef>,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured_data: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtifactSummary {
    pub id: String,
    pub symbol: Option<String>,
    pub kind: String,
    pub title: String,
    pub evidence_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Approve,
    Deny,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub approval_id: String,
    pub tool_name: String,
    pub reason: String,
    pub preview_args: serde_json::Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default)]
    pub cached_input_tokens: u64,
    #[serde(default)]
    pub cache_creation_input_tokens: u64,
    pub total_tokens: u64,
    pub tool_calls_used: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusNoticeEvent {
    pub stage: String,
    pub message: String,
    #[serde(default)]
    pub retry_attempt: Option<u32>,
    #[serde(default)]
    pub retry_max_attempts: Option<u32>,
}

/// 统一 Agent 事件流协议（对应研发计划 5.2.2 节），推送至 GPUI 并落盘 SQLite。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum AgentEvent {
    RunStarted {
        session_id: String,
        title: String,
    },
    PlanUpdated(ResearchPlan),
    StatusNotice(StatusNoticeEvent),
    ReasoningDelta(String),
    TextDelta(String),
    ToolCallStarted(ToolCallEvent),
    ToolCallCompleted(ToolResultEvent),
    ArtifactCreated(ArtifactSummary),
    ApprovalRequested(ApprovalRequest),
    UsageUpdated(TokenUsage),
    RunCompleted {
        session_id: String,
        final_text: String,
    },
    RunFailed {
        session_id: String,
        error: String,
        #[serde(default)]
        error_code: Option<String>,
        #[serde(default)]
        retryable: bool,
    },
    Cancelled {
        session_id: String,
    },
}

impl AgentEvent {
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::RunStarted { .. } => "run_started",
            Self::PlanUpdated(_) => "plan_updated",
            Self::StatusNotice(_) => "status_notice",
            Self::ReasoningDelta(_) => "reasoning_delta",
            Self::TextDelta(_) => "text_delta",
            Self::ToolCallStarted(_) => "tool_call_started",
            Self::ToolCallCompleted(_) => "tool_call_completed",
            Self::ArtifactCreated(_) => "artifact_created",
            Self::ApprovalRequested(_) => "approval_requested",
            Self::UsageUpdated(_) => "usage_updated",
            Self::RunCompleted { .. } => "run_completed",
            Self::RunFailed { .. } => "run_failed",
            Self::Cancelled { .. } => "cancelled",
        }
    }
}
