use chrono::Duration;

use crate::db::{StorageError, StoragePool};
use crate::models::{FastInsightRecord, now_iso8601, parse_iso8601};

pub struct NewFastInsight<'a> {
    pub cache_key: &'a str,
    pub task_kind: &'a str,
    pub symbol: Option<&'a str>,
    pub summary_text: &'a str,
    pub sentiment: Option<&'a str>,
    pub model_id: &'a str,
    pub ttl: Duration,
}

pub struct FastInsightDao<'a> {
    pool: &'a StoragePool,
}

impl<'a> FastInsightDao<'a> {
    pub fn new(pool: &'a StoragePool) -> Self {
        Self { pool }
    }

    pub async fn upsert(
        &self,
        item: NewFastInsight<'_>,
    ) -> Result<FastInsightRecord, StorageError> {
        let now = chrono::Utc::now();
        let created_at = now.to_rfc3339();
        let expires_at = (now + item.ttl).to_rfc3339();
        let norm_symbol = item.symbol.map(|s| s.trim().to_uppercase());

        sqlx::query(
            "INSERT INTO fast_insights (
                cache_key, task_kind, symbol, summary_text, sentiment, model_id, created_at, expires_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(cache_key) DO UPDATE SET
                task_kind = excluded.task_kind,
                symbol = excluded.symbol,
                summary_text = excluded.summary_text,
                sentiment = excluded.sentiment,
                model_id = excluded.model_id,
                created_at = excluded.created_at,
                expires_at = excluded.expires_at",
        )
        .bind(item.cache_key)
        .bind(item.task_kind)
        .bind(&norm_symbol)
        .bind(item.summary_text)
        .bind(item.sentiment)
        .bind(item.model_id)
        .bind(&created_at)
        .bind(&expires_at)
        .execute(self.pool.pool())
        .await?;

        Ok(FastInsightRecord {
            cache_key: item.cache_key.to_string(),
            task_kind: item.task_kind.to_string(),
            symbol: norm_symbol,
            summary_text: item.summary_text.to_string(),
            sentiment: item.sentiment.map(str::to_string),
            model_id: item.model_id.to_string(),
            created_at,
            expires_at,
        })
    }

    pub async fn get_fresh(
        &self,
        cache_key: &str,
    ) -> Result<Option<FastInsightRecord>, StorageError> {
        let row = sqlx::query_as::<_, FastInsightRecord>(
            "SELECT cache_key, task_kind, symbol, summary_text, sentiment, model_id, created_at, expires_at
             FROM fast_insights
             WHERE cache_key = ?1",
        )
        .bind(cache_key)
        .fetch_optional(self.pool.pool())
        .await?;

        if let Some(rec) = row
            && let Some(exp) = parse_iso8601(&rec.expires_at)
            && exp > chrono::Utc::now()
        {
            return Ok(Some(rec));
        }

        Ok(None)
    }

    pub async fn list_fresh_by_kind(
        &self,
        task_kind: &str,
    ) -> Result<Vec<FastInsightRecord>, StorageError> {
        let now = now_iso8601();
        let rows = sqlx::query_as::<_, FastInsightRecord>(
            "SELECT cache_key, task_kind, symbol, summary_text, sentiment, model_id, created_at, expires_at
             FROM fast_insights
             WHERE task_kind = ?1 AND expires_at > ?2
             ORDER BY created_at DESC",
        )
        .bind(task_kind)
        .bind(now)
        .fetch_all(self.pool.pool())
        .await?;
        Ok(rows)
    }

    pub async fn purge_expired(&self) -> Result<u64, StorageError> {
        let now = now_iso8601();
        let res = sqlx::query("DELETE FROM fast_insights WHERE expires_at <= ?1")
            .bind(now)
            .execute(self.pool.pool())
            .await?;
        Ok(res.rows_affected())
    }
}
