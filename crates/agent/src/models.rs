use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use folio_credentials::CredentialRef;
use folio_finance::{DataError, EvidenceRef};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmProviderKind {
    OpenAi,
    Anthropic,
    Gemini,
    DeepSeek,
    OpenRouter,
    CustomOpenAi,
    Ollama,
    MockDemo,
}

impl LlmProviderKind {
    pub const ALL_PROTOCOLS: [Self; 8] = [
        Self::MockDemo,
        Self::OpenAi,
        Self::Anthropic,
        Self::Gemini,
        Self::DeepSeek,
        Self::OpenRouter,
        Self::CustomOpenAi,
        Self::Ollama,
    ];

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Anthropic => "Anthropic Claude",
            Self::Gemini => "Google Gemini",
            Self::DeepSeek => "DeepSeek",
            Self::OpenRouter => "OpenRouter",
            Self::CustomOpenAi => "Custom OpenAI-Compatible",
            Self::Ollama => "Ollama (Local)",
            Self::MockDemo => "Mock Research Demo (No Key)",
        }
    }

    pub fn protocol_label(&self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI 协议",
            Self::Anthropic => "Anthropic 协议",
            Self::Gemini => "Gemini 协议",
            Self::DeepSeek => "DeepSeek (OpenAI 兼容)",
            Self::OpenRouter => "OpenRouter (OpenAI 兼容)",
            Self::CustomOpenAi => "自定义 OpenAI 兼容网关",
            Self::Ollama => "Ollama 本地服务",
            Self::MockDemo => "离线演示模式",
        }
    }

    pub fn requires_api_key(&self) -> bool {
        !matches!(self, Self::Ollama | Self::MockDemo)
    }

    pub fn default_base_url(&self) -> &'static str {
        match self {
            Self::OpenAi => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com",
            Self::Gemini => "https://generativelanguage.googleapis.com",
            Self::DeepSeek => "https://api.deepseek.com",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::CustomOpenAi => "https://api.openai.com/v1",
            Self::Ollama => "http://localhost:11434",
            Self::MockDemo => "mock://local",
        }
    }

    pub fn default_model(&self) -> &'static str {
        match self {
            Self::OpenAi => "gpt-4.1",
            Self::Anthropic => "claude-sonnet-4-6",
            Self::Gemini => "gemini-2.5-pro",
            Self::DeepSeek => "deepseek-chat",
            Self::OpenRouter => "anthropic/claude-sonnet-4.6",
            Self::CustomOpenAi => "gpt-4.1",
            Self::Ollama => "qwen3:14b",
            Self::MockDemo => "folio-mock-analyst-v1",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::DeepSeek => "deepseek",
            Self::OpenRouter => "openrouter",
            Self::CustomOpenAi => "custom_openai",
            Self::Ollama => "ollama",
            Self::MockDemo => "mock_demo",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "openai" => Self::OpenAi,
            "anthropic" => Self::Anthropic,
            "gemini" => Self::Gemini,
            "deepseek" => Self::DeepSeek,
            "openrouter" => Self::OpenRouter,
            "custom_openai" => Self::CustomOpenAi,
            "ollama" => Self::Ollama,
            _ => Self::MockDemo,
        }
    }
}

/// LLM 供应商配置（绝不携带明文 API Key，仅持有 `credential_ref`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmProviderConfig {
    pub id: String,
    pub kind: LlmProviderKind,
    pub display_name: String,
    pub base_url: Option<String>,
    pub model: String,
    pub credential_ref: CredentialRef,
    pub anthropic_version: Option<String>,
}

/// 双模型角色路由：主力投研模型（多轮工具与深度推理）vs 轻量高速模型（大批量/低延迟微任务）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    Primary,
    Fast,
}

