use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCategory {
    Llm,
    MarketData,
}

impl ProviderCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Llm => "llm",
            Self::MarketData => "market_data",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "market_data" => Self::MarketData,
            _ => Self::Llm,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ProviderConfigRecord {
    pub id: String,
    pub category: String,
    pub provider_kind: String,
    pub display_name: String,
    pub base_url: Option<String>,
    pub default_model: Option<String>,
    /// 仅保存如 `folio/fmp/default` 或 `folio/llm/openai` 的凭据引用，严禁保存明文 Key。
    pub credential_ref: String,
    pub capabilities_json: Option<String>,
    pub is_enabled: i64,
    pub is_default: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct WatchlistRecord {
    pub id: String,
    pub name: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct WatchlistItemRecord {
    pub watchlist_id: String,
    pub symbol: String,
    pub display_name: Option<String>,
    pub exchange: Option<String>,
    pub sort_order: i64,
    pub added_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ResearchWorkspaceRecord {
    pub id: String,
    pub title: String,
    pub active_symbol: Option<String>,
    pub open_tabs_json: String,
    pub layout_json: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Idle,
    Running,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

impl SessionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "running" => Self::Running,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "interrupted" => Self::Interrupted,
            _ => Self::Idle,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct SessionRecord {
    pub id: String,
    pub workspace_id: Option<String>,
    pub title: String,
    pub symbol: Option<String>,
    pub skill_name: Option<String>,
    pub provider_id: Option<String>,
    pub status: String,
    pub token_budget: i64,
    pub tool_call_budget: i64,
    pub tokens_used: i64,
    pub tool_calls_used: i64,
    pub error_message: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct AgentEventRecord {
    pub id: i64,
    pub session_id: String,
    pub seq: i64,
    pub event_type: String,
    pub payload_json: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    ResearchReport,
    ComparisonTable,
    ValuationModel,
    ChartSpec,
    DatasetRef,
    QuantAnalysis,
}

impl ArtifactKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ResearchReport => "research_report",
            Self::ComparisonTable => "comparison_table",
            Self::ValuationModel => "valuation_model",
            Self::ChartSpec => "chart_spec",
            Self::DatasetRef => "dataset_ref",
            Self::QuantAnalysis => "quant_analysis",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "comparison_table" => Self::ComparisonTable,
            "valuation_model" => Self::ValuationModel,
            "chart_spec" => Self::ChartSpec,
            "dataset_ref" => Self::DatasetRef,
            "quant_analysis" => Self::QuantAnalysis,
            _ => Self::ResearchReport,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ArtifactRecord {
    pub id: String,
    pub session_id: Option<String>,
    pub symbol: Option<String>,
    pub kind: String,
    pub title: String,
    pub content_json: String,
    pub markdown_body: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub report_id: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct EvidenceRefRecord {
    pub id: String,
    pub artifact_id: String,
    pub symbol: String,
    pub metric: String,
    pub value_text: String,
    pub currency: Option<String>,
    pub period: Option<String>,
    pub fiscal_year: Option<i64>,
    pub formula: Option<String>,
    pub source: String,
    pub endpoint: String,
    pub retrieved_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct EvidenceExplanationRecord {
    pub evidence_id: String,
    pub artifact_id: String,
    pub verification_status: String,
    pub verification_note: Option<String>,
    pub explanation_markdown: String,
    pub model_id: String,
    pub generated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct FastInsightRecord {
    pub cache_key: String,
    pub task_kind: String,
    pub symbol: Option<String>,
    pub summary_text: String,
    pub sentiment: Option<String>,
    pub model_id: String,
    pub created_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ToolAuditLogRecord {
    pub id: i64,
    pub session_id: String,
    pub tool_name: String,
    pub redacted_args_json: String,
    pub status: String,
    pub duration_ms: Option<i64>,
    pub error_summary: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct MarketCacheRecord {
    pub cache_key: String,
    pub endpoint: String,
    pub symbol: Option<String>,
    pub payload_json: String,
    pub retrieved_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct WorkspaceFileRecord {
    pub id: String,
    pub name: String,
    pub stored_path: String,
    pub source_path: Option<String>,
    pub mime_type: String,
    pub extension: String,
    pub size_bytes: i64,
    pub line_count: i64,
    pub sha256: String,
    pub schema_hint: Option<String>,
    pub summary: String,
    pub created_at: String,
    pub updated_at: String,
}

pub fn now_iso8601() -> String {
    Utc::now().to_rfc3339()
}

pub fn parse_iso8601(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}
