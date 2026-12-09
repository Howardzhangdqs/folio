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