/// 单模型功能能力配置与自检结果（持久化于 `capabilities_json.model_capabilities`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCapabilityConfig {
    #[serde(default)]
    pub text_generation: bool,
    #[serde(default)]
    pub streaming: bool,
    #[serde(default)]
    pub tool_calling: bool,
    #[serde(default)]
    pub fast_tasks: bool,
    #[serde(default)]
    pub note: String,
}

impl ModelCapabilityConfig {
    pub fn from_test_report(report: &ConnectionTestReport, prev: Option<&Self>) -> Self {
        Self {
            text_generation: report.text_generation_ok,
            streaming: report.streaming_ok,
            tool_calling: report.tool_calling_ok,
            fast_tasks: prev.map(|p| p.fast_tasks).unwrap_or(false),
            note: prev.map(|p| p.note.clone()).unwrap_or_default(),
        }
    }
}

/// 面向工作面板的具体 AI 工作分工枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelTaskKind {
    ResearchChat,
    SessionTitle,
    EvidenceExplain,
    EvidenceAudit,
    FinancialCellExplain,
    WatchlistScan,
}

impl ModelTaskKind {
    pub const ALL: [Self; 6] = [
        Self::ResearchChat,
        Self::SessionTitle,
        Self::EvidenceExplain,
        Self::EvidenceAudit,
        Self::FinancialCellExplain,
        Self::WatchlistScan,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::ResearchChat => "主力投研对话",
            Self::SessionTitle => "会话标题生成",
            Self::EvidenceExplain => "证据逐条解读",
            Self::EvidenceAudit => "产物证据批量审计",
            Self::FinancialCellExplain => "财报指标解读",
            Self::WatchlistScan => "自选股异动快扫",
        }
    }

    pub fn description(&self) -> &'static str {
        match self {
            Self::ResearchChat => {
                "多轮推理、规划研究步骤并调用行情/财报/Python 沙箱等工具完成深度研报。"
            }
            Self::SessionTitle => "根据首轮提问自动提炼简洁中文会话标题，用于历史列表快速检索。",
            Self::EvidenceExplain => "对单条研究证据进行口径解释、来源核验与可信度说明。",
            Self::EvidenceAudit => "在产物面板中批量审计多条数据证据的一致性与风险点。",
            Self::FinancialCellExplain => {
                "解释财报表格中单个财务指标的计算口径、同环比变化与业务含义。"
            }
            Self::WatchlistScan => "批量扫描自选股近期行情变化与新闻异动，生成简明摘要与情绪标签。",
        }
    }

    pub fn recommended_hint(&self) -> &'static str {
        match self {
            Self::ResearchChat => {
                "推荐：支持严格工具调用 (Tool Calling) 与流式输出的主力推理模型。"
            }
            Self::SessionTitle => "推荐：低延迟轻量高速模型，仅需基础文本生成能力。",
            Self::EvidenceExplain => "推荐：响应快的轻量模型，具备基础文本与 JSON 抽取稳定性。",
            Self::EvidenceAudit => "推荐：结构化输出稳定的轻量模型，便于批量并发核验。",
            Self::FinancialCellExplain => "推荐：低延迟轻量模型，能准确解释财务指标口径。",
            Self::WatchlistScan => "推荐：低延迟轻量模型，适合多标的并发摘要扫描。",
        }
    }

    pub fn is_lightweight(&self) -> bool {
        !matches!(self, Self::ResearchChat)
    }

    pub fn default_role(&self) -> ModelRole {
        match self {
            Self::ResearchChat => ModelRole::Primary,
            _ => ModelRole::Fast,
        }
    }
}

/// 单个工作分工所绑定的 `(profile_id, model)`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelTaskBinding {
    pub profile_id: String,
    pub model: String,
}

/// 持久化于 `<data_dir>/model_task_assignments.json` 的工作分工路由表。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelTaskAssignments {
    #[serde(default)]
    pub bindings: std::collections::BTreeMap<ModelTaskKind, ModelTaskBinding>,
}

