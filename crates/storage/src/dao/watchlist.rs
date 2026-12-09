use crate::db::{StorageError, StoragePool};
use crate::models::{WatchlistItemRecord, WatchlistRecord, now_iso8601};

pub const DEFAULT_WATCHLIST_ID: &str = "default";

pub struct WatchlistDao<'a> {
    pool: &'a StoragePool,
}

impl<'a> WatchlistDao<'a> {
    pub fn new(pool: &'a StoragePool) -> Self {
        Self { pool }
    }

    /// 确保默认自选股列表存在；若为空可填充默认研究标的。
    pub async fn ensure_default_watchlist(&self) -> Result<WatchlistRecord, StorageError> {
        if let Some(existing) = sqlx::query_as::<_, WatchlistRecord>(
            "SELECT id, name, created_at FROM watchlists WHERE id = ?1",
        )
        .bind(DEFAULT_WATCHLIST_ID)
        .fetch_optional(self.pool.pool())
        .await?
        {
            return Ok(existing);
        }

        let now = now_iso8601();
        sqlx::query("INSERT INTO watchlists (id, name, created_at) VALUES (?1, ?2, ?3)")
            .bind(DEFAULT_WATCHLIST_ID)
            .bind("Core Watchlist")
            .bind(&now)
            .execute(self.pool.pool())
            .await?;

        Ok(WatchlistRecord {
            id: DEFAULT_WATCHLIST_ID.to_string(),
            name: "Core Watchlist".to_string(),
            created_at: now,
        })
    }

    pub async fn list_items(
        &self,
        watchlist_id: &str,
    ) -> Result<Vec<WatchlistItemRecord>, StorageError> {
        let rows = sqlx::query_as::<_, WatchlistItemRecord>(
            "SELECT watchlist_id, symbol, display_name, exchange, sort_order, added_at
             FROM watchlist_items
             WHERE watchlist_id = ?1
             ORDER BY sort_order ASC, added_at ASC",
        )
        .bind(watchlist_id)
        .fetch_all(self.pool.pool())
        .await?;
        Ok(rows)
    }

    pub async fn add_symbol(
        &self,
        watchlist_id: &str,
        symbol: &str,
        display_name: Option<&str>,
        exchange: Option<&str>,
    ) -> Result<(), StorageError> {
        if watchlist_id == DEFAULT_WATCHLIST_ID {
            self.ensure_default_watchlist().await?;
        }
        let normalized = symbol.trim().to_uppercase();
        let next_order: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM watchlist_items WHERE watchlist_id = ?1",
        )
        .bind(watchlist_id)
        .fetch_one(self.pool.pool())
        .await?;

        let now = now_iso8601();
        sqlx::query(
            "INSERT INTO watchlist_items (watchlist_id, symbol, display_name, exchange, sort_order, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(watchlist_id, symbol) DO UPDATE SET
                display_name = COALESCE(excluded.display_name, watchlist_items.display_name),
                exchange = COALESCE(excluded.exchange, watchlist_items.exchange)",
        )
        .bind(watchlist_id)
        .bind(&normalized)
        .bind(display_name)
        .bind(exchange)
        .bind(next_order)
        .bind(&now)
        .execute(self.pool.pool())
        .await?;
        Ok(())
    }

    pub async fn remove_symbol(
        &self,
        watchlist_id: &str,
        symbol: &str,
    ) -> Result<bool, StorageError> {
        let normalized = symbol.trim().to_uppercase();
        let res =
            sqlx::query("DELETE FROM watchlist_items WHERE watchlist_id = ?1 AND symbol = ?2")
                .bind(watchlist_id)
                .bind(&normalized)
                .execute(self.pool.pool())
                .await?;
        Ok(res.rows_affected() > 0)
    }
}
