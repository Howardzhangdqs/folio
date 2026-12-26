use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::{Stream, StreamExt};
use rig::DynModel;
use rig::agent::MultiTurnStreamItem;
use rig::completion::PromptError;
use rig::error::ProviderError;
use rig::message::ToolName;
use rig::operation::Completion;
use rig::prelude::*;
use rig::providers::anthropic::AnthropicConfig;
use rig::providers::gemini::GeminiConfig;
use rig::providers::ollama::OllamaConfig;
use rig::providers::openai::{
    OpenAIConfig, Route,
    wire::{DEEPSEEK, OPENROUTER},
};
use rig::streaming::{Item, StreamEvent};
use rig::tool::{DynamicTool, ToolOutput as RigToolOutput};
use rig::wire::Secret;
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use folio_credentials::CredentialManager;
use folio_finance::FinancialDataProvider;
use folio_sandbox::PythonSandbox;
use folio_storage::StoragePool;

use crate::backend::{AgentBackend, AgentEventSender};
use crate::context::truncate_history_to_char_budget;
use crate::events::{AgentEvent, PlanStepStatus, StatusNoticeEvent, TokenUsage};
use crate::models::{
    AgentError, AgentOutcome, AgentRequest, ConnectionTestReport, LlmProviderConfig,
    LlmProviderKind, WorkspaceCommand,
};
use crate::output_store::ToolOutputStore;
use crate::retry::{RetryDecision, RetryPolicy};
use crate::tools::todo_tools::{build_preset_plan, format_plan_for_prompt};
use crate::tools::{
    ApprovalGate, AutoApproveGate, ToolRuntimeEnv, build_rig_tools, mark_budget_soft_warning,
};

/// 基于 `rig =0.47.2` 的原生多模型 Agent 后端实现（严格禁用默认 `cli` feature）。
pub struct RigBackend {
    pub credentials: Arc<CredentialManager>,
    pub finance: Arc<dyn FinancialDataProvider>,
    pub storage: StoragePool,
    pub sandbox: Arc<PythonSandbox>,
    pub output_store: Arc<ToolOutputStore>,
    pub workspace_tx: mpsc::UnboundedSender<WorkspaceCommand>,
    pub approval_gate: Arc<dyn ApprovalGate>,
}

impl RigBackend {
    pub fn new(
        credentials: Arc<CredentialManager>,
        finance: Arc<dyn FinancialDataProvider>,
        storage: StoragePool,
        sandbox: Arc<PythonSandbox>,
        workspace_tx: mpsc::UnboundedSender<WorkspaceCommand>,
    ) -> Self {
        Self {
            credentials,
            finance,
            storage,
            sandbox,
            output_store: Arc::new(ToolOutputStore::default()),
            workspace_tx,
            approval_gate: Arc::new(AutoApproveGate),
        }
    }

    pub fn with_output_store(mut self, output_store: Arc<ToolOutputStore>) -> Self {
        self.output_store = output_store;
        self
    }

    pub fn with_approval_gate(mut self, gate: Arc<dyn ApprovalGate>) -> Self {
        self.approval_gate = gate;
        self
    }

    fn resolve_model(&self, cfg: &LlmProviderConfig) -> Result<DynModel<Completion>, AgentError> {
        let secret = if cfg.kind.requires_api_key() {
            let s = self
                .credentials
                .get_secret(&cfg.credential_ref)
                .map_err(|e| AgentError::MissingCredential(e.to_string()))?
                .ok_or_else(|| {
                    AgentError::MissingCredential(format!(
                        "No API key stored for {}",
                        cfg.display_name
                    ))
                })?;
            Some(s)
        } else {
            self.credentials
                .get_secret(&cfg.credential_ref)
                .ok()
                .flatten()
        };

        build_dyn_model(cfg, secret.as_ref())
    }
}

pub fn build_dyn_model(
    cfg: &LlmProviderConfig,
    secret: Option<&SecretString>,
) -> Result<DynModel<Completion>, AgentError> {
    let model_name = cfg.model.trim();
    if model_name.is_empty() {
        return Err(AgentError::Provider("model name cannot be empty".into()));
    }

    let key_str = secret.map(|s| s.expose_secret()).unwrap_or("");
    let custom_base = cfg
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let http_client = folio_llm_http_client();

    match cfg.kind {
        LlmProviderKind::OpenAi => {
            let mut conf = OpenAIConfig::new(Secret::from(key_str)).with_route(Route::Chat);
            if let Some(base) = custom_base {
                conf = conf.with_base_url(base);
            }
            Ok(conf.connect(http_client).completion(model_name).into())
        }
        LlmProviderKind::CustomOpenAi => {
            let mut conf = OpenAIConfig::new(Secret::from(key_str)).with_route(Route::Chat);
            if let Some(base) = custom_base {
                conf = conf.with_base_url(base);
            }
            Ok(conf.connect(http_client).completion(model_name).into())
        }
        LlmProviderKind::DeepSeek => {
            let mut conf = OpenAIConfig::with_key(&DEEPSEEK, Secret::from(key_str));
            if let Some(base) = custom_base {
                conf = conf.with_base_url(base);
            }
            Ok(conf.connect(http_client).completion(model_name).into())
        }
        LlmProviderKind::OpenRouter => {
            let mut conf = OpenAIConfig::with_key(&OPENROUTER, Secret::from(key_str));
            if let Some(base) = custom_base {
                conf = conf.with_base_url(base);
            }
            Ok(conf.connect(http_client).completion(model_name).into())
        }
        LlmProviderKind::Anthropic => {
            let mut conf = AnthropicConfig::new(Secret::from(key_str));
            if let Some(base) = custom_base {
                conf = conf.with_base_url(base);
            }
            if let Some(ver) = cfg.anthropic_version.as_deref().filter(|s| !s.is_empty()) {
                conf = conf.with_version(ver);
            }
            Ok(conf.connect(http_client).completion(model_name).into())
        }
        LlmProviderKind::Gemini => {
            let mut conf = GeminiConfig::new(Secret::from(key_str));
            if let Some(base) = custom_base {
                conf = conf.with_base_url(base);
            }
            Ok(conf.connect(http_client).completion(model_name).into())
        }
        LlmProviderKind::Ollama => {
            let mut conf = OllamaConfig::new();
            if let Some(base) = custom_base {
                conf = conf.with_base_url(base);
            }
            if !key_str.is_empty() {
                conf = conf.with_api_key(Secret::from(key_str));
            }
            Ok(conf.connect(http_client).completion(model_name).into())
        }
        LlmProviderKind::MockDemo => Err(AgentError::Provider(
            "MockDemo uses MockAgentBackend rather than RigBackend".to_string(),
        )),
    }
}