/// 持久化于 `provider_configs.capabilities_json` 的多模型扩展元数据（绝不含明文 API Key）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LlmProviderProfileMeta {
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub is_fast_default: bool,
    #[serde(default)]
    pub fast_model: Option<String>,
    #[serde(default)]
    pub anthropic_version: Option<String>,
    #[serde(default)]
    pub model_capabilities: std::collections::BTreeMap<String, ModelCapabilityConfig>,
}

/// 用户在设置页中管理的单个 API 供应方 Profile（可挂载多个自定义/拉取的模型 ID）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmProviderProfile {
    pub id: String,
    pub kind: LlmProviderKind,
    pub display_name: String,
    pub base_url: Option<String>,
    pub default_model: String,
    pub models: Vec<String>,
    pub credential_ref: CredentialRef,
    pub masked_key_preview: Option<String>,
    pub is_primary: bool,
    pub is_fast: bool,
    pub fast_model: Option<String>,
    pub anthropic_version: Option<String>,
    #[serde(default)]
    pub model_capabilities: std::collections::BTreeMap<String, ModelCapabilityConfig>,
}

impl LlmProviderProfile {
    pub fn to_config(&self, model_override: Option<&str>) -> LlmProviderConfig {
        let chosen = model_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(self.default_model.trim());
        LlmProviderConfig {
            id: self.id.clone(),
            kind: self.kind,
            display_name: self.display_name.clone(),
            base_url: self.base_url.clone(),
            model: if chosen.is_empty() {
                self.kind.default_model().to_string()
            } else {
                chosen.to_string()
            },
            credential_ref: self.credential_ref.clone(),
            anthropic_version: self.anthropic_version.clone(),
        }
    }
}

/// 模型连接三项自检结果（研发计划 5.1.2 节）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionTestReport {
    pub provider_kind: LlmProviderKind,
    pub model: String,
    pub text_generation_ok: bool,
    pub text_detail: String,
    pub streaming_ok: bool,
    pub streaming_detail: String,
    pub tool_calling_ok: bool,
    pub tool_calling_detail: String,
}

impl ConnectionTestReport {
    pub fn all_passed(&self) -> bool {
        self.text_generation_ok && self.streaming_ok && self.tool_calling_ok
    }
}

/// 运行时预算与安全护栏策略（研发计划 5.2.6 节）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetPolicy {
    pub max_turns: usize,
    pub max_tool_calls: u32,
    pub max_total_tokens: u64,
    pub step_timeout_secs: u64,
    pub total_timeout_secs: u64,
    pub require_approval_for_writes: bool,
}

impl Default for BudgetPolicy {
    fn default() -> Self {
        Self {
            max_turns: 16,
            max_tool_calls: 32,
            max_total_tokens: 400_000,
            step_timeout_secs: 60,
            total_timeout_secs: 300,
            require_approval_for_writes: false,
        }
    }
}

/// 人机共用工作区命令流（Agent 工具与人类 UI 操作统一发送此强类型命令）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum WorkspaceCommand {
    OpenChart {
        symbol: String,
        indicators: Vec<String>,
    },
    OpenArtifact {
        artifact_id: String,
        title: String,
    },
    OpenFinancials {
        symbol: String,
    },
    RefreshWatchlist,
}

/// 统一结构化工具输出（研发计划 5.2.3 节）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolOutput {
    pub summary: String,
    pub artifact_ids: Vec<String>,
    pub evidence: Vec<EvidenceRef>,
    pub structured_data: serde_json::Value,
}

/// 发送给 `AgentBackend::start` 的标准化运行请求。
#[derive(Clone)]
pub struct AgentRequest {
    pub session_id: String,
    pub kernel_session_id: String,
    pub prompt: String,
    pub active_symbol: Option<String>,
    pub watchlist_symbols: Vec<String>,
    pub active_skill: Option<String>,
    pub history_messages: Vec<(String, String)>,
    pub provider: LlmProviderConfig,
    pub budget: BudgetPolicy,
    pub system_preamble: String,
}

