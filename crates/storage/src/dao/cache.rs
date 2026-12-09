use chrono::{Duration, Utc};

use crate::db::{StorageError, StoragePool};
use crate::models::{MarketCacheRecord, now_iso8601, parse_iso8601};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MarketCacheStats {
    pub entry_count: u64,
    pub total_bytes: u64,
}

pub struct CacheDao<'a> {
    pool: &'a StoragePool,
}

impl<'a> CacheDao<'a> {
    pub fn new(pool: &'a StoragePool) -> Self {
        Self { pool }
    }

    pub async fn put(
        &self,
        cache_key: &str,
        endpoint: &str,
        symbol: Option<&str>,
        payload_json: &str,
        ttl: Duration,
    ) -> Result<(), StorageError> {
        let now = Utc::now();
        let expires_at = (now + ttl).to_rfc3339();
        let retrieved_at = now.to_rfc3339();
        sqlx::query(
            "INSERT INTO market_cache (cache_key, endpoint, symbol, payload_json, retrieved_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(cache_key) DO UPDATE SET
                payload_json = excluded.payload_json,
                retrieved_at = excluded.retrieved_at,
                expires_at = excluded.expires_at",
        )
        .bind(cache_key)
        .bind(endpoint)
        .bind(symbol)
        .bind(payload_json)
        .bind(&retrieved_at)
        .bind(&expires_at)
        .execute(self.pool.pool())
        .await?;
        Ok(())
    }

    /// 获取未过期的缓存条目，过期则自动删除并返回 None。
    pub async fn get_fresh(
        &self,
        cache_key: &str,
    ) -> Result<Option<MarketCacheRecord>, StorageError> {
        let row = sqlx::query_as::<_, MarketCacheRecord>(
            "SELECT cache_key, endpoint, symbol, payload_json, retrieved_at, expires_at
             FROM market_cache
             WHERE cache_key = ?1",
        )
        .bind(cache_key)
        .fetch_optional(self.pool.pool())
        .await?;

        let Some(record) = row else {
            return Ok(None);
        };

        let is_valid = parse_iso8601(&record.expires_at)
            .map(|exp| exp > Utc::now())
            .unwrap_or(false);

        if is_valid {
            Ok(Some(record))
        } else {
            sqlx::query("DELETE FROM market_cache WHERE cache_key = ?1")
                .bind(cache_key)
                .execute(self.pool.pool())
                .await?;
            Ok(None)
        }
    }

    pub async fn delete(&self, cache_key: &str) -> Result<bool, StorageError> {
        let res = sqlx::query("DELETE FROM market_cache WHERE cache_key = ?1")
            .bind(cache_key)
            .execute(self.pool.pool())
            .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn stats(&self) -> Result<MarketCacheStats, StorageError> {
        let now = now_iso8601();
        let (count, bytes): (i64, i64) = sqlx::query_as(
            "SELECT COUNT(*), COALESCE(SUM(LENGTH(payload_json)), 0)
             FROM market_cache
             WHERE expires_at > ?1",
        )
        .bind(&now)
        .fetch_one(self.pool.pool())
        .await?;
        Ok(MarketCacheStats {
            entry_count: count.max(0) as u64,
            total_bytes: bytes.max(0) as u64,
        })
    }

    pub async fn purge_expired(&self) -> Result<u64, StorageError> {
        let now = now_iso8601();
        let res = sqlx::query("DELETE FROM market_cache WHERE expires_at <= ?1")
            .bind(&now)
            .execute(self.pool.pool())
            .await?;
        Ok(res.rows_affected())
    }

    pub async fn clear_all(&self) -> Result<u64, StorageError> {
        let res = sqlx::query("DELETE FROM market_cache")
            .execute(self.pool.pool())
            .await?;
        Ok(res.rows_affected())
    }
}
