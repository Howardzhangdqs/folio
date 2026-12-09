use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures_util::StreamExt;
use rig::DynModel;
use rig::agent::MultiTurnStreamItem;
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
use crate::events::{AgentEvent, PlanStepStatus, TokenUsage};
use crate::models::{
    AgentError, AgentOutcome, AgentRequest, ConnectionTestReport, LlmProviderConfig,
    LlmProviderKind, WorkspaceCommand,
};
use crate::output_store::ToolOutputStore;
use crate::tools::todo_tools::{build_preset_plan, format_plan_for_prompt};
use crate::tools::{ApprovalGate, AutoApproveGate, ToolRuntimeEnv, build_rig_tools};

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

fn folio_llm_http_client() -> rig::http_client::ReqwestClient {
    static CLIENT: std::sync::OnceLock<rig::http_client::ReqwestClient> =
        std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            match rig::rig_reqwest::reqwest::Client::builder()
                .user_agent("folio")
                .build()
            {
                Ok(client) => rig::http_client::ReqwestClient::from(client),
                Err(_) => rig::http_client::ReqwestClient::default(),
            }
        })
        .clone()
}

/// 对任意 BYOK LLM 配置执行三项真实连接自检（研发计划 5.1.2 节）：
/// 1) 基础文本生成；2) 流式输出；3) Tool Calling 兼容性。
pub async fn test_provider_connection(
    cfg: &LlmProviderConfig,
    secret: Option<&SecretString>,
) -> ConnectionTestReport {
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

    // 1. 基础文本生成测试
    let text_agent = AgentBuilder::new(model.clone())
        .preamble("Reply concisely with OK.")
        .build();
    let (text_ok, text_detail) = match text_agent
        .prompt("Ping. Reply OK.")
        .max_turns(1)
        .run()
        .await
    {
        Ok(resp) => (
            true,
            format!(
                "OK: {}",
                resp.output().trim().chars().take(48).collect::<String>()
            ),
        ),
        Err(err) => (false, err.to_string()),
    };

    // 2. 流式输出测试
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
    let (streaming_ok, streaming_detail) = match stream_err {
        Some(err) => (false, err),
        None if got_stream_item => (true, "Streaming chunks received".to_string()),
        None => (false, "No streaming items emitted".to_string()),
    };

    // 3. Tool Calling 兼容性测试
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

    let (tool_calling_ok, tool_calling_detail) = match tool_agent
        .prompt("Call echo_ping with message='hello'.")
        .max_turns(3)
        .run()
        .await
    {
        Ok(_) if called.load(Ordering::SeqCst) => {
            (true, "Tool call executed successfully".to_string())
        }
        Ok(resp) => (
            false,
            format!(
                "Model replied without invoking tool: {}",
                resp.output().chars().take(60).collect::<String>()
            ),
        ),
        Err(err) => (false, err.to_string()),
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

        let tools = build_rig_tools(env, request.provider.kind);
        let agent = AgentBuilder::new(model)
            .name("folio-research-agent")
            .preamble(&full_preamble)
            .dynamic_tools(tools)
            .build();

        let mut stream = agent
            .prompt(&request.prompt)
            .max_turns(request.budget.max_turns.max(1))
            .stream();

        let mut accumulated_text = String::new();
        let mut final_response_fallback = String::new();
        let mut usage = TokenUsage::default();
        let mut think_splitter = ThinkTagSplitter::default();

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
                        let _ = events.send(AgentEvent::ReasoningDelta(text));
                    }
                }
                Ok(MultiTurnStreamItem::StreamAssistantItem(Item::Event(StreamEvent::Text {
                    text,
                    ..
                }))) => {
                    for (is_think, chunk) in think_splitter.push(&text) {
                        if chunk.is_empty() {
                            continue;
                        }
                        if is_think {
                            let _ = events.send(AgentEvent::ReasoningDelta(chunk));
                        } else {
                            accumulated_text.push_str(&chunk);
                            let _ = events.send(AgentEvent::TextDelta(chunk));
                        }
                    }
                }
                Ok(MultiTurnStreamItem::CompletionCall(call)) => {
                    usage.input_tokens += call.usage.input_tokens.unwrap_or(0);
                    usage.output_tokens += call.usage.output_tokens.unwrap_or(0);
                    usage.total_tokens = usage.input_tokens + usage.output_tokens;
                    usage.tool_calls_used = tool_calls_used.load(Ordering::SeqCst);
                    let _ = events.send(AgentEvent::UsageUpdated(usage.clone()));

                    if usage.total_tokens > request.budget.max_total_tokens {
                        return Err(AgentError::BudgetOrContextExceeded(format!(
                            "token usage {} exceeded budget {}",
                            usage.total_tokens, request.budget.max_total_tokens
                        )));
                    }
                }
                Ok(MultiTurnStreamItem::FinalResponse(resp)) => {
                    if !resp.output().is_empty() {
                        final_response_fallback = resp.output().to_string();
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    let msg = err.to_string();
                    let lower = msg.to_lowercase();
                    if lower.contains("429") || lower.contains("rate limit") {
                        return Err(AgentError::RateLimited(msg));
                    }
                    if lower.contains("context") || lower.contains("token") {
                        return Err(AgentError::BudgetOrContextExceeded(msg));
                    }
                    if lower.contains("json") || lower.contains("deserialize") {
                        return Err(AgentError::InvalidModelPayload(msg));
                    }
                    return Err(AgentError::Provider(msg));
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
                accumulated_text.push_str(&chunk);
                let _ = events.send(AgentEvent::TextDelta(chunk));
            }
        }

        let final_text = if !accumulated_text.is_empty() {
            accumulated_text
        } else {
            final_response_fallback
        };

        let edited = plan_edited_by_agent.load(Ordering::SeqCst);
        if let Ok(mut guard) = current_plan.lock() {
            for step in &mut guard.steps {
                if edited {
                    if matches!(step.status, PlanStepStatus::InProgress) {
                        step.status = PlanStepStatus::Done;
                    }
                } else if matches!(
                    step.status,
                    PlanStepStatus::InProgress | PlanStepStatus::Pending
                ) {
                    step.status = PlanStepStatus::Done;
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
            final_text,
            artifact_ids,
            tokens_used: usage.total_tokens,
            tool_calls_used: tool_calls_used.load(Ordering::SeqCst),
        })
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