impl fmt::Debug for AgentRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentRequest")
            .field("session_id", &self.session_id)
            .field("kernel_session_id", &self.kernel_session_id)
            .field("active_symbol", &self.active_symbol)
            .field("active_skill", &self.active_skill)
            .field("provider", &self.provider.id)
            .field("model", &self.provider.model)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentOutcome {
    pub session_id: String,
    pub final_text: String,
    pub artifact_ids: Vec<String>,
    pub tokens_used: u64,
    pub tool_calls_used: u32,
}

#[derive(Debug, Clone, Error)]
pub enum AgentError {
    #[error("missing API key for provider `{0}`")]
    MissingCredential(String),

    #[error("authentication failed for provider: {0}")]
    AuthenticationFailed(String),

    #[error("model not found or unsupported by provider: {0}")]
    ModelNotFound(String),

    #[error("network or upstream provider error: {0}")]
    Provider(String),

    #[error("invalid JSON or tool call payload from model: {0}")]
    InvalidModelPayload(String),

    #[error("rate limited by model provider (429): {0}")]
    RateLimited(String),

    #[error("context window or budget limit exceeded: {0}")]
    BudgetOrContextExceeded(String),

    #[error("agent run timed out after {0}s")]
    TimedOut(u64),

    #[error("agent run cancelled")]
    Cancelled,

    #[error("data provider error: {0}")]
    Data(#[from] DataError),

    #[error("storage error: {0}")]
    Storage(String),
}

impl AgentError {
    /// 结构化错误分类码（供 UI 与日志做差异化展示与行动引导）。
    pub fn error_code(&self) -> &'static str {
        match self {
            Self::MissingCredential(_) => "missing_credential",
            Self::AuthenticationFailed(_) => "authentication_failed",
            Self::ModelNotFound(_) => "model_not_found",
            Self::Provider(_) => "provider_error",
            Self::InvalidModelPayload(_) => "invalid_model_payload",
            Self::RateLimited(_) => "rate_limited",
            Self::BudgetOrContextExceeded(_) => "budget_or_context_exceeded",
            Self::TimedOut(_) => "timed_out",
            Self::Cancelled => "cancelled",
            Self::Data(_) => "data_error",
            Self::Storage(_) => "storage_error",
        }
    }

    /// 是否属于瞬时故障（限流、超时或上游网络错误），适合重试或降级模型。
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::RateLimited(_) | Self::TimedOut(_) | Self::Provider(_)
        )
    }

    /// Fast 模型失败时是否应该自动回落到 Primary 模型重试。
    pub fn should_fallback_from_fast(&self) -> bool {
        !matches!(self, Self::Cancelled)
    }

    /// 面向终端用户的中文修复建议。
    pub fn suggested_action_zh(&self) -> &'static str {
        match self {
            Self::MissingCredential(_) | Self::AuthenticationFailed(_) => {
                "请前往「设置 → AI 模型配置」核对 API Key 是否有效及权限是否充足"
            }
            Self::ModelNotFound(_) => {
                "请在「设置 → AI 模型配置」确认当前模型 ID 是否被供应商支持或重新拉取模型列表"
            }
            Self::RateLimited(_) => "触发供应商速率限制，请稍后重试或切换备用模型",
            Self::BudgetOrContextExceeded(_) => {
                "已触及上下文或预算上限，可新开会话或在「设置 → Agent」调高预算"
            }
            Self::TimedOut(_) => "请求响应超时，建议重试或检查网络连通性",
            Self::Cancelled => "任务已取消",
            Self::InvalidModelPayload(_) => {
                "模型返回载荷格式异常，建议重试或切换支持严格 Tool Calling 的模型"
            }
            Self::Provider(_) | Self::Data(_) | Self::Storage(_) => {
                "请检查网络、数据源或本地存储状态后重试"
            }
        }
    }
}