/// 复用与 `rig` 同源的 Reqwest 客户端，仅用于拉取 `/models` 等轻量元数据 HTTP 端点。
///
/// 禁止用于 LLM 流式对话：此处的整包 `.timeout(...)` 会在长响应中途掐断 SSE 流。
fn raw_reqwest_client() -> rig::rig_reqwest::reqwest::Client {
    static CLIENT: std::sync::OnceLock<rig::rig_reqwest::reqwest::Client> =
        std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            rig::rig_reqwest::reqwest::Client::builder()
                .user_agent("folio")
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(20))
                .build()
                .unwrap_or_default()
        })
        .clone()
}

const LLM_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const LLM_READ_TIMEOUT: Duration = Duration::from_secs(120);
const LLM_TCP_KEEPALIVE: Duration = Duration::from_secs(30);

/// 构建专用于 LLM 流式对话的 Reqwest 客户端。
///
/// 仅设置建连超时、空闲读超时与 TCP Keep-Alive，不设置整包 `.timeout(...)`，
/// 以避免长推演/长思考流式输出被中途截断；总耗时由外层 `AgentRuntime` 的
/// `budget.total_timeout_secs` 及各处 `tokio::time::timeout` / `CancellationToken` 统一控制。
fn build_llm_reqwest_client(
    connect_timeout: Duration,
    read_timeout: Duration,
) -> rig::rig_reqwest::reqwest::Client {
    rig::rig_reqwest::reqwest::Client::builder()
        .user_agent("folio")
        .connect_timeout(connect_timeout)
        .read_timeout(read_timeout)
        .tcp_keepalive(LLM_TCP_KEEPALIVE)
        .build()
        .unwrap_or_default()
}

fn folio_llm_http_client() -> rig::http_client::ReqwestClient {
    static CLIENT: std::sync::OnceLock<rig::http_client::ReqwestClient> =
        std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            rig::http_client::ReqwestClient::from(build_llm_reqwest_client(
                LLM_CONNECT_TIMEOUT,
                LLM_READ_TIMEOUT,
            ))
        })
        .clone()
}

/// 剥离模型输出中的 `<think>...</think>` 推理块（用于轻量高速任务的干净文本抽取）。
pub fn strip_think_blocks(raw: &str) -> String {
    let mut splitter = ThinkTagSplitter::default();
    let mut out = String::new();
    for (is_think, chunk) in splitter.push(raw) {
        if !is_think {
            out.push_str(&chunk);
        }
    }
    for (is_think, chunk) in splitter.finish() {
        if !is_think {
            out.push_str(&chunk);
        }
    }
    out.trim().to_string()
}

fn normalize_models_endpoint(kind: LlmProviderKind, base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    match kind {
        LlmProviderKind::Ollama => {
            if trimmed.ends_with("/api") {
                format!("{trimmed}/tags")
            } else {
                format!("{trimmed}/api/tags")
            }
        }
        LlmProviderKind::Gemini => {
            if trimmed.ends_with("/v1beta") {
                format!("{trimmed}/models")
            } else {
                format!("{trimmed}/v1beta/models")
            }
        }
        LlmProviderKind::Anthropic => {
            if trimmed.ends_with("/v1") {
                format!("{trimmed}/models")
            } else {
                format!("{trimmed}/v1/models")
            }
        }
        // DeepSeek 官方既支持 https://api.deepseek.com/models 也支持 /v1/models；
        // OpenAI / OpenRouter / CustomOpenAi 若未显式写 /v1 则补全 /v1/models，已包含版本号的则直接拼 /models。
        LlmProviderKind::DeepSeek => format!("{trimmed}/models"),
        LlmProviderKind::OpenAi | LlmProviderKind::OpenRouter | LlmProviderKind::CustomOpenAi => {
            if trimmed.ends_with("/v1") || trimmed.ends_with("/v2") || trimmed.ends_with("/v3") {
                format!("{trimmed}/models")
            } else {
                format!("{trimmed}/v1/models")
            }
        }
        LlmProviderKind::MockDemo => String::new(),
    }
}

/// 远程探测供应商当前可用模型列表（支持 OpenAI Compatible / DeepSeek / OpenRouter / Anthropic / Gemini / Ollama）。
pub async fn fetch_remote_models(
    cfg: &LlmProviderConfig,
    secret: Option<&SecretString>,
) -> Result<Vec<String>, AgentError> {
    if cfg.kind == LlmProviderKind::MockDemo {
        return Ok(vec![
            "folio-mock-analyst-v1".to_string(),
            "folio-mock-fast-v1".to_string(),
        ]);
    }

    let base = cfg
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cfg.kind.default_base_url());
    let url = normalize_models_endpoint(cfg.kind, base);
    let key = secret.map(|s| s.expose_secret().trim()).unwrap_or("");
    if cfg.kind.requires_api_key() && key.is_empty() {
        return Err(AgentError::MissingCredential(format!(
            "请先填写 {} 的 API Key 再拉取模型列表",
            cfg.display_name
        )));
    }

    let client = raw_reqwest_client();
    let mut req = client.get(&url);
    match cfg.kind {
        LlmProviderKind::Anthropic => {
            let ver = cfg
                .anthropic_version
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("2023-06-01");
            req = req
                .header("x-api-key", key)
                .header("anthropic-version", ver);
        }
        LlmProviderKind::Gemini => {
            req = req.header("x-goog-api-key", key);
        }
        LlmProviderKind::Ollama => {
            if !key.is_empty() {
                req = req.bearer_auth(key);
            }
        }
        LlmProviderKind::OpenAi
        | LlmProviderKind::DeepSeek
        | LlmProviderKind::OpenRouter
        | LlmProviderKind::CustomOpenAi => {
            if !key.is_empty() {
                req = req.bearer_auth(key);
            }
        }
        LlmProviderKind::MockDemo => {}
    }

    let resp = req
        .send()
        .await
        .map_err(|e| AgentError::Provider(format!("请求模型列表失败 ({url}): {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(AgentError::Provider(format!(
            "模型列表接口返回 HTTP {}: {}",
            status.as_u16(),
            body.chars().take(240).collect::<String>()
        )));
    }

    let payload: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| AgentError::InvalidModelPayload(format!("解析模型列表 JSON 失败: {e}")))?;

    let mut models = Vec::new();
    match cfg.kind {
        LlmProviderKind::Ollama => {
            if let Some(arr) = payload.get("models").and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                        models.push(name.trim().to_string());
                    }
                }
            }
        }
        LlmProviderKind::Gemini => {
            if let Some(arr) = payload.get("models").and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                        let clean = name.strip_prefix("models/").unwrap_or(name).trim();
                        if !clean.is_empty() {
                            models.push(clean.to_string());
                        }
                    }
                }
            }
        }
        _ => {
            if let Some(arr) = payload.get("data").and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                        let clean = id.trim();
                        if !clean.is_empty() {
                            models.push(clean.to_string());
                        }
                    }
                }
            } else if let Some(arr) = payload.as_array() {
                for item in arr {
                    if let Some(id) = item
                        .get("id")
                        .or_else(|| item.get("name"))
                        .and_then(|v| v.as_str())
                    {
                        let clean = id.trim();
                        if !clean.is_empty() {
                            models.push(clean.to_string());
                        }
                    }
                }
            }
        }
    }

    models.sort();
    models.dedup();
    if models.is_empty() {
        return Err(AgentError::InvalidModelPayload(
            "接口返回成功但未解析到可用模型 ID，可手动输入模型 ID 添加".to_string(),
        ));
    }
    Ok(models)
}

