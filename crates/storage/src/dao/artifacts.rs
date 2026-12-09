use crate::db::{StorageError, StoragePool};
use crate::models::{ArtifactRecord, EvidenceExplanationRecord, EvidenceRefRecord, now_iso8601};

pub struct ArtifactDao<'a> {
    pool: &'a StoragePool,
}

impl<'a> ArtifactDao<'a> {
    pub fn new(pool: &'a StoragePool) -> Self {
        Self { pool }
    }

    /// 写入或更新研究产物并批量关联可审计证据链（单事务原子提交）。
    pub async fn save_with_evidence(
        &self,
        artifact: &ArtifactRecord,
        evidences: &[EvidenceRefRecord],
    ) -> Result<(), StorageError> {
        let now = now_iso8601();
        let mut tx = self.pool.pool().begin().await?;

        sqlx::query(
            "INSERT INTO artifacts (
                id, session_id, symbol, kind, title, content_json, markdown_body, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                content_json = excluded.content_json,
                markdown_body = excluded.markdown_body,
                updated_at = excluded.updated_at",
        )
        .bind(&artifact.id)
        .bind(&artifact.session_id)
        .bind(&artifact.symbol)
        .bind(&artifact.kind)
        .bind(&artifact.title)
        .bind(&artifact.content_json)
        .bind(&artifact.markdown_body)
        .bind(if artifact.created_at.is_empty() {
            &now
        } else {
            &artifact.created_at
        })
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        for ev in evidences {
            sqlx::query(
                "INSERT INTO evidence_refs (
                    id, artifact_id, symbol, metric, value_text, currency, period,
                    fiscal_year, formula, source, endpoint, retrieved_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(id) DO UPDATE SET
                    value_text = excluded.value_text,
                    formula = excluded.formula,
                    retrieved_at = excluded.retrieved_at",
            )
            .bind(&ev.id)
            .bind(&artifact.id)
            .bind(&ev.symbol)
            .bind(&ev.metric)
            .bind(&ev.value_text)
            .bind(&ev.currency)
            .bind(&ev.period)
            .bind(ev.fiscal_year)
            .bind(&ev.formula)
            .bind(&ev.source)
            .bind(&ev.endpoint)
            .bind(&ev.retrieved_at)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(())
    }

    pub async fn get(&self, id: &str) -> Result<Option<ArtifactRecord>, StorageError> {
        let row = sqlx::query_as::<_, ArtifactRecord>(
            "SELECT id, session_id, symbol, kind, title, content_json, markdown_body, created_at, updated_at
             FROM artifacts
             WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.pool())
        .await?;
        Ok(row)
    }

    pub async fn list_recent(&self, limit: i64) -> Result<Vec<ArtifactRecord>, StorageError> {
        let rows = sqlx::query_as::<_, ArtifactRecord>(
            "SELECT id, session_id, symbol, kind, title, content_json, markdown_body, created_at, updated_at
             FROM artifacts
             ORDER BY updated_at DESC
             LIMIT ?1",
        )
        .bind(limit)
        .fetch_all(self.pool.pool())
        .await?;
        Ok(rows)
    }

    pub async fn list_by_symbol(&self, symbol: &str) -> Result<Vec<ArtifactRecord>, StorageError> {
        let normalized = symbol.trim().to_uppercase();
        let rows = sqlx::query_as::<_, ArtifactRecord>(
            "SELECT id, session_id, symbol, kind, title, content_json, markdown_body, created_at, updated_at
             FROM artifacts
             WHERE symbol = ?1
             ORDER BY updated_at DESC",
        )
        .bind(normalized)
        .fetch_all(self.pool.pool())
        .await?;
        Ok(rows)
    }

    pub async fn list_evidence(
        &self,
        artifact_id: &str,
    ) -> Result<Vec<EvidenceRefRecord>, StorageError> {
        let rows = sqlx::query_as::<_, EvidenceRefRecord>(
            "SELECT id, artifact_id, symbol, metric, value_text, currency, period,
                    fiscal_year, formula, source, endpoint, retrieved_at
             FROM evidence_refs
             WHERE artifact_id = ?1
             ORDER BY id ASC",
        )
        .bind(artifact_id)
        .fetch_all(self.pool.pool())
        .await?;
        Ok(rows)
    }

    pub async fn upsert_evidence_explanation(
        &self,
        record: &EvidenceExplanationRecord,
    ) -> Result<(), StorageError> {
        let now = if record.generated_at.is_empty() {
            now_iso8601()
        } else {
            record.generated_at.clone()
        };
        sqlx::query(
            "INSERT INTO evidence_explanations (
                evidence_id, artifact_id, verification_status, verification_note,
                explanation_markdown, model_id, generated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(evidence_id) DO UPDATE SET
                verification_status = excluded.verification_status,
                verification_note = excluded.verification_note,
                explanation_markdown = excluded.explanation_markdown,
                model_id = excluded.model_id,
                generated_at = excluded.generated_at",
        )
        .bind(&record.evidence_id)
        .bind(&record.artifact_id)
        .bind(&record.verification_status)
        .bind(&record.verification_note)
        .bind(&record.explanation_markdown)
        .bind(&record.model_id)
        .bind(&now)
        .execute(self.pool.pool())
        .await?;
        Ok(())
    }

    pub async fn list_evidence_explanations(
        &self,
        artifact_id: &str,
    ) -> Result<Vec<EvidenceExplanationRecord>, StorageError> {
        let rows = sqlx::query_as::<_, EvidenceExplanationRecord>(
            "SELECT evidence_id, artifact_id, verification_status, verification_note,
                    explanation_markdown, model_id, generated_at
             FROM evidence_explanations
             WHERE artifact_id = ?1
             ORDER BY generated_at DESC",
        )
        .bind(artifact_id)
        .fetch_all(self.pool.pool())
        .await?;
        Ok(rows)
    }

    pub async fn get_evidence_explanation(
        &self,
        evidence_id: &str,
    ) -> Result<Option<EvidenceExplanationRecord>, StorageError> {
        let row = sqlx::query_as::<_, EvidenceExplanationRecord>(
            "SELECT evidence_id, artifact_id, verification_status, verification_note,
                    explanation_markdown, model_id, generated_at
             FROM evidence_explanations
             WHERE evidence_id = ?1",
        )
        .bind(evidence_id)
        .fetch_optional(self.pool.pool())
        .await?;
        Ok(row)
    }
}
