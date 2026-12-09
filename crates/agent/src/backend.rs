use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::events::AgentEvent;
use crate::models::{AgentError, AgentOutcome, AgentRequest};

pub type AgentEventSender = mpsc::UnboundedSender<AgentEvent>;

/// Agent 后端隔离抽象 Trait（研发计划 5.2.1 节），避免上层业务逻辑被单一 SDK API 绑定。
#[async_trait]
pub trait AgentBackend: Send + Sync {
    async fn start(
        &self,
        request: AgentRequest,
        events: AgentEventSender,
        cancel: CancellationToken,
    ) -> Result<AgentOutcome, AgentError>;
}