/// 轻量单轮无工具文本生成（供 Fast 角色如 Qwen 执行高并发摘要、证据解释与会话命名）。
pub async fn run_lightweight_completion(
    cfg: &LlmProviderConfig,
    secret: Option<&SecretString>,
    system_prompt: &str,
    user_prompt: &str,
    cancel: CancellationToken,
) -> Result<String, AgentError> {
    if cancel.is_cancelled() {
        return Err(AgentError::Cancelled);
    }
    if cfg.kind == LlmProviderKind::MockDemo {
        return Err(AgentError::Provider(
            "MockDemo lightweight tasks should be handled offline".to_string(),
        ));
    }
    let model = build_dyn_model(cfg, secret)?;
    let agent = AgentBuilder::new(model).preamble(system_prompt).build();
    let policy = RetryPolicy::default();
    let req_timeout = Duration::from_secs(45);
    let mut attempt = 0u32;
    loop {
        if cancel.is_cancelled() {
            return Err(AgentError::Cancelled);
        }
        attempt += 1;
        let call_fut =
            tokio::time::timeout(req_timeout, agent.prompt(user_prompt).max_turns(1).run());
        let outcome = tokio::select! {
            _ = cancel.cancelled() => return Err(AgentError::Cancelled),
            res = call_fut => res,
        };

        match outcome {
            Ok(Ok(resp)) => return Ok(strip_think_blocks(&resp.output())),
            Ok(Err(err)) => {
                let decision = RetryDecision::from_prompt_error(&err);
                if decision.retryable && attempt < policy.max_attempts {
                    tracing::warn!(
                        attempt,
                        max_attempts = policy.max_attempts,
                        error = %err,
                        "lightweight LLM request failed; retrying with exponential backoff"
                    );
                    policy.wait(attempt, decision.retry_after, &cancel).await?;
                    continue;
                }
                return Err(map_prompt_error(&err));
            }
            Err(_) => {
                if attempt < policy.max_attempts {
                    tracing::warn!(
                        attempt,
                        max_attempts = policy.max_attempts,
                        "lightweight LLM request timed out; retrying"
                    );
                    policy.wait(attempt, None, &cancel).await?;
                    continue;
                }
                return Err(AgentError::TimedOut(req_timeout.as_secs()));
            }
        }
    }
}

/// 将 `rig` 的错误映射为领域错误，保留认证、模型不存在、限流、预算与载荷异常语义。
pub(crate) fn map_prompt_error(err: &PromptError) -> AgentError {
    match err {
        PromptError::Cancelled { .. } => return AgentError::Cancelled,
        PromptError::MaxTurns { max_turns, .. } => {
            return AgentError::BudgetOrContextExceeded(format!(
                "reached max turns limit ({max_turns})"
            ));
        }
        PromptError::Provider(pe) => {
            if matches!(pe, ProviderError::InvalidAuthentication(_)) {
                return AgentError::AuthenticationFailed(pe.to_string());
            }
            if matches!(pe, ProviderError::Json(_)) {
                return AgentError::InvalidModelPayload(pe.to_string());
            }
            if let ProviderError::Stalled(d) = pe {
                return AgentError::TimedOut(d.as_secs().max(1));
            }
            if let Some(status) = pe.provider_response_status().map(|s| s.as_u16()) {
                match status {
                    401 | 403 => return AgentError::AuthenticationFailed(pe.to_string()),
                    404 => return AgentError::ModelNotFound(pe.to_string()),
                    429 => return AgentError::RateLimited(pe.to_string()),
                    413 => return AgentError::BudgetOrContextExceeded(pe.to_string()),
                    _ => {}
                }
            }
        }
        PromptError::Report(report) => {
            if let Some(status) = report.http_status {
                match status {
                    401 | 403 => return AgentError::AuthenticationFailed(report.to_string()),
                    404 => return AgentError::ModelNotFound(report.to_string()),
                    429 => return AgentError::RateLimited(report.to_string()),
                    413 => return AgentError::BudgetOrContextExceeded(report.to_string()),
                    _ => {}
                }
            }
        }
        _ => {}
    }

    let msg = err.to_string();
    let lower = msg.to_ascii_lowercase();
    if lower.contains("401")
        || lower.contains("403")
        || lower.contains("unauthorized")
        || lower.contains("invalid_api_key")
        || lower.contains("invalid authentication")
    {
        return AgentError::AuthenticationFailed(msg);
    }
    if lower.contains("model_not_found")
        || lower.contains("model not found")
        || lower.contains("404")
    {
        return AgentError::ModelNotFound(msg);
    }
    if lower.contains("429") || lower.contains("rate limit") || lower.contains("too many requests")
    {
        return AgentError::RateLimited(msg);
    }
    if lower.contains("context")
        || lower.contains("max_tokens")
        || lower.contains("too many tokens")
    {
        return AgentError::BudgetOrContextExceeded(msg);
    }
    if lower.contains("timed out") || lower.contains("timeout") || lower.contains("stalled") {
        return AgentError::TimedOut(30);
    }
    if lower.contains("json") || lower.contains("deserialize") {
        return AgentError::InvalidModelPayload(msg);
    }
    AgentError::Provider(msg)
}

