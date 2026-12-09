pub mod dao;
pub mod db;
pub mod models;

pub use dao::artifacts::ArtifactDao;
pub use dao::cache::{CacheDao, MarketCacheStats};
pub use dao::insights::{FastInsightDao, NewFastInsight};
pub use dao::providers::ProviderDao;
pub use dao::sessions::SessionDao;
pub use dao::watchlist::{DEFAULT_WATCHLIST_ID, WatchlistDao};
pub use db::{StorageError, StoragePool};
pub use models::{
    AgentEventRecord, ArtifactKind, ArtifactRecord, EvidenceExplanationRecord, EvidenceRefRecord,
    FastInsightRecord, MarketCacheRecord, ProviderCategory, ProviderConfigRecord,
    ResearchWorkspaceRecord, SessionRecord, SessionStatus, ToolAuditLogRecord, WatchlistItemRecord,
    WatchlistRecord, now_iso8601, parse_iso8601,
};

#[cfg(test)]
mod tests {
    use chrono::Duration;

    use super::*;

    #[tokio::test]
    async fn storage_migrations_and_daos_work_end_to_end() {
        let pool = StoragePool::connect_in_memory().await.unwrap();

        // 1. Provider config (credential_ref only)
        let provider_dao = ProviderDao::new(&pool);
        let now = now_iso8601();
        provider_dao
            .upsert(&ProviderConfigRecord {
                id: "fmp-default".to_string(),
                category: ProviderCategory::MarketData.as_str().to_string(),
                provider_kind: "fmp".to_string(),
                display_name: "Financial Modeling Prep".to_string(),
                base_url: Some("https://financialmodelingprep.com/stable".to_string()),
                default_model: None,
                credential_ref: "folio/fmp/default".to_string(),
                capabilities_json: None,
                is_enabled: 1,
                is_default: 1,
                created_at: now.clone(),
                updated_at: now.clone(),
            })
            .await
            .unwrap();
        let default_md = provider_dao
            .get_default(ProviderCategory::MarketData)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(default_md.credential_ref, "folio/fmp/default");

        // 2. Watchlist CRUD
        let wl_dao = WatchlistDao::new(&pool);
        wl_dao
            .add_symbol(
                DEFAULT_WATCHLIST_ID,
                "nvda",
                Some("NVIDIA Corp"),
                Some("NASDAQ"),
            )
            .await
            .unwrap();
        wl_dao
            .add_symbol(
                DEFAULT_WATCHLIST_ID,
                "AAPL",
                Some("Apple Inc"),
                Some("NASDAQ"),
            )
            .await
            .unwrap();
        let items = wl_dao.list_items(DEFAULT_WATCHLIST_ID).await.unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].symbol, "NVDA");
        assert!(
            wl_dao
                .remove_symbol(DEFAULT_WATCHLIST_ID, "AAPL")
                .await
                .unwrap()
        );
        assert_eq!(
            wl_dao.list_items(DEFAULT_WATCHLIST_ID).await.unwrap().len(),
            1
        );

        // 3. Sessions, Events, and Crash Recovery
        let session_dao = SessionDao::new(&pool);
        session_dao
            .create(&SessionRecord {
                id: "sess-1".to_string(),
                workspace_id: None,
                title: "NVDA Valuation".to_string(),
                symbol: Some("NVDA".to_string()),
                skill_name: Some("dcf-valuation".to_string()),
                provider_id: Some("openai".to_string()),
                status: SessionStatus::Running.as_str().to_string(),
                token_budget: 120_000,
                tool_call_budget: 24,
                tokens_used: 0,
                tool_calls_used: 0,
                error_message: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            })
            .await
            .unwrap();
        session_dao
            .append_event("sess-1", 1, "run_started", r#"{"session_id":"sess-1"}"#)
            .await
            .unwrap();
        session_dao
            .record_tool_audit(
                "sess-1",
                "get_quote",
                r#"{"symbol":"NVDA"}"#,
                "succeeded",
                Some(42),
                None,
            )
            .await
            .unwrap();
        assert_eq!(session_dao.list_events("sess-1").await.unwrap().len(), 1);
        assert_eq!(
            session_dao.list_tool_audits("sess-1").await.unwrap().len(),
            1
        );

        let recovered = pool.recover_interrupted_sessions().await.unwrap();
        assert_eq!(recovered, 1);
        let reloaded = session_dao.get("sess-1").await.unwrap().unwrap();
        assert_eq!(
            SessionStatus::parse(&reloaded.status),
            SessionStatus::Interrupted
        );

        // 4. Artifacts & EvidenceRefs
        let artifact_dao = ArtifactDao::new(&pool);
        artifact_dao
            .save_with_evidence(
                &ArtifactRecord {
                    id: "art-nvda-1".to_string(),
                    session_id: Some("sess-1".to_string()),
                    symbol: Some("NVDA".to_string()),
                    kind: ArtifactKind::ResearchReport.as_str().to_string(),
                    title: "NVDA Deep Dive".to_string(),
                    content_json: r#"{"rating":"constructive"}"#.to_string(),
                    markdown_body: Some("# NVDA".to_string()),
                    created_at: now.clone(),
                    updated_at: now.clone(),
                },
                &[EvidenceRefRecord {
                    id: "ev-1".to_string(),
                    artifact_id: "art-nvda-1".to_string(),
                    symbol: "NVDA".to_string(),
                    metric: "revenue".to_string(),
                    value_text: "130497000000".to_string(),
                    currency: Some("USD".to_string()),
                    period: Some("FY".to_string()),
                    fiscal_year: Some(2025),
                    formula: None,
                    source: "MockFMP".to_string(),
                    endpoint: "income-statement".to_string(),
                    retrieved_at: now.clone(),
                }],
            )
            .await
            .unwrap();
        assert_eq!(
            artifact_dao
                .list_evidence("art-nvda-1")
                .await
                .unwrap()
                .len(),
            1
        );

        // 5. Cache TTL
        let cache_dao = CacheDao::new(&pool);
        cache_dao
            .put(
                "quote:NVDA",
                "quote",
                Some("NVDA"),
                r#"{"price":140.5}"#,
                Duration::seconds(60),
            )
            .await
            .unwrap();
        assert!(cache_dao.get_fresh("quote:NVDA").await.unwrap().is_some());
        let st = cache_dao.stats().await.unwrap();
        assert_eq!(st.entry_count, 1);
        assert!(st.total_bytes >= 15);

        cache_dao
            .put(
                "quote:OLD",
                "quote",
                Some("OLD"),
                r#"{"price":10.0}"#,
                Duration::seconds(-5),
            )
            .await
            .unwrap();
        assert!(cache_dao.get_fresh("quote:OLD").await.unwrap().is_none());
        assert!(cache_dao.delete("quote:NVDA").await.unwrap());
        assert!(!cache_dao.delete("quote:NVDA").await.unwrap());
        assert_eq!(cache_dao.stats().await.unwrap().entry_count, 0);

        cache_dao
            .put(
                "quote:AAPL",
                "quote",
                Some("AAPL"),
                r#"{"price":200.0}"#,
                Duration::seconds(60),
            )
            .await
            .unwrap();
        assert!(cache_dao.clear_all().await.unwrap() >= 1);

        // 6. Evidence explanations & Fast insights cache
        artifact_dao
            .upsert_evidence_explanation(&EvidenceExplanationRecord {
                evidence_id: "ev-1".to_string(),
                artifact_id: "art-nvda-1".to_string(),
                verification_status: "verified_fact".to_string(),
                verification_note: Some("Matched FMP income-statement".to_string()),
                explanation_markdown: "营收反映主营业务规模。".to_string(),
                model_id: "qwen-fast".to_string(),
                generated_at: now.clone(),
            })
            .await
            .unwrap();
        let exps = artifact_dao
            .list_evidence_explanations("art-nvda-1")
            .await
            .unwrap();
        assert_eq!(exps.len(), 1);
        assert_eq!(exps[0].verification_status, "verified_fact");
        assert!(
            artifact_dao
                .get_evidence_explanation("ev-1")
                .await
                .unwrap()
                .is_some()
        );

        let insight_dao = FastInsightDao::new(&pool);
        insight_dao
            .upsert(NewFastInsight {
                cache_key: "cell:NVDA:revenue:FY2025",
                task_kind: "financial_cell",
                symbol: Some("NVDA"),
                summary_text: "营收同比高速增长。",
                sentiment: Some("positive"),
                model_id: "qwen-fast",
                ttl: Duration::minutes(30),
            })
            .await
            .unwrap();
        assert!(
            insight_dao
                .get_fresh("cell:NVDA:revenue:FY2025")
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(
            insight_dao
                .list_fresh_by_kind("financial_cell")
                .await
                .unwrap()
                .len(),
            1
        );

        session_dao
            .update_title("sess-1", "NVDA 深度估值拆解")
            .await
            .unwrap();
        assert_eq!(
            session_dao.get("sess-1").await.unwrap().unwrap().title,
            "NVDA 深度估值拆解"
        );
    }
}
