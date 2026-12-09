use crate::db::{StorageError, StoragePool};
use crate::models::{
    AgentEventRecord, SessionRecord, SessionStatus, ToolAuditLogRecord, now_iso8601,
};

pub struct SessionDao<'a> {
    pool: &'a StoragePool,
}

impl<'a> SessionDao<'a> {
    pub fn new(pool: &'a StoragePool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, session: &SessionRecord) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO sessions (
                id, workspace_id, title, symbol, skill_name, provider_id, status,
                token_budget, tool_call_budget, tokens_used, tool_calls_used,
                error_message, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        )
        .bind(&session.id)
        .bind(&session.workspace_id)
        .bind(&session.title)
        .bind(&session.symbol)
        .bind(&session.skill_name)
        .bind(&session.provider_id)
        .bind(&session.status)
        .bind(session.token_budget)
        .bind(session.tool_call_budget)
        .bind(session.tokens_used)
        .bind(session.tool_calls_used)
        .bind(&session.error_message)
        .bind(&session.created_at)
        .bind(&session.updated_at)
        .execute(self.pool.pool())
        .await?;
        Ok(())
    }

    pub async fn get(&self, id: &str) -> Result<Option<SessionRecord>, StorageError> {
        let row = sqlx::query_as::<_, SessionRecord>(
            "SELECT id, workspace_id, title, symbol, skill_name, provider_id, status,
                    token_budget, tool_call_budget, tokens_used, tool_calls_used,
                    error_message, created_at, updated_at
             FROM sessions
             WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.pool())
        .await?;
        Ok(row)
    }

    pub async fn list_recent(&self, limit: i64) -> Result<Vec<SessionRecord>, StorageError> {
        let rows = sqlx::query_as::<_, SessionRecord>(
            "SELECT id, workspace_id, title, symbol, skill_name, provider_id, status,
                    token_budget, tool_call_budget, tokens_used, tool_calls_used,
                    error_message, created_at, updated_at
             FROM sessions
             ORDER BY updated_at DESC
             LIMIT ?1",
        )
        .bind(limit)
        .fetch_all(self.pool.pool())
        .await?;
        Ok(rows)
    }

    pub async fn update_status(
        &self,
        id: &str,
        status: SessionStatus,
        error_message: Option<&str>,
    ) -> Result<(), StorageError> {
        let now = now_iso8601();
        sqlx::query(
            "UPDATE sessions
             SET status = ?2, error_message = ?3, updated_at = ?4
             WHERE id = ?1",
        )
        .bind(id)
        .bind(status.as_str())
        .bind(error_message)
        .bind(&now)
        .execute(self.pool.pool())
        .await?;
        Ok(())
    }

    pub async fn update_usage(
        &self,
        id: &str,
        tokens_used: i64,
        tool_calls_used: i64,
    ) -> Result<(), StorageError> {
        let now = now_iso8601();
        sqlx::query(
            "UPDATE sessions
             SET tokens_used = ?2, tool_calls_used = ?3, updated_at = ?4
             WHERE id = ?1",
        )
        .bind(id)
        .bind(tokens_used)
        .bind(tool_calls_used)
        .bind(&now)
        .execute(self.pool.pool())
        .await?;
        Ok(())
    }

    pub async fn update_title(&self, id: &str, title: &str) -> Result<(), StorageError> {
        let now = now_iso8601();
        sqlx::query("UPDATE sessions SET title = ?2, updated_at = ?3 WHERE id = ?1")
            .bind(id)
            .bind(title)
            .bind(&now)
            .execute(self.pool.pool())
            .await?;
        Ok(())
    }

    pub async fn append_event(
        &self,
        session_id: &str,
        seq: i64,
        event_type: &str,
        payload_json: &str,
    ) -> Result<i64, StorageError> {
        let now = now_iso8601();
        let res = sqlx::query(
            "INSERT INTO agent_events (session_id, seq, event_type, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(session_id)
        .bind(seq)
        .bind(event_type)
        .bind(payload_json)
        .bind(&now)
        .execute(self.pool.pool())
        .await?;
        Ok(res.last_insert_rowid())
    }

    pub async fn list_events(
        &self,
        session_id: &str,
    ) -> Result<Vec<AgentEventRecord>, StorageError> {
        let rows = sqlx::query_as::<_, AgentEventRecord>(
            "SELECT id, session_id, seq, event_type, payload_json, created_at
             FROM agent_events
             WHERE session_id = ?1
             ORDER BY seq ASC, id ASC",
        )
        .bind(session_id)
        .fetch_all(self.pool.pool())
        .await?;
        Ok(rows)
    }

    pub async fn record_tool_audit(
        &self,
        session_id: &str,
        tool_name: &str,
        redacted_args_json: &str,
        status: &str,
        duration_ms: Option<i64>,
        error_summary: Option<&str>,
    ) -> Result<i64, StorageError> {
        let now = now_iso8601();
        let res = sqlx::query(
            "INSERT INTO tool_audit_logs (
                session_id, tool_name, redacted_args_json, status, duration_ms, error_summary, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(session_id)
        .bind(tool_name)
        .bind(redacted_args_json)
        .bind(status)
        .bind(duration_ms)
        .bind(error_summary)
        .bind(&now)
        .execute(self.pool.pool())
        .await?;
        Ok(res.last_insert_rowid())
    }

    pub async fn list_tool_audits(
        &self,
        session_id: &str,
    ) -> Result<Vec<ToolAuditLogRecord>, StorageError> {
        let rows = sqlx::query_as::<_, ToolAuditLogRecord>(
            "SELECT id, session_id, tool_name, redacted_args_json, status, duration_ms, error_summary, created_at
             FROM tool_audit_logs
             WHERE session_id = ?1
             ORDER BY id ASC",
        )
        .bind(session_id)
        .fetch_all(self.pool.pool())
        .await?;
        Ok(rows)
    }
}