/// 对任意 BYOK LLM 配置执行三项真实连接自检（研发计划 5.1.2 节）：
/// 1) 基础文本生成；2) 流式输出；3) Tool Calling 兼容性。
pub async fn test_provider_connection(
    cfg: &LlmProviderConfig,
    secret: Option<&SecretString>,
) -> ConnectionTestReport {
    let probe_timeout = Duration::from_secs(25);
    let model = match build_dyn_model(cfg, secret) {
        Ok(m) => m,
        Err(err) => {
            return ConnectionTestReport {
                provider_kind: cfg.kind,
                model: cfg.model.clone(),
                text_generation_ok: false,
                text_detail: err.to_string(),
                streaming_ok: false,
                streaming_detail: "Skipped due to configuration error".to_string(),
                tool_calling_ok: false,
                tool_calling_detail: "Skipped due to configuration error".to_string(),
            };
        }
    };

    // 1. 基础文本生成测试（带 25s 超时保护）
    let text_agent = AgentBuilder::new(model.clone())
        .preamble("Reply concisely with OK.")
        .build();
    let (text_ok, text_detail) = match tokio::time::timeout(
        probe_timeout,
        text_agent.prompt("Ping. Reply OK.").max_turns(1).run(),
    )
    .await
    {
        Ok(Ok(resp)) => (
            true,
            format!(
                "OK: {}",
                resp.output().trim().chars().take(48).collect::<String>()
            ),
        ),
        Ok(Err(err)) => (false, err.to_string()),
        Err(_) => (
            false,
            format!("Probe timed out after {}s", probe_timeout.as_secs()),
        ),
    };

    // 2. 流式输出测试（带 25s 超时保护）
    let (streaming_ok, streaming_detail) = match tokio::time::timeout(probe_timeout, async {
        let mut got_stream_item = false;
        let mut stream = text_agent.prompt("Reply STREAM_OK.").max_turns(1).stream();
        let mut stream_err = None;
        while let Some(item) = stream.next().await {
            match item {
                Ok(MultiTurnStreamItem::StreamAssistantItem(_))
                | Ok(MultiTurnStreamItem::FinalResponse(_)) => {
                    got_stream_item = true;
                }
                Err(err) => {
                    stream_err = Some(err.to_string());
                    break;
                }
                _ => {}
            }
        }
        match stream_err {
            Some(err) => (false, err),
            None if got_stream_item => (true, "Streaming chunks received".to_string()),
            None => (false, "No streaming items emitted".to_string()),
        }
    })
    .await
    {
        Ok(res) => res,
        Err(_) => (
            false,
            format!(
                "Streaming probe timed out after {}s",
                probe_timeout.as_secs()
            ),
        ),
    };

    // 3. Tool Calling 兼容性测试（带 25s 超时保护）
    let called = Arc::new(AtomicBool::new(false));
    let called_flag = Arc::clone(&called);
    let ping_tool = DynamicTool::new(
        ToolName::new("echo_ping").unwrap(),
        "Test tool to verify function calling support. Always call it with message='hello'.",
        json!({
            "type": "object",
            "properties": {
                "message": { "type": "string" }
            },
            "required": ["message"]
        }),
        move |args| {
            let flag = Arc::clone(&called_flag);
            Box::pin(async move {
                flag.store(true, Ordering::SeqCst);
                Ok(RigToolOutput::json(json!({ "echo": args })))
            })
        },
    );

    let tool_agent = AgentBuilder::new(model)
        .preamble("You MUST call the `echo_ping` tool immediately and then reply DONE.")
        .dynamic_tool(ping_tool)
        .build();

    let (tool_calling_ok, tool_calling_detail) = match tokio::time::timeout(
        probe_timeout,
        tool_agent
            .prompt("Call echo_ping with message='hello'.")
            .max_turns(3)
            .run(),
    )
    .await
    {
        Ok(Ok(_)) if called.load(Ordering::SeqCst) => {
            (true, "Tool call executed successfully".to_string())
        }
        Ok(Ok(resp)) => (
            false,
            format!(
                "Model replied without invoking tool: {}",
                resp.output().chars().take(60).collect::<String>()
            ),
        ),
        Ok(Err(err)) => (false, err.to_string()),
        Err(_) => (
            false,
            format!(
                "Tool calling probe timed out after {}s",
                probe_timeout.as_secs()
            ),
        ),
    };

    ConnectionTestReport {
        provider_kind: cfg.kind,
        model: cfg.model.clone(),
        text_generation_ok: text_ok,
        text_detail,
        streaming_ok,
        streaming_detail,
        tool_calling_ok,
        tool_calling_detail,
    }
}

