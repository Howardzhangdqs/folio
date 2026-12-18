use crate::db::{StorageError, StoragePool};
use crate::models::{WorkspaceFileRecord, now_iso8601};

/// 本地导入研究资料（支持拖拽/文件选择器导入）的持久化 DAO。
pub struct WorkspaceFileDao<'a> {
    pool: &'a StoragePool,
}

impl<'a> WorkspaceFileDao<'a> {
    pub fn new(pool: &'a StoragePool) -> Self {
        Self { pool }
    }

    /// 按 SHA-256 幂等插入或刷新研究文件：若内容已存在则复用既有 `id` 与 `created_at`。
    pub async fn upsert_by_sha256(
        &self,
        record: &WorkspaceFileRecord,
    ) -> Result<WorkspaceFileRecord, StorageError> {
        let now = now_iso8601();
        if let Some(existing) = self.get_by_sha256(&record.sha256).await? {
            sqlx::query(
                "UPDATE workspace_files
                 SET name = ?1,
                     stored_path = ?2,
                     source_path = ?3,
                     mime_type = ?4,
                     extension = ?5,
                     size_bytes = ?6,
                     line_count = ?7,
                     schema_hint = ?8,
                     summary = ?9,
                     updated_at = ?10
                 WHERE id = ?11",
            )
            .bind(&record.name)
            .bind(&record.stored_path)
            .bind(&record.source_path)
            .bind(&record.mime_type)
            .bind(&record.extension)
            .bind(record.size_bytes)
            .bind(record.line_count)
            .bind(&record.schema_hint)
            .bind(&record.summary)
            .bind(&now)
            .bind(&existing.id)
            .execute(self.pool.pool())
            .await?;

            return Ok(WorkspaceFileRecord {
                id: existing.id,
                name: record.name.clone(),
                stored_path: record.stored_path.clone(),
                source_path: record.source_path.clone(),
                mime_type: record.mime_type.clone(),
                extension: record.extension.clone(),
                size_bytes: record.size_bytes,
                line_count: record.line_count,
                sha256: existing.sha256,
                schema_hint: record.schema_hint.clone(),
                summary: record.summary.clone(),
                created_at: existing.created_at,
                updated_at: now,
            });
        }

        let created_at = if record.created_at.is_empty() {
            now.clone()
        } else {
            record.created_at.clone()
        };
        sqlx::query(
            "INSERT INTO workspace_files (
                id, name, stored_path, source_path, mime_type, extension,
                size_bytes, line_count, sha256, schema_hint, summary, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        )
        .bind(&record.id)
        .bind(&record.name)
        .bind(&record.stored_path)
        .bind(&record.source_path)
        .bind(&record.mime_type)
        .bind(&record.extension)
        .bind(record.size_bytes)
        .bind(record.line_count)
        .bind(&record.sha256)
        .bind(&record.schema_hint)
        .bind(&record.summary)
        .bind(&created_at)
        .bind(&now)
        .execute(self.pool.pool())
        .await?;

        Ok(WorkspaceFileRecord {
            created_at,
            updated_at: now,
            ..record.clone()
        })
    }

    pub async fn get_by_sha256(
        &self,
        sha256: &str,
    ) -> Result<Option<WorkspaceFileRecord>, StorageError> {
        let row = sqlx::query_as::<_, WorkspaceFileRecord>(
            "SELECT id, name, stored_path, source_path, mime_type, extension,
                    size_bytes, line_count, sha256, schema_hint, summary, created_at, updated_at
             FROM workspace_files
             WHERE sha256 = ?1
             ORDER BY updated_at DESC
             LIMIT 1",
        )
        .bind(sha256)
        .fetch_optional(self.pool.pool())
        .await?;
        Ok(row)
    }

    pub async fn get(&self, id: &str) -> Result<Option<WorkspaceFileRecord>, StorageError> {
        let row = sqlx::query_as::<_, WorkspaceFileRecord>(
            "SELECT id, name, stored_path, source_path, mime_type, extension,
                    size_bytes, line_count, sha256, schema_hint, summary, created_at, updated_at
             FROM workspace_files
             WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.pool())
        .await?;
        Ok(row)
    }

    /// 先按 `id` 精确匹配，未命中再按大小写不敏感文件名匹配最新记录。
    pub async fn find_by_id_or_name(
        &self,
        id_or_name: &str,
    ) -> Result<Option<WorkspaceFileRecord>, StorageError> {
        let key = id_or_name.trim();
        if key.is_empty() {
            return Ok(None);
        }
        if let Some(by_id) = self.get(key).await? {
            return Ok(Some(by_id));
        }
        let row = sqlx::query_as::<_, WorkspaceFileRecord>(
            "SELECT id, name, stored_path, source_path, mime_type, extension,
                    size_bytes, line_count, sha256, schema_hint, summary, created_at, updated_at
             FROM workspace_files
             WHERE LOWER(name) = LOWER(?1)
             ORDER BY updated_at DESC
             LIMIT 1",
        )
        .bind(key)
        .fetch_optional(self.pool.pool())
        .await?;
        Ok(row)
    }

    pub async fn list(&self, limit: i64) -> Result<Vec<WorkspaceFileRecord>, StorageError> {
        let rows = sqlx::query_as::<_, WorkspaceFileRecord>(
            "SELECT id, name, stored_path, source_path, mime_type, extension,
                    size_bytes, line_count, sha256, schema_hint, summary, created_at, updated_at
             FROM workspace_files
             ORDER BY updated_at DESC
             LIMIT ?1",
        )
        .bind(limit.max(1))
        .fetch_all(self.pool.pool())
        .await?;
        Ok(rows)
    }

    /// 删除指定文件记录并返回旧记录，便于上层安全清理托管磁盘副本。
    pub async fn delete(&self, id: &str) -> Result<Option<WorkspaceFileRecord>, StorageError> {
        let existing = self.get(id).await?;
        if existing.is_some() {
            sqlx::query("DELETE FROM workspace_files WHERE id = ?1")
                .bind(id)
                .execute(self.pool.pool())
                .await?;
        }
        Ok(existing)
    }

    pub async fn count_by_stored_path(&self, stored_path: &str) -> Result<i64, StorageError> {
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM workspace_files WHERE stored_path = ?1")
                .bind(stored_path)
                .fetch_one(self.pool.pool())
                .await?;
        Ok(count)
    }
}
