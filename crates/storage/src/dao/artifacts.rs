use std::collections::HashMap;

use sqlx::QueryBuilder;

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
                id, session_id, symbol, kind, title, content_json, markdown_body,
                created_at, updated_at, report_id, thread_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                content_json = excluded.content_json,
                markdown_body = excluded.markdown_body,
                updated_at = excluded.updated_at,
                report_id = COALESCE(excluded.report_id, artifacts.report_id),
                thread_id = COALESCE(excluded.thread_id, artifacts.thread_id)",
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
        .bind(&artifact.report_id)
        .bind(&artifact.thread_id)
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
            "SELECT id, session_id, symbol, kind, title, content_json, markdown_body,
                    created_at, updated_at, report_id, thread_id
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
            "SELECT id, session_id, symbol, kind, title, content_json, markdown_body,
                    created_at, updated_at, report_id, thread_id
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
            "SELECT id, session_id, symbol, kind, title, content_json, markdown_body,
                    created_at, updated_at, report_id, thread_id
             FROM artifacts
             WHERE symbol = ?1
             ORDER BY updated_at DESC",
        )
        .bind(normalized)
        .fetch_all(self.pool.pool())
        .await?;
        Ok(rows)
    }

    /// 将当前会话或同一对话线程下同标的的未归属过程产物绑定到指定主报告名下。
    pub async fn attach_supporting_to_report(
        &self,
        report_id: &str,
        session_id: Option<&str>,
        thread_id: Option<&str>,
        symbol: Option<&str>,
    ) -> Result<u64, StorageError> {
        let session_id = session_id.map(str::trim).filter(|s| !s.is_empty());
        let thread_id = thread_id.map(str::trim).filter(|s| !s.is_empty());
        if session_id.is_none() && thread_id.is_none() {
            return Ok(0);
        }
        let norm_sym = symbol
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_uppercase);

        let res = sqlx::query(
            "UPDATE artifacts
             SET report_id = ?1
             WHERE id != ?1
               AND kind != 'research_report'
               AND report_id IS NULL
               AND (
                    (?2 IS NOT NULL AND session_id = ?2)
                    OR (
                        ?3 IS NOT NULL
                        AND thread_id = ?3
                        AND (?4 IS NULL OR symbol IS NULL OR UPPER(symbol) = ?4)
                    )
               )",
        )
        .bind(report_id)
        .bind(session_id)
        .bind(thread_id)
        .bind(norm_sym)
        .execute(self.pool.pool())
        .await?;
        Ok(res.rows_affected())
    }

    /// 查询支撑指定报告的过程产物（显式 `report_id` 关联，并兼容按 `session_id` 归组的历史数据）。
    pub async fn list_supporting(
        &self,
        report: &ArtifactRecord,
    ) -> Result<Vec<ArtifactRecord>, StorageError> {
        let is_report = report.kind == "research_report";
        let legacy_session = is_report
            .then_some(report.session_id.as_deref())
            .flatten()
            .filter(|s| !s.is_empty());
        let rows = sqlx::query_as::<_, ArtifactRecord>(
            "SELECT id, session_id, symbol, kind, title, content_json, markdown_body,
                    created_at, updated_at, report_id, thread_id
             FROM artifacts
             WHERE id != ?1
               AND (
                    report_id = ?1
                    OR (
                        ?2 IS NOT NULL
                        AND report_id IS NULL
                        AND kind != 'research_report'
                        AND session_id = ?2
                    )
               )
             ORDER BY created_at ASC, id ASC",
        )
        .bind(&report.id)
        .bind(legacy_session)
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

    pub async fn list_evidence_for_artifacts(
        &self,
        artifact_ids: &[String],
    ) -> Result<Vec<EvidenceRefRecord>, StorageError> {
        if artifact_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut qb = QueryBuilder::new(
            "SELECT id, artifact_id, symbol, metric, value_text, currency, period,
                    fiscal_year, formula, source, endpoint, retrieved_at
             FROM evidence_refs
             WHERE artifact_id IN (",
        );
        let mut sep = qb.separated(", ");
        for id in artifact_ids {
            sep.push_bind(id);
        }
        sep.push_unseparated(") ORDER BY id ASC");
        let rows = qb
            .build_query_as::<EvidenceRefRecord>()
            .fetch_all(self.pool.pool())
            .await?;
        Ok(rows)
    }

    pub async fn list_evidence_explanations_for_artifacts(
        &self,
        artifact_ids: &[String],
    ) -> Result<Vec<EvidenceExplanationRecord>, StorageError> {
        if artifact_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut qb = QueryBuilder::new(
            "SELECT evidence_id, artifact_id, verification_status, verification_note,
                    explanation_markdown, model_id, generated_at
             FROM evidence_explanations
             WHERE artifact_id IN (",
        );
        let mut sep = qb.separated(", ");
        for id in artifact_ids {
            sep.push_bind(id);
        }
        sep.push_unseparated(") ORDER BY generated_at DESC");
        let rows = qb
            .build_query_as::<EvidenceExplanationRecord>()
            .fetch_all(self.pool.pool())
            .await?;
        Ok(rows)
    }

    pub async fn count_evidence_by_artifact(&self) -> Result<HashMap<String, usize>, StorageError> {
        let rows: Vec<(String, i64)> =
            sqlx::query_as("SELECT artifact_id, COUNT(*) FROM evidence_refs GROUP BY artifact_id")
                .fetch_all(self.pool.pool())
                .await?;
        Ok(rows
            .into_iter()
            .map(|(id, count)| (id, count.max(0) as usize))
            .collect())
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