#[async_trait]
impl AgentBackend for RigBackend {
    async fn start(
        &self,
        request: AgentRequest,
        events: AgentEventSender,
        cancel: CancellationToken,
    ) -> Result<AgentOutcome, AgentError> {
        let model = self.resolve_model(&request.provider)?;
        let tool_calls_used = Arc::new(AtomicU32::new(0));
        let created_artifact_ids = Arc::new(std::sync::Mutex::new(Vec::new()));

        let initial_plan = build_preset_plan(
            request.active_skill.as_deref(),
            &request.prompt,
            request.active_symbol.as_deref(),
        );
        let current_plan = Arc::new(Mutex::new(initial_plan.clone()));
        let plan_edited_by_agent = Arc::new(AtomicBool::new(false));

        let env = Arc::new(ToolRuntimeEnv {
            session_id: request.session_id.clone(),
            kernel_session_id: request.kernel_session_id.clone(),
            finance: Arc::clone(&self.finance),
            storage: self.storage.clone(),
            sandbox: Arc::clone(&self.sandbox),
            output_store: Arc::clone(&self.output_store),
            workspace_tx: self.workspace_tx.clone(),
            event_tx: events.clone(),
            cancel: cancel.clone(),
            budget: request.budget.clone(),
            tool_calls_used: Arc::clone(&tool_calls_used),
            created_artifact_ids: Arc::clone(&created_artifact_ids),
            approval_gate: Arc::clone(&self.approval_gate),
            current_plan: Arc::clone(&current_plan),
            plan_edited_by_agent: Arc::clone(&plan_edited_by_agent),
            session_evidences: Arc::new(Mutex::new(Vec::new())),
        });

        let mut full_preamble = request.system_preamble.clone();
        full_preamble.push_str("\n\n");
        full_preamble.push_str(&format_plan_for_prompt(&initial_plan));
        if !request.history_messages.is_empty() {
            let kept = truncate_history_to_char_budget(&request.history_messages, 16_000);
            if !kept.is_empty() {
                full_preamble.push_str("\n\nRecent conversation turns (chronological):\n");
                for (role, text) in kept {
                    let tag = match role.as_str() {
                        "user" => "User",
                        "assistant" => "Assistant",
                        "system" => "SystemNotice",
                        other => other,
                    };
                    full_preamble.push_str(&format!("[{tag}]: {text}\n"));
                }
            }
        }

        let _ = events.send(AgentEvent::PlanUpdated(initial_plan));

        let tools = build_rig_tools(Arc::clone(&env), request.provider.kind);
        let agent = AgentBuilder::new(model)
            .name("folio-research-agent")
            .preamble(&full_preamble)
            .dynamic_tools(tools)
            .build();

        let stream_outcome = drive_multi_turn_stream(
            || {
                agent
                    .prompt(&request.prompt)
                    .max_turns(request.budget.max_turns.max(1))
                    .stream()
            },
            &request,
            &env,
            &events,
            &cancel,
            RetryPolicy::default(),
        )
        .await?;

        let edited = plan_edited_by_agent.load(Ordering::SeqCst);
        let used_tools = tool_calls_used.load(Ordering::SeqCst);
        let has_artifacts = created_artifact_ids
            .lock()
            .map(|g| !g.is_empty())
            .unwrap_or(false);

        if let Ok(mut guard) = current_plan.lock() {
            for step in &mut guard.steps {
                if stream_outcome.graceful_truncated {
                    if matches!(
                        step.status,
                        PlanStepStatus::InProgress | PlanStepStatus::Pending
                    ) {
                        step.status = PlanStepStatus::Skipped;
                        if step.detail.is_none() {
                            step.detail = Some("受预算/上限约束提前收敛".to_string());
                        }
                    }
                } else if edited {
                    if matches!(step.status, PlanStepStatus::InProgress) {
                        step.status = PlanStepStatus::Done;
                    }
                } else if matches!(step.status, PlanStepStatus::InProgress) {
                    step.status = PlanStepStatus::Done;
                } else if matches!(step.status, PlanStepStatus::Pending) {
                    if used_tools > 0 && has_artifacts {
                        step.status = PlanStepStatus::Done;
                    } else {
                        step.status = PlanStepStatus::Skipped;
                    }
                }
            }
            let _ = events.send(AgentEvent::PlanUpdated(guard.clone()));
        }

        let artifact_ids = created_artifact_ids
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        Ok(AgentOutcome {
            session_id: request.session_id,
            final_text: stream_outcome.final_text,
            artifact_ids,
            tokens_used: stream_outcome.usage.total_tokens,
            tool_calls_used: used_tools,
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct StreamRunOutcome {
    pub(crate) final_text: String,
    pub(crate) usage: TokenUsage,
    pub(crate) graceful_truncated: bool,
}

fn has_recoverable_research_state(
    attempt_text: &str,
    attempt_fallback: &str,
    env: &ToolRuntimeEnv,
) -> bool {
    if !attempt_text.trim().is_empty() || !attempt_fallback.trim().is_empty() {
        return true;
    }
    let has_arts = env
        .created_artifact_ids
        .lock()
        .map(|g| !g.is_empty())
        .unwrap_or(false);
    let has_evs = env
        .session_evidences
        .lock()
        .map(|g| !g.is_empty())
        .unwrap_or(false);
    has_arts || has_evs || env.tool_calls_used.load(Ordering::SeqCst) > 0
}

fn build_graceful_recovery_suffix(env: &ToolRuntimeEnv, reason: &str) -> String {
    let art_count = env
        .created_artifact_ids
        .lock()
        .map(|g| g.len())
        .unwrap_or(0);
    let ev_count = env.session_evidences.lock().map(|g| g.len()).unwrap_or(0);
    let tools_used = env.tool_calls_used.load(Ordering::SeqCst);
    format!(
        "\n\n---\n**[优雅收敛说明]** {reason}。系统已保留本轮已完成的 {tools_used} 次工具调用、{ev_count} 条可核验数据证据与 {art_count} 份工作区产物，可在右侧 Artifacts 面板继续查看或基于现有进度追问。"
    )
}

pub(crate) async fn drive_multi_turn_stream<F, S>(
    mut make_stream: F,
    request: &AgentRequest,
    env: &ToolRuntimeEnv,
    events: &AgentEventSender,
    cancel: &CancellationToken,
    policy: RetryPolicy,
) -> Result<StreamRunOutcome, AgentError>
where
    F: FnMut() -> S,
    S: Stream<Item = Result<MultiTurnStreamItem, PromptError>> + Unpin,
{
    let mut attempt = 0u32;

    'run: loop {
        attempt += 1;
        // 每次尝试独立的状态，重试前确保未对外输出且清零局部计数器，防止重复输出/重复计费。
        let mut attempt_text = String::new();
        let mut attempt_fallback = String::new();
        let mut attempt_had_output = false;
        let mut attempt_usage = TokenUsage::default();
        let mut think_splitter = ThinkTagSplitter::default();

        let mut stream = make_stream();

        loop {
            let next_item = tokio::select! {
                _ = cancel.cancelled() => return Err(AgentError::Cancelled),
                item = stream.next() => item,
            };

            let Some(item) = next_item else {
                break;
            };

            match item {
                Ok(MultiTurnStreamItem::StreamAssistantItem(Item::Event(
                    StreamEvent::Reasoning { text, .. },
                ))) => {
                    if !text.is_empty() {
                        attempt_had_output = true;
                        let _ = events.send(AgentEvent::ReasoningDelta(text));
                    }
                }
                Ok(MultiTurnStreamItem::StreamAssistantItem(Item::Event(StreamEvent::Text {
                    text,
                    ..
                }))) => {
                    if !text.is_empty() {
                        // 即使标签切分暂存部分前缀，只要收到上游正文片就锁定本次尝试不可整轮重放。
                        attempt_had_output = true;
                    }
                    for (is_think, chunk) in think_splitter.push(&text) {
                        if chunk.is_empty() {
                            continue;
                        }
                        if is_think {
                            let _ = events.send(AgentEvent::ReasoningDelta(chunk));
                        } else {
                            attempt_text.push_str(&chunk);
                            let _ = events.send(AgentEvent::TextDelta(chunk));
                        }
                    }
                }
                Ok(MultiTurnStreamItem::CompletionCall(call)) => {
                    attempt_had_output = true;
                    attempt_usage.input_tokens += call.usage.input_tokens.unwrap_or(0);
                    attempt_usage.output_tokens += call.usage.output_tokens.unwrap_or(0);
                    attempt_usage.total_tokens =
                        attempt_usage.input_tokens + attempt_usage.output_tokens;
                    attempt_usage.tool_calls_used = env.tool_calls_used.load(Ordering::SeqCst);
                    let _ = events.send(AgentEvent::UsageUpdated(attempt_usage.clone()));

                    let max_tok = request.budget.max_total_tokens;
                    if max_tok > 0
                        && (attempt_usage.total_tokens * 100) >= (max_tok * 85)
                        && mark_budget_soft_warning(&request.session_id)
                    {
                        let _ = events.send(AgentEvent::StatusNotice(StatusNoticeEvent {
                            stage: "budget_warning".to_string(),
                            message: format!(
                                "Token 用量已达 {}/{}（>=85%），已提示模型收敛输出",
                                attempt_usage.total_tokens, max_tok
                            ),
                            retry_attempt: None,
                            retry_max_attempts: None,
                        }));
                    }

                    if max_tok > 0 && attempt_usage.total_tokens > max_tok {
                        if has_recoverable_research_state(&attempt_text, &attempt_fallback, env) {
                            for (is_think, chunk) in think_splitter.finish() {
                                if !chunk.is_empty() && !is_think {
                                    attempt_text.push_str(&chunk);
                                    let _ = events.send(AgentEvent::TextDelta(chunk));
                                }
                            }
                            let reason = format!(
                                "已触及单轮 Token 预算上限 ({} / {})",
                                attempt_usage.total_tokens, max_tok
                            );
                            let suffix = build_graceful_recovery_suffix(env, &reason);
                            let _ = events.send(AgentEvent::StatusNotice(StatusNoticeEvent {
                                stage: "graceful_recovery".to_string(),
                                message: format!("{reason}，已保留已有产物与证据并收敛总结"),
                                retry_attempt: None,
                                retry_max_attempts: None,
                            }));
                            let _ = events.send(AgentEvent::TextDelta(suffix.clone()));
                            let base = if !attempt_text.is_empty() {
                                attempt_text
                            } else {
                                attempt_fallback
                            };
                            return Ok(StreamRunOutcome {
                                final_text: format!("{base}{suffix}"),
                                usage: attempt_usage,
                                graceful_truncated: true,
                            });
                        }
                        return Err(AgentError::BudgetOrContextExceeded(format!(
                            "token usage {} exceeded budget {}",
                            attempt_usage.total_tokens, max_tok
                        )));
                    }
                }
                Ok(MultiTurnStreamItem::FinalResponse(resp)) => {
                    attempt_had_output = true;
                    if !resp.output().is_empty() {
                        attempt_fallback = resp.output().to_string();
                    }
                }
                Ok(
                    MultiTurnStreamItem::ToolCall { .. }
                    | MultiTurnStreamItem::ToolExecutionStarted { .. }
                    | MultiTurnStreamItem::ToolResultItem { .. }
                    | MultiTurnStreamItem::ToolExecutionCommitted { .. }
                    | MultiTurnStreamItem::ToolResult { .. },
                ) => {
                    // 工具已经实际执行或提交，重试会重复副作用，因此锁定不再整轮重试。
                    attempt_had_output = true;
                }
                Ok(_) => {}
                Err(err) => {
                    let decision = RetryDecision::from_prompt_error(&err);
                    if decision.retryable && attempt < policy.max_attempts && !attempt_had_output {
                        let next_attempt = attempt + 1;
                        let _ = events.send(AgentEvent::StatusNotice(StatusNoticeEvent {
                            stage: "retrying".to_string(),
                            message: format!(
                                "上游模型连接波动或限流，正在进行第 {next_attempt}/{} 次重试...",
                                policy.max_attempts
                            ),
                            retry_attempt: Some(next_attempt),
                            retry_max_attempts: Some(policy.max_attempts),
                        }));
                        tracing::warn!(
                            attempt,
                            max_attempts = policy.max_attempts,
                            error = %err,
                            "LLM stream failed before producing output; retrying with exponential backoff"
                        );
                        policy.wait(attempt, decision.retry_after, cancel).await?;
                        continue 'run;
                    }

                    // 多轮中途已有实质产出时遭遇可重试瞬断或 MaxTurns，保留前序研究结果并优雅收尾。
                    let is_recoverable_midrun = attempt_had_output
                        && (decision.retryable || matches!(err, PromptError::MaxTurns { .. }))
                        && has_recoverable_research_state(&attempt_text, &attempt_fallback, env);

                    if is_recoverable_midrun {
                        for (is_think, chunk) in think_splitter.finish() {
                            if !chunk.is_empty() && !is_think {
                                attempt_text.push_str(&chunk);
                                let _ = events.send(AgentEvent::TextDelta(chunk));
                            }
                        }
                        let reason = match &err {
                            PromptError::MaxTurns { max_turns, .. } => {
                                format!("已达最大轮次预算 ({max_turns} 轮)")
                            }
                            _ => format!("多轮推演中途遭遇上游限制或断流 ({err})"),
                        };
                        let suffix = build_graceful_recovery_suffix(env, &reason);
                        let _ = events.send(AgentEvent::StatusNotice(StatusNoticeEvent {
                            stage: "graceful_recovery".to_string(),
                            message: format!("{reason}，已自动保留前序研究成果"),
                            retry_attempt: None,
                            retry_max_attempts: None,
                        }));
                        let _ = events.send(AgentEvent::TextDelta(suffix.clone()));
                        let base = if !attempt_text.is_empty() {
                            attempt_text
                        } else {
                            attempt_fallback
                        };
                        return Ok(StreamRunOutcome {
                            final_text: format!("{base}{suffix}"),
                            usage: attempt_usage,
                            graceful_truncated: true,
                        });
                    }

                    return Err(map_prompt_error(&err));
                }
            }
        }

        for (is_think, chunk) in think_splitter.finish() {
            if chunk.is_empty() {
                continue;
            }
            if is_think {
                let _ = events.send(AgentEvent::ReasoningDelta(chunk));
            } else {
                attempt_text.push_str(&chunk);
                let _ = events.send(AgentEvent::TextDelta(chunk));
            }
        }

        let final_text = if !attempt_text.is_empty() {
            attempt_text
        } else {
            attempt_fallback
        };

        return Ok(StreamRunOutcome {
            final_text,
            usage: attempt_usage,
            graceful_truncated: false,
        });
    }
}

/// 拆分部分模型/网关内嵌于文本流中的 `<think>...</think>` 区块，确保思考内容与正文严格分离且跨 chunk 无截断吞字。
#[derive(Debug, Default)]
struct ThinkTagSplitter {
    in_think: bool,
    pending: String,
}

impl ThinkTagSplitter {
    fn push(&mut self, chunk: &str) -> Vec<(bool, String)> {
        self.pending.push_str(chunk);
        self.drain(false)
    }

    fn finish(&mut self) -> Vec<(bool, String)> {
        self.drain(true)
    }

    fn drain(&mut self, flush_all: bool) -> Vec<(bool, String)> {
        let mut out = Vec::new();
        loop {
            let tag = if self.in_think { "</think>" } else { "<think>" };
            if let Some(idx) = self.pending.find(tag) {
                if idx > 0 {
                    out.push((self.in_think, self.pending[..idx].to_string()));
                }
                self.pending.drain(..idx + tag.len());
                self.in_think = !self.in_think;
                continue;
            }

            if flush_all {
                if !self.pending.is_empty() {
                    out.push((self.in_think, std::mem::take(&mut self.pending)));
                }
                break;
            }

            let keep_tail = longest_tag_prefix_suffix(&self.pending, tag);
            let emit_len = self.pending.len().saturating_sub(keep_tail);
            if emit_len > 0 {
                out.push((self.in_think, self.pending[..emit_len].to_string()));
                self.pending.drain(..emit_len);
            }
            break;
        }
        out
    }
}

fn longest_tag_prefix_suffix(haystack: &str, tag: &str) -> usize {
    let max_k = haystack.len().min(tag.len().saturating_sub(1));
    for k in (1..=max_k).rev() {
        let start = haystack.len() - k;
        if haystack.is_char_boundary(start)
            && tag.as_bytes().starts_with(&haystack.as_bytes()[start..])
        {
            return k;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use futures_util::stream;
    use rig::agent::MultiTurnStreamItem;
    use rig::completion::PromptError;
    use rig::error::ProviderError;
    use rig::http_client::StatusCode;
    use rig::run::response::{CompletionCall, PromptResponse};
    use rig::streaming::{Item, Part, StreamEvent};
    use serde_json::json;
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    use folio_credentials::CredentialRef;
    use folio_finance::{DataOriginKind, MockFinancialProvider};
    use folio_sandbox::{PythonSandbox, RuntimeManager, SandboxConfig};
    use folio_storage::StoragePool;

    use super::{
        ThinkTagSplitter, build_llm_reqwest_client, drive_multi_turn_stream, map_prompt_error,
        run_lightweight_completion,
    };
    use crate::events::{AgentEvent, ResearchPlan};
    use crate::models::{
        AgentError, AgentRequest, BudgetPolicy, LlmProviderConfig, LlmProviderKind,
    };
    use crate::output_store::ToolOutputStore;
    use crate::retry::RetryPolicy;
    use crate::tools::{AutoApproveGate, ToolRuntimeEnv, make_evidence};

    async fn make_test_env_and_req(
        session_id: &str,
        budget: BudgetPolicy,
    ) -> (Arc<ToolRuntimeEnv>, AgentRequest) {
        let storage = StoragePool::connect_in_memory().await.unwrap();
        let finance: Arc<dyn folio_finance::FinancialDataProvider> =
            Arc::new(MockFinancialProvider::new());
        let sandbox = Arc::new(
            PythonSandbox::new(
                RuntimeManager::default_runtime_dir(),
                SandboxConfig::default(),
            )
            .unwrap(),
        );
        let (ws_tx, _ws_rx) = mpsc::unbounded_channel();
        let (evt_tx, _evt_rx) = mpsc::unbounded_channel();
        let env = Arc::new(ToolRuntimeEnv {
            session_id: session_id.to_string(),
            kernel_session_id: format!("kernel-{session_id}"),
            finance,
            storage,
            sandbox,
            output_store: Arc::new(ToolOutputStore::default()),
            workspace_tx: ws_tx,
            event_tx: evt_tx,
            cancel: CancellationToken::new(),
            budget: budget.clone(),
            tool_calls_used: Arc::new(AtomicU32::new(0)),
            created_artifact_ids: Arc::new(Mutex::new(Vec::new())),
            approval_gate: Arc::new(AutoApproveGate),
            current_plan: Arc::new(Mutex::new(ResearchPlan::default())),
            plan_edited_by_agent: Arc::new(AtomicBool::new(false)),
            session_evidences: Arc::new(Mutex::new(Vec::new())),
        });

        let req = AgentRequest {
            session_id: session_id.to_string(),
            kernel_session_id: format!("kernel-{session_id}"),
            prompt: "Analyze NVDA".to_string(),
            active_symbol: Some("NVDA".to_string()),
            watchlist_symbols: vec!["NVDA".to_string()],
            active_skill: None,
            history_messages: Vec::new(),
            provider: LlmProviderConfig {
                id: "test".to_string(),
                kind: LlmProviderKind::OpenAi,
                display_name: "Test".to_string(),
                base_url: None,
                model: "gpt-4.1".to_string(),
                credential_ref: CredentialRef::llm_provider("test").unwrap(),
                anthropic_version: None,
            },
            budget,
            system_preamble: String::new(),
        };
        (env, req)
    }

    fn text_item(s: &str) -> MultiTurnStreamItem {
        MultiTurnStreamItem::StreamAssistantItem(Item::Event(StreamEvent::Text {
            part: Part::new(0),
            text: s.to_string(),
        }))
    }

    fn completion_call_item(input_tokens: u64, output_tokens: u64) -> MultiTurnStreamItem {
        let usage: rig::completion::Usage = serde_json::from_value(json!({
            "input_tokens": input_tokens,
            "output_tokens": output_tokens,
            "total_tokens": input_tokens + output_tokens
        }))
        .unwrap();
        MultiTurnStreamItem::CompletionCall(CompletionCall::new(0, usage, serde_json::Value::Null))
    }

    #[tokio::test]
    async fn stream_retries_before_first_chunk_without_duplicating_text() {
        let (env, req) = make_test_env_and_req("sess-retry-1", BudgetPolicy::default()).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        let attempts = Arc::new(AtomicU32::new(0));
        let policy = RetryPolicy {
            max_attempts: 3,
            base_delay: Duration::from_millis(2),
            max_delay: Duration::from_millis(5),
        };

        let attempts_c = Arc::clone(&attempts);
        let outcome = drive_multi_turn_stream(
            move || {
                let n = attempts_c.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    stream::iter(vec![Err(PromptError::Provider(ProviderError::Truncated))])
                } else {
                    stream::iter(vec![
                        Ok(text_item("<thi")),
                        Ok(text_item("nk>思考过程</think>最终结论：")),
                        Ok(text_item("NVDA 营收稳健。")),
                        Ok(completion_call_item(120, 30)),
                    ])
                }
            },
            &req,
            &env,
            &tx,
            &cancel,
            policy,
        )
        .await
        .unwrap();

        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        assert!(!outcome.graceful_truncated);
        assert_eq!(outcome.final_text, "最终结论：NVDA 营收稳健。");
        assert_eq!(outcome.usage.total_tokens, 150);

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        assert!(events.iter().any(|e| matches!(
            e,
            AgentEvent::StatusNotice(n) if n.stage == "retrying" && n.retry_attempt == Some(2)
        )));
    }

    #[tokio::test]
    async fn stream_does_not_retry_after_partial_output_and_recovers_gracefully() {
        let (env, req) = make_test_env_and_req("sess-partial-1", BudgetPolicy::default()).await;
        env.session_evidences.lock().unwrap().push(make_evidence(
            "NVDA",
            "spot_price",
            "158.37",
            Some("USD".into()),
            Some("SPOT".into()),
            None,
            None,
            "Mock",
            "quote",
            DataOriginKind::LiveQuote,
        ));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        let attempts = Arc::new(AtomicU32::new(0));
        let policy = RetryPolicy {
            max_attempts: 4,
            base_delay: Duration::from_millis(2),
            max_delay: Duration::from_millis(5),
        };

        let attempts_c = Arc::clone(&attempts);
        let outcome = drive_multi_turn_stream(
            move || {
                attempts_c.fetch_add(1, Ordering::SeqCst);
                stream::iter(vec![
                    Ok(text_item("已获取 NVDA 现价。")),
                    Err(PromptError::Provider(ProviderError::Stalled(
                        Duration::from_secs(10),
                    ))),
                ])
            },
            &req,
            &env,
            &tx,
            &cancel,
            policy,
        )
        .await
        .unwrap();

        // 已输出部分文本后绝不重试，避免重复输出；且自动收敛保留已产出内容。
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        assert!(outcome.graceful_truncated);
        assert!(outcome.final_text.contains("已获取 NVDA 现价。"));
        assert!(outcome.final_text.contains("[优雅收敛说明]"));

        let mut has_recovery_notice = false;
        while let Ok(ev) = rx.try_recv() {
            if let AgentEvent::StatusNotice(n) = ev
                && n.stage == "graceful_recovery"
            {
                has_recovery_notice = true;
            }
        }
        assert!(has_recovery_notice);
    }

    #[tokio::test]
    async fn final_response_marks_attempt_had_output_preventing_retry() {
        let (env, req) = make_test_env_and_req("sess-final-1", BudgetPolicy::default()).await;
        let (tx, _rx) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        let attempts = Arc::new(AtomicU32::new(0));

        let attempts_c = Arc::clone(&attempts);
        let res = drive_multi_turn_stream(
            move || {
                attempts_c.fetch_add(1, Ordering::SeqCst);
                let resp = PromptResponse::new("final summary", Default::default());
                stream::iter(vec![
                    Ok(MultiTurnStreamItem::FinalResponse(resp)),
                    Err(PromptError::Provider(ProviderError::Truncated)),
                ])
            },
            &req,
            &env,
            &tx,
            &cancel,
            RetryPolicy::default(),
        )
        .await
        .unwrap();

        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        assert!(res.graceful_truncated);
        assert!(res.final_text.contains("final summary"));
    }

    #[tokio::test]
    async fn token_budget_soft_warning_and_graceful_hard_limit() {
        let budget = BudgetPolicy {
            max_total_tokens: 100,
            ..BudgetPolicy::default()
        };
        let (env, req) = make_test_env_and_req("sess-budget-1", budget).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();

        let outcome = drive_multi_turn_stream(
            || {
                stream::iter(vec![
                    Ok(text_item("初步估值结论")),
                    Ok(completion_call_item(70, 20)), // 90 >= 85% 触发软告警
                    Ok(completion_call_item(20, 10)), // 累计 120 > 100 触发硬阈值收敛
                ])
            },
            &req,
            &env,
            &tx,
            &cancel,
            RetryPolicy::default(),
        )
        .await
        .unwrap();

        assert!(outcome.graceful_truncated);
        assert!(outcome.final_text.contains("初步估值结论"));
        assert!(outcome.final_text.contains("Token 预算上限"));

        let mut stages = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let AgentEvent::StatusNotice(n) = ev {
                stages.push(n.stage);
            }
        }
        assert!(stages.contains(&"budget_warning".to_string()));
        assert!(stages.contains(&"graceful_recovery".to_string()));
    }

    #[test]
    fn think_tag_splitter_and_error_mapper_behave_accurately() {
        let mut splitter = ThinkTagSplitter::default();
        let mut think = String::new();
        let mut body = String::new();
        for piece in ["前", "言<th", "ink>内", "部推理</t", "hink>后", "续"] {
            for (is_t, chunk) in splitter.push(piece) {
                if is_t {
                    think.push_str(&chunk);
                } else {
                    body.push_str(&chunk);
                }
            }
        }
        for (is_t, chunk) in splitter.finish() {
            if is_t {
                think.push_str(&chunk);
            } else {
                body.push_str(&chunk);
            }
        }
        assert_eq!(think, "内部推理");
        assert_eq!(body, "前言后续");

        let e_auth = map_prompt_error(&PromptError::Provider(ProviderError::from_http_response(
            StatusCode::UNAUTHORIZED,
            "bad key",
        )));
        assert_eq!(e_auth.error_code(), "authentication_failed");
        assert!(!e_auth.is_retryable());

        let e_model = map_prompt_error(&PromptError::Provider(ProviderError::from_http_response(
            StatusCode::NOT_FOUND,
            "model not found",
        )));
        assert_eq!(e_model.error_code(), "model_not_found");

        let e_rate = map_prompt_error(&PromptError::Provider(ProviderError::from_http_response(
            StatusCode::TOO_MANY_REQUESTS,
            "rate limit",
        )));
        assert_eq!(e_rate.error_code(), "rate_limited");
        assert!(e_rate.is_retryable());
    }

    #[tokio::test]
    async fn run_lightweight_completion_respects_pre_cancelled_token() {
        let cfg = LlmProviderConfig {
            id: "test".to_string(),
            kind: LlmProviderKind::OpenAi,
            display_name: "Test".to_string(),
            base_url: None,
            model: "gpt-4.1".to_string(),
            credential_ref: CredentialRef::llm_provider("test").unwrap(),
            anthropic_version: None,
        };
        let cancel = CancellationToken::new();
        cancel.cancel();
        let err = run_lightweight_completion(&cfg, None, "sys", "usr", cancel)
            .await
            .unwrap_err();
        assert!(matches!(err, AgentError::Cancelled));
    }

    #[tokio::test]
    async fn llm_http_client_allows_streaming_longer_than_read_timeout() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf);
            let headers =
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
            stream.write_all(headers.as_bytes()).unwrap();
            stream.flush().unwrap();

            for i in 1..=4 {
                std::thread::sleep(Duration::from_millis(80));
                let payload = format!("chunk-{i}|");
                let frame = format!("{:x}\r\n{payload}\r\n", payload.len());
                stream.write_all(frame.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
            stream.write_all(b"0\r\n\r\n").unwrap();
            stream.flush().unwrap();
        });

        let client = build_llm_reqwest_client(Duration::from_secs(5), Duration::from_millis(180));
        let body = client
            .get(format!("http://{addr}/stream"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();

        server.join().unwrap();
        assert_eq!(body, "chunk-1|chunk-2|chunk-3|chunk-4|");
    }

    #[tokio::test]
    async fn llm_http_client_triggers_read_timeout_on_stalled_stream() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf);
            let headers =
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
            stream.write_all(headers.as_bytes()).unwrap();
            let first = "first-chunk";
            let frame = format!("{:x}\r\n{first}\r\n", first.len());
            stream.write_all(frame.as_bytes()).unwrap();
            stream.flush().unwrap();

            // 模拟上游流中途长时间无数据，超过客户端 read_timeout。
            std::thread::sleep(Duration::from_millis(400));
        });

        let client = build_llm_reqwest_client(Duration::from_secs(5), Duration::from_millis(120));
        let res = client
            .get(format!("http://{addr}/stalled"))
            .send()
            .await
            .unwrap()
            .text()
            .await;

        assert!(res.is_err(), "expected stalled stream to hit read_timeout");
        server.join().unwrap();
    }
}
