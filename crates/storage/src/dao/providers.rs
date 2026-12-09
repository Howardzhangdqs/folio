use crate::db::{StorageError, StoragePool};
use crate::models::{ProviderCategory, ProviderConfigRecord, now_iso8601};

pub struct ProviderDao<'a> {
    pool: &'a StoragePool,
}

impl<'a> ProviderDao<'a> {
    pub fn new(pool: &'a StoragePool) -> Self {
        Self { pool }
    }

    pub async fn upsert(&self, record: &ProviderConfigRecord) -> Result<(), StorageError> {
        let now = now_iso8601();
        if record.is_default != 0 {
            sqlx::query("UPDATE provider_configs SET is_default = 0 WHERE category = ?1")
                .bind(&record.category)
                .execute(self.pool.pool())
                .await?;
        }

        sqlx::query(
            "INSERT INTO provider_configs (
                id, category, provider_kind, display_name, base_url, default_model,
                credential_ref, capabilities_json, is_enabled, is_default, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(id) DO UPDATE SET
                category = excluded.category,
                provider_kind = excluded.provider_kind,
                display_name = excluded.display_name,
                base_url = excluded.base_url,
                default_model = excluded.default_model,
                credential_ref = excluded.credential_ref,
                capabilities_json = excluded.capabilities_json,
                is_enabled = excluded.is_enabled,
                is_default = excluded.is_default,
                updated_at = excluded.updated_at",
        )
        .bind(&record.id)
        .bind(&record.category)
        .bind(&record.provider_kind)
        .bind(&record.display_name)
        .bind(&record.base_url)
        .bind(&record.default_model)
        .bind(&record.credential_ref)
        .bind(&record.capabilities_json)
        .bind(record.is_enabled)
        .bind(record.is_default)
        .bind(if record.created_at.is_empty() {
            &now
        } else {
            &record.created_at
        })
        .bind(&now)
        .execute(self.pool.pool())
        .await?;

        Ok(())
    }

    pub async fn list_by_category(
        &self,
        category: ProviderCategory,
    ) -> Result<Vec<ProviderConfigRecord>, StorageError> {
        let rows = sqlx::query_as::<_, ProviderConfigRecord>(
            "SELECT id, category, provider_kind, display_name, base_url, default_model,
                    credential_ref, capabilities_json, is_enabled, is_default, created_at, updated_at
             FROM provider_configs
             WHERE category = ?1
             ORDER BY is_default DESC, display_name ASC",
        )
        .bind(category.as_str())
        .fetch_all(self.pool.pool())
        .await?;
        Ok(rows)
    }

    pub async fn get(&self, id: &str) -> Result<Option<ProviderConfigRecord>, StorageError> {
        let row = sqlx::query_as::<_, ProviderConfigRecord>(
            "SELECT id, category, provider_kind, display_name, base_url, default_model,
                    credential_ref, capabilities_json, is_enabled, is_default, created_at, updated_at
             FROM provider_configs
             WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(self.pool.pool())
        .await?;
        Ok(row)
    }

    pub async fn get_default(
        &self,
        category: ProviderCategory,
    ) -> Result<Option<ProviderConfigRecord>, StorageError> {
        let row = sqlx::query_as::<_, ProviderConfigRecord>(
            "SELECT id, category, provider_kind, display_name, base_url, default_model,
                    credential_ref, capabilities_json, is_enabled, is_default, created_at, updated_at
             FROM provider_configs
             WHERE category = ?1 AND is_enabled = 1
             ORDER BY is_default DESC, updated_at DESC
             LIMIT 1",
        )
        .bind(category.as_str())
        .fetch_optional(self.pool.pool())
        .await?;
        Ok(row)
    }

    pub async fn update_capabilities(
        &self,
        id: &str,
        capabilities_json: &str,
    ) -> Result<(), StorageError> {
        let now = now_iso8601();
        sqlx::query(
            "UPDATE provider_configs SET capabilities_json = ?2, updated_at = ?3 WHERE id = ?1",
        )
        .bind(id)
        .bind(capabilities_json)
        .bind(&now)
        .execute(self.pool.pool())
        .await?;
        Ok(())
    }

    pub async fn set_default(
        &self,
        category: ProviderCategory,
        id: &str,
    ) -> Result<(), StorageError> {
        let now = now_iso8601();
        let mut tx = self.pool.pool().begin().await?;
        sqlx::query("UPDATE provider_configs SET is_default = 0 WHERE category = ?1")
            .bind(category.as_str())
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE provider_configs SET is_default = 1, updated_at = ?2 WHERE id = ?1")
            .bind(id)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn update_default_model(&self, id: &str, model: &str) -> Result<(), StorageError> {
        let now = now_iso8601();
        sqlx::query(
            "UPDATE provider_configs SET default_model = ?2, updated_at = ?3 WHERE id = ?1",
        )
        .bind(id)
        .bind(model)
        .bind(&now)
        .execute(self.pool.pool())
        .await?;
        Ok(())
    }

    pub async fn delete(&self, id: &str) -> Result<(), StorageError> {
        sqlx::query("DELETE FROM provider_configs WHERE id = ?1")
            .bind(id)
            .execute(self.pool.pool())
            .await?;
        Ok(())
    }
}
