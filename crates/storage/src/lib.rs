pub mod dao;
pub mod db;
pub mod models;

pub use dao::artifacts::ArtifactDao;
pub use dao::cache::{CacheDao, MarketCacheStats};
pub use dao::files::WorkspaceFileDao;
pub use dao::insights::{FastInsightDao, NewFastInsight};
pub use dao::providers::ProviderDao;
pub use dao::sessions::SessionDao;
pub use dao::watchlist::{DEFAULT_WATCHLIST_ID, WatchlistDao};
pub use db::{StorageError, StoragePool};
pub use models::{
    AgentEventRecord, ArtifactKind, ArtifactRecord, EvidenceExplanationRecord, EvidenceRefRecord,
    FastInsightRecord, MarketCacheRecord, ProviderCategory, ProviderConfigRecord,
    ResearchWorkspaceRecord, SessionRecord, SessionStatus, ToolAuditLogRecord, WatchlistItemRecord,
    WatchlistRecord, WorkspaceFileRecord, now_iso8601, parse_iso8601,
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
                    report_id: None,
                    thread_id: Some("thread-1".to_string()),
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

        // 7. Workspace imported files DAO (upsert by sha256, lookup, delete)
        let file_dao = WorkspaceFileDao::new(&pool);
        let inserted = file_dao
            .upsert_by_sha256(&WorkspaceFileRecord {
                id: "file-1".to_string(),
                name: "graph.json".to_string(),
                stored_path: "/tmp/workspace_files/abc_graph.json".to_string(),
                source_path: Some("/home/user/graph.json".to_string()),
                mime_type: "application/json".to_string(),
                extension: "json".to_string(),
                size_bytes: 1024,
                line_count: 42,
                sha256: "deadbeef01".to_string(),
                schema_hint: Some("nb_alpha.industry_chain.graph.v2".to_string()),
                summary: "AIDC 产业链图谱: 327 节点 / 445 边".to_string(),
                created_at: String::new(),
                updated_at: String::new(),
            })
            .await
            .unwrap();
        assert_eq!(inserted.id, "file-1");

        // 同 sha256 再次导入应保留原 id 并刷新名称与摘要
        let deduped = file_dao
            .upsert_by_sha256(&WorkspaceFileRecord {
                id: "file-2".to_string(),
                name: "aidc_graph.json".to_string(),
                stored_path: "/tmp/workspace_files/abc_graph.json".to_string(),
                source_path: Some("/home/user/aidc_graph.json".to_string()),
                mime_type: "application/json".to_string(),
                extension: "json".to_string(),
                size_bytes: 1024,
                line_count: 42,
                sha256: "deadbeef01".to_string(),
                schema_hint: Some("nb_alpha.industry_chain.graph.v2".to_string()),
                summary: "AIDC 产业链图谱（已刷新）".to_string(),
                created_at: String::new(),
                updated_at: String::new(),
            })
            .await
            .unwrap();
        assert_eq!(deduped.id, "file-1");
        assert_eq!(deduped.name, "aidc_graph.json");
        assert_eq!(
            file_dao
                .find_by_id_or_name("AIDC_GRAPH.JSON")
                .await
                .unwrap()
                .unwrap()
                .id,
            "file-1"
        );
        assert_eq!(file_dao.list(10).await.unwrap().len(), 1);
        assert_eq!(
            file_dao
                .count_by_stored_path("/tmp/workspace_files/abc_graph.json")
                .await
                .unwrap(),
            1
        );
        let deleted = file_dao.delete("file-1").await.unwrap();
        assert!(deleted.is_some());
        assert!(file_dao.list(10).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn artifact_report_chain_attach_and_legacy_fallback() {
        let pool = StoragePool::connect_in_memory().await.unwrap();
        let dao = ArtifactDao::new(&pool);
        let now = now_iso8601();

        let mk_art = |id: &str, sess: Option<&str>, thread: Option<&str>, sym: &str, kind: &str| {
            ArtifactRecord {
                id: id.to_string(),
                session_id: sess.map(ToString::to_string),
                symbol: Some(sym.to_string()),
                kind: kind.to_string(),
                title: id.to_string(),
                content_json: "{}".to_string(),
                markdown_body: None,
                created_at: now.clone(),
                updated_at: now.clone(),
                report_id: None,
                thread_id: thread.map(ToString::to_string),
            }
        };

        let session_dao = SessionDao::new(&pool);
        for sid in ["s1", "s2", "s-legacy"] {
            session_dao
                .create(&SessionRecord {
                    id: sid.to_string(),
                    workspace_id: None,
                    title: sid.to_string(),
                    symbol: Some("NVDA".to_string()),
                    skill_name: None,
                    provider_id: None,
                    status: SessionStatus::Completed.as_str().to_string(),
                    token_budget: 1000,
                    tool_call_budget: 10,
                    tokens_used: 0,
                    tool_calls_used: 0,
                    error_message: None,
                    created_at: now.clone(),
                    updated_at: now.clone(),
                })
                .await
                .unwrap();
        }

        // 1. 多轮同一 thread 下：s1 产生 dataset_ref，s2 产生报告并绑定同线程同标的支撑产物
        dao.save_with_evidence(
            &mk_art("ds-1", Some("s1"), Some("t-1"), "NVDA", "dataset_ref"),
            &[EvidenceRefRecord {
                id: "ev-ds-1".to_string(),
                artifact_id: "ds-1".to_string(),
                symbol: "NVDA".to_string(),
                metric: "close".to_string(),
                value_text: "140.0".to_string(),
                currency: Some("USD".to_string()),
                period: None,
                fiscal_year: None,
                formula: None,
                source: "Mock".to_string(),
                endpoint: "candles".to_string(),
                retrieved_at: now.clone(),
            }],
        )
        .await
        .unwrap();
        dao.save_with_evidence(
            &mk_art("ds-other", Some("s1"), Some("t-1"), "AAPL", "dataset_ref"),
            &[],
        )
        .await
        .unwrap();
        let report = mk_art("rep-1", Some("s2"), Some("t-1"), "NVDA", "research_report");
        dao.save_with_evidence(&report, &[]).await.unwrap();

        let attached = dao
            .attach_supporting_to_report("rep-1", Some("s2"), Some("t-1"), Some("NVDA"))
            .await
            .unwrap();
        assert_eq!(attached, 1);

        let supporting = dao.list_supporting(&report).await.unwrap();
        assert_eq!(supporting.len(), 1);
        assert_eq!(supporting[0].id, "ds-1");

        // 2. 历史老数据：无 report_id，仅靠同 session_id 回退聚合
        dao.save_with_evidence(
            &mk_art("legacy-ds", Some("s-legacy"), None, "MSFT", "dataset_ref"),
            &[],
        )
        .await
        .unwrap();
        let legacy_rep = mk_art(
            "legacy-rep",
            Some("s-legacy"),
            None,
            "MSFT",
            "research_report",
        );
        dao.save_with_evidence(&legacy_rep, &[]).await.unwrap();
        let legacy_sup = dao.list_supporting(&legacy_rep).await.unwrap();
        assert_eq!(legacy_sup.len(), 1);
        assert_eq!(legacy_sup[0].id, "legacy-ds");

        // 3. 批量查询证据与计数
        let ids = vec!["rep-1".to_string(), "ds-1".to_string()];
        let evs = dao.list_evidence_for_artifacts(&ids).await.unwrap();
        assert_eq!(evs.len(), 1);
        let counts = dao.count_evidence_by_artifact().await.unwrap();
        assert_eq!(counts.get("ds-1").copied(), Some(1));
    }
}
