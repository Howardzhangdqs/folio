pub mod backend;
pub mod context;
pub mod events;
pub mod fast_tasks;
pub mod mock_backend;
pub mod models;
pub mod output_store;
pub mod rig_backend;
pub mod runtime;
pub mod schema_adapter;
pub mod skills;
pub mod tools;

pub use backend::{AgentBackend, AgentEventSender};
pub use context::KernelPromptContext;
pub use events::{
    AgentEvent, ApprovalDecision, ApprovalRequest, ArtifactSummary, PlanStep, PlanStepStatus,
    ResearchPlan, TokenUsage, ToolCallEvent, ToolResultEvent,
};
pub use fast_tasks::{
    EvidenceExplanationDraft, EvidenceVerificationStatus, WatchlistScanInputItem,
    WatchlistScanNote, audit_artifact_evidences_batch, audit_evidence_record,
    explain_evidence_item, explain_financial_cell, generate_session_title, scan_watchlist_movers,
    summarize_stock_news_batch,
};
pub use mock_backend::{MockAgentBackend, MockFaultMode};
pub use models::{
    AgentError, AgentOutcome, AgentRequest, BudgetPolicy, ConnectionTestReport, LlmProviderConfig,
    LlmProviderKind, LlmProviderProfile, LlmProviderProfileMeta, ModelRole, ToolOutput,
    WorkspaceCommand,
};
pub use output_store::ToolOutputStore;
pub use rig_backend::{
    RigBackend, fetch_remote_models, run_lightweight_completion, strip_think_blocks,
    test_provider_connection,
};
pub use runtime::AgentRuntime;
pub use skills::{ResearchSkill, SkillsRegistry};
pub use tools::todo_tools::{build_preset_plan, format_plan_for_prompt};
pub use tools::{TOOL_NAMES, ToolRuntimeEnv, build_rig_tools, validate_tool_registry};

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU32};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use folio_credentials::CredentialRef;
    use folio_finance::MockFinancialProvider;
    use folio_sandbox::{PythonSandbox, RuntimeManager, SandboxConfig};
    use folio_storage::{ArtifactDao, SessionDao, SessionStatus, StoragePool};
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    use super::*;

    fn test_provider_cfg() -> LlmProviderConfig {
        LlmProviderConfig {
            id: "mock-demo".to_string(),
            kind: LlmProviderKind::MockDemo,
            display_name: "Mock Demo".to_string(),
            base_url: None,
            model: "folio-mock-analyst-v1".to_string(),
            credential_ref: CredentialRef::llm_provider("mock-demo").unwrap(),
            anthropic_version: None,
        }
    }

    #[tokio::test]
    async fn registry_has_24_typed_tools_and_8_skills() {
        let storage = StoragePool::connect_in_memory().await.unwrap();
        let finance = Arc::new(MockFinancialProvider::new());
        let sandbox = Arc::new(
            PythonSandbox::new(
                RuntimeManager::default_runtime_dir(),
                SandboxConfig::default(),
            )
            .unwrap(),
        );
        let (ws_tx, _ws_rx) = mpsc::unbounded_channel();
        let (evt_tx, _evt_rx) = mpsc::unbounded_channel();

        let env = Arc::new(ToolRuntimeEnv {
            session_id: "test-sess".to_string(),
            kernel_session_id: "test-kernel-sess".to_string(),
            finance,
            storage,
            sandbox,
            output_store: Arc::new(ToolOutputStore::default()),
            workspace_tx: ws_tx,
            event_tx: evt_tx,
            cancel: CancellationToken::new(),
            budget: BudgetPolicy::default(),
            tool_calls_used: Arc::new(AtomicU32::new(0)),
            created_artifact_ids: Arc::new(Mutex::new(Vec::new())),
            approval_gate: Arc::new(tools::AutoApproveGate),
            current_plan: Arc::new(Mutex::new(ResearchPlan::default())),
            plan_edited_by_agent: Arc::new(AtomicBool::new(false)),
            session_evidences: Arc::new(Mutex::new(Vec::new())),
        });

        for kind in [
            LlmProviderKind::OpenAi,
            LlmProviderKind::Anthropic,
            LlmProviderKind::Gemini,
            LlmProviderKind::DeepSeek,
            LlmProviderKind::Ollama,
        ] {
            let tools = build_rig_tools(Arc::clone(&env), kind);
            let names = validate_tool_registry(&tools).unwrap();
            assert_eq!(names.len(), 24);
            assert!(names.contains("output_query"));
            assert!(names.contains("update_todo_list"));
        }

        let skills = SkillsRegistry::load_default(None);
        assert_eq!(skills.list().len(), 8);
        assert!(skills.get("dcf-valuation").is_some());
        assert!(skills.get("investment-memo").is_some());
        assert!(skills.get("quant-analysis").is_some());
    }

    #[tokio::test]
    async fn headless_end_to_end_research_loop_persists_artifacts_and_evidence() {
        let storage = StoragePool::connect_in_memory().await.unwrap();
        let finance = Arc::new(MockFinancialProvider::new());
        let sandbox = Arc::new(
            PythonSandbox::new(
                RuntimeManager::default_runtime_dir(),
                SandboxConfig::default(),
            )
            .unwrap(),
        );
        let (ws_tx, mut ws_rx) = mpsc::unbounded_channel();
        let (evt_tx, mut evt_rx) = mpsc::unbounded_channel();

        let backend = Arc::new(MockAgentBackend::new(
            finance,
            storage.clone(),
            sandbox,
            ws_tx,
        ));
        let runtime = AgentRuntime::new(storage.clone(), SkillsRegistry::load_default(None));

        let outcome = runtime
            .run_session(
                backend,
                "Analyze NVDA DCF valuation and peer comparison".to_string(),
                Some("NVDA".to_string()),
                vec!["NVDA".into(), "AMD".into(), "TSM".into()],
                Some("dcf-valuation".to_string()),
                test_provider_cfg(),
                BudgetPolicy::default(),
                evt_tx,
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert!(outcome.tool_calls_used >= 7);
        assert!(outcome.artifact_ids.len() >= 4); // dataset_ref, dcf, comparison, chart, research_report

        // 验证事件流落盘与回放
        let events_in_db = SessionDao::new(&storage)
            .list_events(&outcome.session_id)
            .await
            .unwrap();
        assert!(!events_in_db.is_empty());

        let session_row = SessionDao::new(&storage)
            .get(&outcome.session_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            SessionStatus::parse(&session_row.status),
            SessionStatus::Completed
        );

        // 验证至少有一份研报 Artifact 绑定了可审计 EvidenceRef
        let artifacts = ArtifactDao::new(&storage)
            .list_by_symbol("NVDA")
            .await
            .unwrap();
        assert!(artifacts.len() >= 4);
        let report = artifacts
            .iter()
            .find(|a| a.kind == "research_report")
            .unwrap();
        let evs = ArtifactDao::new(&storage)
            .list_evidence(&report.id)
            .await
            .unwrap();
        assert!(!evs.is_empty());

        // 验证发出了 WorkspaceCommand（OpenChart / OpenArtifact）
        let mut commands = Vec::new();
        while let Ok(cmd) = ws_rx.try_recv() {
            commands.push(cmd);
        }
        assert!(
            commands.iter().any(
                |c| matches!(c, WorkspaceCommand::OpenChart { symbol, .. } if symbol == "NVDA")
            )
        );

        let mut received_events = Vec::new();
        while let Ok(ev) = evt_rx.try_recv() {
            received_events.push(ev);
        }
        assert!(
            received_events
                .iter()
                .any(|e| matches!(e, AgentEvent::RunCompleted { .. }))
        );
    }

    #[tokio::test]
    async fn five_fault_scenarios_handle_cancellation_and_recovery() {
        let cases = [
            (MockFaultMode::MidRunCancel, SessionStatus::Cancelled),
            (MockFaultMode::NetworkDrop, SessionStatus::Failed),
            (MockFaultMode::InvalidModelJson, SessionStatus::Failed),
            (MockFaultMode::RateLimited429, SessionStatus::Failed),
            (
                MockFaultMode::ContextOrBudgetExceeded,
                SessionStatus::Failed,
            ),
        ];

        for (fault, expected_status) in cases {
            let storage = StoragePool::connect_in_memory().await.unwrap();
            let finance = Arc::new(MockFinancialProvider::new());
            let sandbox = Arc::new(
                PythonSandbox::new(
                    RuntimeManager::default_runtime_dir(),
                    SandboxConfig::default(),
                )
                .unwrap(),
            );
            let (ws_tx, _ws_rx) = mpsc::unbounded_channel();
            let (evt_tx, _evt_rx) = mpsc::unbounded_channel();

            let mut backend =
                MockAgentBackend::new(finance, storage.clone(), sandbox, ws_tx).with_fault(fault);
            backend.step_delay = Duration::from_millis(2);
            let runtime = AgentRuntime::new(storage.clone(), SkillsRegistry::load_default(None));

            let res = runtime
                .run_session(
                    Arc::new(backend),
                    "Analyze AAPL".to_string(),
                    Some("AAPL".to_string()),
                    vec!["AAPL".into()],
                    None,
                    test_provider_cfg(),
                    BudgetPolicy::default(),
                    evt_tx,
                    CancellationToken::new(),
                )
                .await;

            assert!(res.is_err(), "fault {fault:?} should fail cleanly");
            let sessions = SessionDao::new(&storage).list_recent(1).await.unwrap();
            assert_eq!(SessionStatus::parse(&sessions[0].status), expected_status);
        }
    }

    struct RejectAllGate;

    #[async_trait::async_trait]
    impl tools::ApprovalGate for RejectAllGate {
        async fn request_approval(&self, _req: ApprovalRequest) -> ApprovalDecision {
            ApprovalDecision::Deny
        }
    }

    #[tokio::test]
    async fn workspace_tools_and_sandbox_approval_gate_work() {
        let storage = StoragePool::connect_in_memory().await.unwrap();
        let now = folio_storage::now_iso8601();
        SessionDao::new(&storage)
            .create(&folio_storage::SessionRecord {
                id: "sess-ws-tools".to_string(),
                workspace_id: None,
                title: "Workspace Tools Test".to_string(),
                symbol: Some("NVDA".to_string()),
                skill_name: Some("quant-analysis".to_string()),
                provider_id: Some("mock-demo".to_string()),
                status: SessionStatus::Running.as_str().to_string(),
                token_budget: 120_000,
                tool_call_budget: 24,
                tokens_used: 0,
                tool_calls_used: 0,
                error_message: None,
                created_at: now.clone(),
                updated_at: now,
            })
            .await
            .unwrap();
        folio_storage::WatchlistDao::new(&storage)
            .add_symbol(
                folio_storage::DEFAULT_WATCHLIST_ID,
                "NVDA",
                Some("NVIDIA Corp"),
                Some("NASDAQ"),
            )
            .await
            .unwrap();

        let finance: Arc<dyn folio_finance::FinancialDataProvider> =
            Arc::new(MockFinancialProvider::new());
        let sandbox_cfg = SandboxConfig {
            require_approval: true,
            ..SandboxConfig::default()
        };
        let sandbox = Arc::new(
            PythonSandbox::new(RuntimeManager::default_runtime_dir(), sandbox_cfg).unwrap(),
        );
        let (ws_tx, mut ws_rx) = mpsc::unbounded_channel();
        let (evt_tx, _evt_rx) = mpsc::unbounded_channel();

        let env = Arc::new(ToolRuntimeEnv {
            session_id: "sess-ws-tools".to_string(),
            kernel_session_id: "kernel-ws-tools".to_string(),
            finance,
            storage: storage.clone(),
            sandbox: Arc::clone(&sandbox),
            output_store: Arc::new(ToolOutputStore::default()),
            workspace_tx: ws_tx,
            event_tx: evt_tx,
            cancel: CancellationToken::new(),
            budget: BudgetPolicy::default(),
            tool_calls_used: Arc::new(AtomicU32::new(0)),
            created_artifact_ids: Arc::new(Mutex::new(Vec::new())),
            approval_gate: Arc::new(RejectAllGate),
            current_plan: Arc::new(Mutex::new(ResearchPlan::default())),
            plan_edited_by_agent: Arc::new(AtomicBool::new(false)),
            session_evidences: Arc::new(Mutex::new(Vec::new())),
        });

        // 1. get_watchlist
        let wl_out = tools::workspace_tools::run_get_watchlist(
            Arc::clone(&env),
            tools::workspace_tools::GetWatchlistInput {},
        )
        .await
        .unwrap();
        assert!(wl_out.summary.contains("NVDA"));

        // 2. Deny gate blocks run_python_analysis
        let deny_err = tools::sandbox_tools::run_python_analysis(
            Arc::clone(&env),
            tools::sandbox_tools::RunPythonAnalysisInput {
                title: "Denied Test".to_string(),
                symbol: Some("NVDA".to_string()),
                code: "print('hi')".to_string(),
                rationale: Some("test deny".to_string()),
                save_artifact: None,
                reset_kernel: None,
            },
        )
        .await
        .expect_err("RejectAllGate must block python sandbox execution");
        assert!(deny_err.contains("denied"));

        // 3. With auto-approve and installed runtime, run_python_analysis saves QuantAnalysis artifact
        if sandbox.runtime_status().installed {
            sandbox.update_config(SandboxConfig::default());
            let py_out = tools::sandbox_tools::run_python_analysis(
                Arc::clone(&env),
                tools::sandbox_tools::RunPythonAnalysisInput {
                    title: "NVDA Python Quant Check".to_string(),
                    symbol: Some("NVDA".to_string()),
                    code: r#"
q = folio.get_quote("NVDA")
folio.emit_metrics("Spot Check", {"Price": q["price"]})
folio.emit_series("Curve", ["T0", "T1", "T2"], {"Baseline": [100.0, 105.0, 112.0]})
"#
                    .to_string(),
                    rationale: Some("verify end-to-end persistence".to_string()),
                    save_artifact: None,
                    reset_kernel: None,
                },
            )
            .await
            .unwrap();
            assert_eq!(py_out.artifact_ids.len(), 1);
            let art_id = py_out.artifact_ids[0].clone();

            // 4. list_artifacts & read_artifact
            let list_out = tools::workspace_tools::run_list_artifacts(
                Arc::clone(&env),
                tools::workspace_tools::ListArtifactsInput {
                    symbol: Some("NVDA".to_string()),
                    limit: Some(10),
                },
            )
            .await
            .unwrap();
            assert!(
                list_out.structured_data["artifacts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|a| a["id"] == art_id)
            );

            let read_out = tools::workspace_tools::run_read_artifact(
                Arc::clone(&env),
                tools::workspace_tools::ReadArtifactInput {
                    artifact_id: art_id.clone(),
                },
            )
            .await
            .unwrap();
            assert_eq!(read_out.structured_data["kind"], "quant_analysis");

            let mut cmds = Vec::new();
            while let Ok(c) = ws_rx.try_recv() {
                cmds.push(c);
            }
            assert!(cmds.iter().any(|c| matches!(c, WorkspaceCommand::OpenArtifact { artifact_id, .. } if artifact_id == &art_id)));
        }
    }

    #[test]
    fn system_preamble_includes_kernel_variables_and_release_notice() {
        let live_ctx = KernelPromptContext {
            state: folio_sandbox::KernelStateSnapshot {
                session_id: "conv-1".to_string(),
                alive: true,
                busy: false,
                cell_index: 2,
                memory_bytes: 128 * 1024 * 1024,
                memory_limit_mb: 1024,
                variables: vec![folio_sandbox::KernelVariableSummary {
                    name: "returns_df".to_string(),
                    type_name: "DataFrame".to_string(),
                    shape: Some("251x5".to_string()),
                    columns: vec!["NVDA".to_string(), "AAPL".to_string()],
                    approx_bytes: Some(10_240),
                }],
                warning: None,
                last_release: None,
            },
            pending_release: None,
        };
        let active_preamble = context::build_system_preamble_with_kernel(
            Some("NVDA"),
            &["NVDA".to_string()],
            None,
            Some(&live_ctx),
        );
        assert!(active_preamble.contains("returns_df"));
        assert!(active_preamble.contains("128.0 / 1024 MB"));

        let released_ctx = KernelPromptContext {
            state: folio_sandbox::KernelStateSnapshot {
                session_id: "conv-1".to_string(),
                alive: false,
                busy: false,
                cell_index: 0,
                memory_bytes: 0,
                memory_limit_mb: 1024,
                variables: Vec::new(),
                warning: None,
                last_release: None,
            },
            pending_release: Some(folio_sandbox::KernelReleaseNotice {
                reason: folio_sandbox::KernelReleaseReason::ManualUserRelease,
                detail: "用户手动释放内核".to_string(),
                released_at_unix_ms: 1_700_000_000_000,
                previous_variables: vec!["returns_df".to_string(), "mc_paths".to_string()],
            }),
        };
        let released_preamble = context::build_system_preamble_with_kernel(
            Some("NVDA"),
            &["NVDA".to_string()],
            None,
            Some(&released_ctx),
        );
        assert!(released_preamble.contains("[SYSTEM NOTICE — Python Sandbox Kernel Released]"));
        assert!(released_preamble.contains("manual_user_release"));
        assert!(released_preamble.contains("returns_df, mc_paths"));
    }

    #[tokio::test]
    async fn oversized_tool_output_offloads_to_disk_and_output_query_inspects_all_ops() {
        let storage = StoragePool::connect_in_memory().await.unwrap();
        let now = folio_storage::now_iso8601();
        SessionDao::new(&storage)
            .create(&folio_storage::SessionRecord {
                id: "sess-offload".to_string(),
                workspace_id: None,
                title: "Offload Test".to_string(),
                symbol: Some("NVDA".to_string()),
                skill_name: None,
                provider_id: Some("mock-demo".to_string()),
                status: SessionStatus::Running.as_str().to_string(),
                token_budget: 400_000,
                tool_call_budget: 32,
                tokens_used: 0,
                tool_calls_used: 0,
                error_message: None,
                created_at: now.clone(),
                updated_at: now,
            })
            .await
            .unwrap();

        let finance: Arc<dyn folio_finance::FinancialDataProvider> =
            Arc::new(MockFinancialProvider::new());
        let sandbox = Arc::new(
            PythonSandbox::new(
                RuntimeManager::default_runtime_dir(),
                SandboxConfig::default(),
            )
            .unwrap(),
        );
        let out_dir = std::env::temp_dir().join(format!(
            "folio-test-outputs-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let output_store = Arc::new(ToolOutputStore::new(out_dir.clone()));
        let (ws_tx, _ws_rx) = mpsc::unbounded_channel();
        let (evt_tx, _evt_rx) = mpsc::unbounded_channel();

        let env = Arc::new(ToolRuntimeEnv {
            session_id: "sess-offload".to_string(),
            kernel_session_id: "conv-offload-a".to_string(),
            finance,
            storage: storage.clone(),
            sandbox: Arc::clone(&sandbox),
            output_store: Arc::clone(&output_store),
            workspace_tx: ws_tx.clone(),
            event_tx: evt_tx.clone(),
            cancel: CancellationToken::new(),
            budget: BudgetPolicy::default(),
            tool_calls_used: Arc::new(AtomicU32::new(0)),
            created_artifact_ids: Arc::new(Mutex::new(Vec::new())),
            approval_gate: Arc::new(tools::AutoApproveGate),
            current_plan: Arc::new(Mutex::new(ResearchPlan::default())),
            plan_edited_by_agent: Arc::new(AtomicBool::new(false)),
            session_evidences: Arc::new(Mutex::new(Vec::new())),
        });

        // 构造超过 12 KiB 的 200 根模拟 K 线产物（含中文备注测试 UTF-8 截断安全）
        let candles: Vec<serde_json::Value> = (0..200)
            .map(|i| {
                serde_json::json!({
                    "date": format!("2026-01-{:02}", (i % 28) + 1),
                    "open": 100.0 + i as f64,
                    "high": 105.0 + i as f64,
                    "low": 98.0 + i as f64,
                    "close": 102.5 + i as f64,
                    "volume": 1_000_000 + i * 1000,
                    "note": "中文测试行情备注信息校验UTF8截断边界"
                })
            })
            .collect();
        let art_id = env
            .persist_artifact(
                Some("NVDA"),
                folio_storage::ArtifactKind::DatasetRef,
                "NVDA Historical Candles (200 bars)",
                serde_json::json!({
                    "symbol": "NVDA",
                    "count": 200,
                    "candles": candles,
                }),
                None,
                &[],
            )
            .await
            .unwrap();

        // 1. 通过统一包装器调用 read_artifact，验证自动落盘为 out-1 且预览紧缩
        let read_out = env
            .execute_tool_json(
                "read_artifact",
                serde_json::json!({ "artifact_id": &art_id }),
                false,
                {
                    let env = Arc::clone(&env);
                    move |raw| {
                        Box::pin(async move {
                            let input: tools::workspace_tools::ReadArtifactInput =
                                serde_json::from_value(raw).map_err(|e| e.to_string())?;
                            tools::workspace_tools::run_read_artifact(env, input).await
                        })
                    }
                },
            )
            .await
            .unwrap();

        assert_eq!(read_out.structured_data["stored_output"], true);
        assert_eq!(read_out.structured_data["ref"], "out-1");
        let preview = read_out.structured_data["preview"].as_str().unwrap();
        assert!(preview.contains("[STORED OUTPUT ref=\"out-1\""));
        assert!(preview.len() < 3000);

        // 同会话同内容再次读取，幂等复用 out-1
        let read_again = env
            .execute_tool_json(
                "read_artifact",
                serde_json::json!({ "artifact_id": &art_id }),
                false,
                {
                    let env = Arc::clone(&env);
                    move |raw| {
                        Box::pin(async move {
                            let input: tools::workspace_tools::ReadArtifactInput =
                                serde_json::from_value(raw).map_err(|e| e.to_string())?;
                            tools::workspace_tools::run_read_artifact(env, input).await
                        })
                    }
                },
            )
            .await
            .unwrap();
        assert_eq!(read_again.structured_data["ref"], "out-1");

        // 2. output_query 六算子逐一验证
        let run_q = |args: serde_json::Value, target_env: Arc<ToolRuntimeEnv>| async move {
            let input: tools::output_query_tools::OutputQueryInput =
                serde_json::from_value(args).unwrap();
            tools::output_query_tools::run_output_query(target_env, input).await
        };

        let wc = run_q(
            serde_json::json!({ "ref": "out-1", "op": "wc" }),
            Arc::clone(&env),
        )
        .await
        .unwrap();
        assert!(
            wc.structured_data["result"]
                .as_str()
                .unwrap()
                .contains("ref=out-1")
        );

        let head = run_q(
            serde_json::json!({ "ref": "out-1", "op": "head", "n": 10 }),
            Arc::clone(&env),
        )
        .await
        .unwrap();
        assert!(
            head.structured_data["result"]
                .as_str()
                .unwrap()
                .contains("1: {")
        );

        let tail = run_q(
            serde_json::json!({ "ref": "out-1", "op": "tail", "n": 25 }),
            Arc::clone(&env),
        )
        .await
        .unwrap();
        let tail_text = tail.structured_data["result"].as_str().unwrap();
        assert!(tail_text.contains("updated_at"));
        assert!(tail_text.contains("301.5"));

        let lines = run_q(
            serde_json::json!({ "ref": "out-1", "op": "lines", "start": 1, "end": 12 }),
            Arc::clone(&env),
        )
        .await
        .unwrap();
        assert!(
            lines.structured_data["result"]
                .as_str()
                .unwrap()
                .contains("12:")
        );

        let grep = run_q(
            serde_json::json!({ "ref": "out-1", "op": "grep", "pattern": "301\\.5" }),
            Arc::clone(&env),
        )
        .await
        .unwrap();
        let grep_text = grep.structured_data["result"].as_str().unwrap();
        assert!(grep_text.contains("301.5"));
        assert!(grep_text.contains("of 1 matches"));

        let jp = run_q(
            serde_json::json!({ "ref": "out-1", "op": "json_path", "path": "content.candles.199" }),
            Arc::clone(&env),
        )
        .await
        .unwrap();
        assert!(
            jp.structured_data["result"]
                .as_str()
                .unwrap()
                .contains("301.5")
        );

        // 3. 跨会话严格隔离验证
        let other_env = Arc::new(ToolRuntimeEnv {
            kernel_session_id: "conv-offload-b".to_string(),
            session_id: "sess-offload".to_string(),
            finance: Arc::clone(&env.finance),
            storage,
            sandbox,
            output_store: Arc::clone(&output_store),
            workspace_tx: ws_tx,
            event_tx: evt_tx,
            cancel: CancellationToken::new(),
            budget: BudgetPolicy::default(),
            tool_calls_used: Arc::new(AtomicU32::new(0)),
            created_artifact_ids: Arc::new(Mutex::new(Vec::new())),
            approval_gate: Arc::new(tools::AutoApproveGate),
            current_plan: Arc::new(Mutex::new(ResearchPlan::default())),
            plan_edited_by_agent: Arc::new(AtomicBool::new(false)),
            session_evidences: Arc::new(Mutex::new(Vec::new())),
        });
        let cross_err = run_q(serde_json::json!({ "ref": "out-1", "op": "wc" }), other_env)
            .await
            .expect_err("out-1 must be strictly isolated per conversation");
        assert!(cross_err.contains("unknown stored-output ref"));

        let _ = std::fs::remove_dir_all(&out_dir);
    }

    #[tokio::test]
    async fn preset_plan_routing_and_editable_todo_tool_work() {
        let dcf_plan = build_preset_plan(Some("dcf-valuation"), "评估 AAPL 合理估值", Some("AAPL"));
        assert_eq!(dcf_plan.task_type.as_deref(), Some("DCF 估值"));
        assert_eq!(dcf_plan.steps.len(), 4);
        assert_eq!(dcf_plan.steps[0].status, PlanStepStatus::InProgress);
        assert_eq!(dcf_plan.steps[1].status, PlanStepStatus::Pending);

        let auto_quant = build_preset_plan(None, "使用 Python 蒙特卡洛模拟相关性", Some("NVDA"));
        assert_eq!(auto_quant.task_type.as_deref(), Some("定量建模"));
        assert!(!auto_quant.steps.is_empty());

        let storage = StoragePool::connect_in_memory().await.unwrap();
        let finance = Arc::new(MockFinancialProvider::new());
        let sandbox = Arc::new(
            PythonSandbox::new(
                RuntimeManager::default_runtime_dir(),
                SandboxConfig::default(),
            )
            .unwrap(),
        );
        let (ws_tx, _ws_rx) = mpsc::unbounded_channel();
        let (evt_tx, mut evt_rx) = mpsc::unbounded_channel();

        let env = Arc::new(ToolRuntimeEnv {
            session_id: "sess-todo".to_string(),
            kernel_session_id: "kernel-todo".to_string(),
            finance,
            storage,
            sandbox,
            output_store: Arc::new(ToolOutputStore::default()),
            workspace_tx: ws_tx,
            event_tx: evt_tx,
            cancel: CancellationToken::new(),
            budget: BudgetPolicy::default(),
            tool_calls_used: Arc::new(AtomicU32::new(0)),
            created_artifact_ids: Arc::new(Mutex::new(Vec::new())),
            approval_gate: Arc::new(tools::AutoApproveGate),
            current_plan: Arc::new(Mutex::new(dcf_plan)),
            plan_edited_by_agent: Arc::new(AtomicBool::new(false)),
            session_evidences: Arc::new(Mutex::new(Vec::new())),
        });

        let out = tools::todo_tools::run_update_todo_list(
            Arc::clone(&env),
            tools::todo_tools::UpdateTodoListInput {
                goal: None,
                steps: vec![
                    tools::todo_tools::TodoItemInput {
                        id: Some("step-1".into()),
                        title: "收集 AAPL 财报与现金流数据".into(),
                        status: "done".into(),
                        detail: Some("FCFE 基准已确认".into()),
                    },
                    tools::todo_tools::TodoItemInput {
                        id: None,
                        title: "补充银行/金融股资本约束校验".into(),
                        status: "in_progress".into(),
                        detail: None,
                    },
                    tools::todo_tools::TodoItemInput {
                        id: Some("step-3".into()),
                        title: "历史同行对比".into(),
                        status: "skipped".into(),
                        detail: Some("用户聚焦绝对估值".into()),
                    },
                ],
            },
        )
        .await
        .unwrap();

        assert!(out.summary.contains("2/3"));
        assert!(
            env.plan_edited_by_agent
                .load(std::sync::atomic::Ordering::SeqCst)
        );
        let evt = evt_rx.try_recv().expect("PlanUpdated event emitted");
        match evt {
            AgentEvent::PlanUpdated(plan) => {
                assert_eq!(plan.task_type.as_deref(), Some("DCF 估值"));
                assert_eq!(plan.steps.len(), 3);
                assert_eq!(plan.steps[0].status, PlanStepStatus::Done);
                assert_eq!(plan.steps[1].status, PlanStepStatus::InProgress);
                assert_eq!(plan.steps[2].status, PlanStepStatus::Skipped);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn strip_think_blocks_removes_reasoning_tags_cleanly() {
        let raw = "<think>内部推演过程\n第二行</think>\n\n**核心结论**：营收同比增长 38%。";
        assert_eq!(strip_think_blocks(raw), "**核心结论**：营收同比增长 38%。");

        let plain = "无思考标签的普通输出";
        assert_eq!(strip_think_blocks(plain), "无思考标签的普通输出");
    }

    #[tokio::test]
    async fn fast_tasks_evidence_audit_and_watchlist_scan_work_offline() {
        let cfg = test_provider_cfg();
        let ev_fact = folio_storage::EvidenceRefRecord {
            id: "ev-fact-1".to_string(),
            artifact_id: "art-1".to_string(),
            symbol: "NVDA".to_string(),
            metric: "revenue".to_string(),
            value_text: "130.50B".to_string(),
            currency: Some("USD".to_string()),
            period: Some("FY2025".to_string()),
            fiscal_year: Some(2025),
            formula: None,
            source: "Financial Modeling Prep".to_string(),
            endpoint: "income-statement".to_string(),
            retrieved_at: "2026-12-09T02:00:00Z".to_string(),
        };
        let ev_calc = folio_storage::EvidenceRefRecord {
            id: "ev-calc-1".to_string(),
            artifact_id: "art-1".to_string(),
            symbol: "NVDA".to_string(),
            metric: "DCF Intrinsic Value".to_string(),
            value_text: "$152.40".to_string(),
            currency: Some("USD".to_string()),
            period: Some("10Y".to_string()),
            fiscal_year: None,
            formula: Some("sum(PV(FCF)) + PV(TV)".to_string()),
            source: "Folio DCF Engine".to_string(),
            endpoint: "calculate_dcf".to_string(),
            retrieved_at: "2026-12-09T02:00:00Z".to_string(),
        };
        let ev_synth = folio_storage::EvidenceRefRecord {
            id: "ev-synth-1".to_string(),
            artifact_id: "art-1".to_string(),
            symbol: "NVDA".to_string(),
            metric: "Custom Margin".to_string(),
            value_text: "74.0%".to_string(),
            currency: None,
            period: Some("FY2025".to_string()),
            fiscal_year: Some(2025),
            formula: None,
            source: "Agent Synthesis".to_string(),
            endpoint: "research-synthesis".to_string(),
            retrieved_at: "2026-12-09T02:00:00Z".to_string(),
        };

        assert_eq!(
            audit_evidence_record(&ev_fact).0,
            EvidenceVerificationStatus::VerifiedFact
        );
        assert_eq!(
            audit_evidence_record(&ev_calc).0,
            EvidenceVerificationStatus::DeterministicCalc
        );
        assert_eq!(
            audit_evidence_record(&ev_synth).0,
            EvidenceVerificationStatus::NeedsReview
        );

        let batch = audit_artifact_evidences_batch(
            &cfg,
            None,
            &[ev_fact, ev_calc, ev_synth],
            "NVDA 深度估值报告",
        )
        .await;
        assert_eq!(batch.len(), 3);
        for item in batch {
            let draft = item.unwrap();
            assert!(draft.explanation_markdown.contains("口径与含义"));
        }

        let scan = scan_watchlist_movers(
            &cfg,
            None,
            vec![WatchlistScanInputItem {
                symbol: "NVDA".to_string(),
                display_name: "NVIDIA".to_string(),
                price_text: "$140.50".to_string(),
                change_pct_text: "+2.45%".to_string(),
                news_headlines: vec!["Data center demand remains strong".to_string()],
            }],
        )
        .await;
        assert_eq!(scan.len(), 1);
        assert_eq!(scan[0].sentiment, "positive");

        let title =
            generate_session_title(&cfg, None, "分析英伟达估值与现金流", Some("NVDA")).await;
        assert!(title.contains("NVDA"));
    }
}
