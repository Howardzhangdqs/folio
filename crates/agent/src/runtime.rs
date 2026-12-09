use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use folio_storage::{SessionDao, SessionRecord, SessionStatus, StoragePool, now_iso8601};

use crate::backend::AgentBackend;
use crate::context::{KernelPromptContext, build_system_preamble_with_kernel};
use crate::events::AgentEvent;
use crate::models::{AgentError, AgentOutcome, AgentRequest, BudgetPolicy, LlmProviderConfig};
use crate::skills::SkillsRegistry;

/// 统一 Agent 编排运行时：负责创建持久化会话、注入上下文与 Skill、执行超时/取消护栏、
/// 转发并持久化事件流以及更新最终状态与用量统计。
pub struct AgentRuntime {
    storage: StoragePool,
    skills: SkillsRegistry,
}

impl AgentRuntime {
    pub fn new(storage: StoragePool, skills: SkillsRegistry) -> Self {
        Self { storage, skills }
    }

    pub fn skills(&self) -> &SkillsRegistry {
        &self.skills
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn run_session(
        &self,
        backend: Arc<dyn AgentBackend>,
        prompt: String,
        active_symbol: Option<String>,
        watchlist_symbols: Vec<String>,
        active_skill: Option<String>,
        provider: LlmProviderConfig,
        budget: BudgetPolicy,
        ui_event_tx: mpsc::UnboundedSender<AgentEvent>,
        cancel: CancellationToken,
    ) -> Result<AgentOutcome, AgentError> {
        let ephemeral_kernel_id = format!("ephemeral-{}", Uuid::new_v4().simple());
        self.run_conversation_turn(
            backend,
            ephemeral_kernel_id,
            prompt,
            Vec::new(),
            None,
            active_symbol,
            watchlist_symbols,
            active_skill,
            provider,
            budget,
            ui_event_tx,
            cancel,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn run_conversation_turn(
        &self,
        backend: Arc<dyn AgentBackend>,
        kernel_session_id: String,
        prompt: String,
        history_messages: Vec<(String, String)>,
        kernel_context: Option<KernelPromptContext>,
        active_symbol: Option<String>,
        watchlist_symbols: Vec<String>,
        active_skill: Option<String>,
        provider: LlmProviderConfig,
        budget: BudgetPolicy,
        ui_event_tx: mpsc::UnboundedSender<AgentEvent>,
        cancel: CancellationToken,
    ) -> Result<AgentOutcome, AgentError> {
        let session_id = format!("sess-{}", Uuid::new_v4().simple());
        let title: String = prompt.chars().take(60).collect();
        let now = now_iso8601();

        let resolved_skill = active_skill
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.skills.auto_route(&prompt).map(|s| s.id.clone()));

        let session_dao = SessionDao::new(&self.storage);
        session_dao
            .create(&SessionRecord {
                id: session_id.clone(),
                workspace_id: Some("default".to_string()),
                title: if title.is_empty() {
                    "Research Session".to_string()
                } else {
                    title.clone()
                },
                symbol: active_symbol.clone(),
                skill_name: resolved_skill.clone(),
                provider_id: Some(provider.id.clone()),
                status: SessionStatus::Running.as_str().to_string(),
                token_budget: budget.max_total_tokens as i64,
                tool_call_budget: budget.max_tool_calls as i64,
                tokens_used: 0,
                tool_calls_used: 0,
                error_message: None,
                created_at: now.clone(),
                updated_at: now,
            })
            .await
            .map_err(|e| AgentError::Storage(e.to_string()))?;

        let skill_obj = resolved_skill.as_deref().and_then(|id| self.skills.get(id));
        let preamble = build_system_preamble_with_kernel(
            active_symbol.as_deref(),
            &watchlist_symbols,
            skill_obj,
            kernel_context.as_ref(),
        );

        let request = AgentRequest {
            session_id: session_id.clone(),
            kernel_session_id,
            prompt,
            active_symbol,
            watchlist_symbols,
            active_skill: resolved_skill,
            history_messages,
            provider,
            budget: budget.clone(),
            system_preamble: preamble,
        };

        let (backend_tx, mut backend_rx) = mpsc::unbounded_channel::<AgentEvent>();
        let started_evt = AgentEvent::RunStarted {
            session_id: session_id.clone(),
            title,
        };
        let _ = backend_tx.send(started_evt);

        // 事件转发与 SQLite 持久化协程
        let storage_for_events = self.storage.clone();
        let ui_tx_clone = ui_event_tx.clone();
        let sid_for_events = session_id.clone();
        let event_pump = tokio::spawn(async move {
            let dao = SessionDao::new(&storage_for_events);
            let mut seq: i64 = 0;
            while let Some(evt) = backend_rx.recv().await {
                seq += 1;
                if let Ok(payload) = serde_json::to_string(&evt) {
                    let _ = dao
                        .append_event(&sid_for_events, seq, evt.event_type(), &payload)
                        .await;
                }
                let _ = ui_tx_clone.send(evt);
            }
        });

        let timeout_dur = Duration::from_secs(budget.total_timeout_secs.max(5));
        let backend_fut = backend.start(request, backend_tx.clone(), cancel.clone());
        let outcome_res = tokio::select! {
            _ = cancel.cancelled() => Err(AgentError::Cancelled),
            _ = tokio::time::sleep(timeout_dur) => {
                cancel.cancel();
                Err(AgentError::TimedOut(budget.total_timeout_secs))
            }
            res = backend_fut => res,
        };

        match &outcome_res {
            Ok(outcome) => {
                let _ = backend_tx.send(AgentEvent::RunCompleted {
                    session_id: session_id.clone(),
                    final_text: outcome.final_text.clone(),
                });
                let _ = session_dao
                    .update_usage(
                        &session_id,
                        outcome.tokens_used as i64,
                        outcome.tool_calls_used as i64,
                    )
                    .await;
                let _ = session_dao
                    .update_status(&session_id, SessionStatus::Completed, None)
                    .await;
            }
            Err(AgentError::Cancelled) => {
                let _ = backend_tx.send(AgentEvent::Cancelled {
                    session_id: session_id.clone(),
                });
                let _ = session_dao
                    .update_status(
                        &session_id,
                        SessionStatus::Cancelled,
                        Some("Cancelled by user"),
                    )
                    .await;
            }
            Err(err) => {
                let msg = err.to_string();
                let _ = backend_tx.send(AgentEvent::RunFailed {
                    session_id: session_id.clone(),
                    error: msg.clone(),
                });
                let _ = session_dao
                    .update_status(&session_id, SessionStatus::Failed, Some(&msg))
                    .await;
            }
        }

        drop(backend_tx);
        let _ = event_pump.await;

        outcome_res
    }
}
