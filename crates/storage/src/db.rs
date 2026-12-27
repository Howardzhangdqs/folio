use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Pool, Sqlite};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),

    #[error("database migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("invalid storage path: {0}")]
    InvalidPath(String),
}

/// 统一 SQLite 连接池封装，启用 WAL 模式与外键约束。
#[derive(Debug, Clone)]
pub struct StoragePool {
    pool: Pool<Sqlite>,
}

impl StoragePool {
    /// 连接指定路径的本地 SQLite 数据库并自动执行 Migrations。
    pub async fn connect(db_path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| {
                StorageError::InvalidPath(format!("failed to create db parent dir: {e}"))
            })?;
        }

        let options = SqliteConnectOptions::new()
            .filename(db_path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_secs(5))
            .foreign_keys(true);

        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await?;

        let storage = Self { pool };
        storage.run_migrations().await?;
        Ok(storage)
    }

    /// 创建纯内存 SQLite 实例并执行 Migrations（用于单元测试与无状态演示）。
    pub async fn connect_in_memory() -> Result<Self, StorageError> {
        let options = SqliteConnectOptions::from_str("sqlite://:memory:")?
            .busy_timeout(Duration::from_secs(5))
            .foreign_keys(true);

        // 内存库必须维持单连接，否则连接池重建连接会导致表丢失。
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;

        let storage = Self { pool };
        storage.run_migrations().await?;
        Ok(storage)
    }

    pub fn pool(&self) -> &Pool<Sqlite> {
        &self.pool
    }

    async fn run_migrations(&self) -> Result<(), StorageError> {
        sqlx::migrate!("./migrations").run(&self.pool).await?;
        self.ensure_quant_analysis_artifact_kind().await?;
        Ok(())
    }

    /// 幂等升级 `artifacts` 表的 `kind CHECK (...)` 约束以纳入 `quant_analysis`，
    /// 在单个独占连接上暂时关闭外键并在事务内重建表，确保已有 `evidence_refs` 记录零丢失。
    async fn ensure_quant_analysis_artifact_kind(&self) -> Result<(), StorageError> {
        let ddl: Option<String> = sqlx::query_scalar(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'artifacts'",
        )
        .fetch_optional(&self.pool)
        .await?;

        if ddl
            .as_deref()
            .is_some_and(|s| s.contains("'quant_analysis'"))
        {
            return Ok(());
        }

        let mut conn = self.pool.acquire().await?;
        sqlx::query("PRAGMA foreign_keys = OFF")
            .execute(&mut *conn)
            .await?;

        let upgrade_res: Result<(), StorageError> = async {
            sqlx::query("BEGIN IMMEDIATE").execute(&mut *conn).await?;
            sqlx::query(
                "CREATE TABLE artifacts_v2 (
                    id TEXT PRIMARY KEY,
                    session_id TEXT,
                    symbol TEXT,
                    kind TEXT NOT NULL CHECK (kind IN ('research_report', 'comparison_table', 'valuation_model', 'chart_spec', 'dataset_ref', 'quant_analysis')),
                    title TEXT NOT NULL,
                    content_json TEXT NOT NULL,
                    markdown_body TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    report_id TEXT REFERENCES artifacts(id) ON DELETE SET NULL,
                    thread_id TEXT,
                    FOREIGN KEY (session_id) REFERENCES sessions(id) ON DELETE SET NULL
                )",
            )
            .execute(&mut *conn)
            .await?;
            sqlx::query(
                "INSERT INTO artifacts_v2 (id, session_id, symbol, kind, title, content_json, markdown_body, created_at, updated_at, report_id, thread_id)
                 SELECT id, session_id, symbol, kind, title, content_json, markdown_body, created_at, updated_at, report_id, thread_id FROM artifacts",
            )
            .execute(&mut *conn)
            .await?;
            sqlx::query("DROP TABLE artifacts").execute(&mut *conn).await?;
            sqlx::query("ALTER TABLE artifacts_v2 RENAME TO artifacts")
                .execute(&mut *conn)
                .await?;
            sqlx::query("CREATE INDEX IF NOT EXISTS idx_artifacts_symbol ON artifacts(symbol)")
                .execute(&mut *conn)
                .await?;
            sqlx::query(
                "CREATE INDEX IF NOT EXISTS idx_artifacts_updated_at ON artifacts(updated_at DESC)",
            )
            .execute(&mut *conn)
            .await?;
            sqlx::query(
                "CREATE INDEX IF NOT EXISTS idx_artifacts_report_id ON artifacts(report_id)",
            )
            .execute(&mut *conn)
            .await?;
            sqlx::query(
                "CREATE INDEX IF NOT EXISTS idx_artifacts_session_id ON artifacts(session_id)",
            )
            .execute(&mut *conn)
            .await?;
            sqlx::query(
                "CREATE INDEX IF NOT EXISTS idx_artifacts_thread_id ON artifacts(thread_id)",
            )
            .execute(&mut *conn)
            .await?;
            sqlx::query("COMMIT").execute(&mut *conn).await?;
            Ok(())
        }
        .await;

        if upgrade_res.is_err() {
            let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
        }
        let _ = sqlx::query("PRAGMA foreign_keys = ON")
            .execute(&mut *conn)
            .await;

        upgrade_res
    }

    /// 启动恢复：将异常退出前仍处于 `running` 状态的会话安全标记为 `interrupted`。
    pub async fn recover_interrupted_sessions(&self) -> Result<u64, StorageError> {
        let now = crate::models::now_iso8601();
        let res = sqlx::query(
            "UPDATE sessions
             SET status = 'interrupted',
                 error_message = COALESCE(error_message, 'Application exited before run finished'),
                 updated_at = ?1
             WHERE status = 'running'",
        )
        .bind(&now)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected())
    }
}
