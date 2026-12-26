pub mod backend;
pub mod context;
pub mod events;
pub mod fast_tasks;
pub mod mock_backend;
pub mod models;
pub mod output_store;
mod retry;
pub mod rig_backend;
pub mod runtime;
pub mod schema_adapter;
pub mod skills;
pub mod tools;

pub use backend::{AgentBackend, AgentEventSender};
pub use context::KernelPromptContext;
pub use events::{
    AgentEvent, ApprovalDecision, ApprovalRequest, ArtifactSummary, PlanStep, PlanStepStatus,
    ResearchPlan, StatusNoticeEvent, TokenUsage, ToolCallEvent, ToolResultEvent,
};
pub use fast_tasks::{
    EvidenceExplanationDraft, EvidenceVerificationStatus, WatchlistScanInputItem,
    WatchlistScanNote, audit_artifact_evidences_batch, audit_evidence_record,
    explain_evidence_item, explain_financial_cell, generate_session_title, scan_watchlist_movers,
    summarize_stock_news_batch, try_generate_session_title,
};
pub use mock_backend::{MockAgentBackend, MockFaultMode};
pub use models::{
    AgentError, AgentOutcome, AgentRequest, BudgetPolicy, ConnectionTestReport, LlmProviderConfig,
    LlmProviderKind, LlmProviderProfile, LlmProviderProfileMeta, ModelCapabilityConfig, ModelRole,
    ModelTaskAssignments, ModelTaskBinding, ModelTaskKind, ToolOutput, WorkspaceCommand,
};
pub use output_store::{ToolOutputStore, sha256_hex};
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
            assert_eq!(names.len(), 26);
            assert!(names.contains("list_workspace_files"));
            assert!(names.contains("query_workspace_file"));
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
            CancellationToken::new(),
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
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(scan.len(), 1);
        assert_eq!(scan[0].sentiment, "positive");

        let title = generate_session_title(
            &cfg,
            None,
            "分析英伟达估值与现金流",
            Some("NVDA"),
            CancellationToken::new(),
        )
        .await;
        assert!(title.contains("NVDA"));
    }

    #[tokio::test]
    async fn tool_step_timeout_panic_isolation_and_approval_budget_order() {
        let storage = StoragePool::connect_in_memory().await.unwrap();
        let now = folio_storage::now_iso8601();
        SessionDao::new(&storage)
            .create(&folio_storage::SessionRecord {
                id: "sess-guard-1".to_string(),
                workspace_id: None,
                title: "Guard Test".to_string(),
                symbol: Some("NVDA".to_string()),
                skill_name: None,
                provider_id: Some("mock-demo".to_string()),
                status: SessionStatus::Running.as_str().to_string(),
                token_budget: 100_000,
                tool_call_budget: 10,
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
        let (ws_tx, _ws_rx) = mpsc::unbounded_channel();
        let (evt_tx, mut evt_rx) = mpsc::unbounded_channel();

        let env = Arc::new(ToolRuntimeEnv {
            session_id: "sess-guard-1".to_string(),
            kernel_session_id: "kernel-guard-1".to_string(),
            finance,
            storage: storage.clone(),
            sandbox,
            output_store: Arc::new(ToolOutputStore::default()),
            workspace_tx: ws_tx,
            event_tx: evt_tx,
            cancel: CancellationToken::new(),
            budget: BudgetPolicy {
                step_timeout_secs: 1,
                require_approval_for_writes: true,
                ..BudgetPolicy::default()
            },
            tool_calls_used: Arc::new(AtomicU32::new(0)),
            created_artifact_ids: Arc::new(Mutex::new(Vec::new())),
            approval_gate: Arc::new(RejectAllGate),
            current_plan: Arc::new(Mutex::new(ResearchPlan::default())),
            plan_edited_by_agent: Arc::new(AtomicBool::new(false)),
            session_evidences: Arc::new(Mutex::new(Vec::new())),
        });

        // 1. 写操作被审批拒绝时不扣减 tool_calls_used
        let denied = env
            .execute_tool_json(
                "create_chart",
                serde_json::json!({"symbol": "NVDA"}),
                true,
                |_| Box::pin(async { unreachable!("must not execute denied write op") }),
            )
            .await
            .unwrap_err();
        assert!(denied.contains("denied"));
        assert_eq!(
            env.tool_calls_used
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );

        // 2. 单工具超时触发（step_timeout_secs = 1）
        let timed_out = env
            .execute_tool_json("slow_tool", serde_json::json!({"x": 1}), false, |_| {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    Ok(ToolOutput {
                        summary: "ok".into(),
                        artifact_ids: vec![],
                        evidence: vec![],
                        structured_data: serde_json::Value::Null,
                    })
                })
            })
            .await
            .unwrap_err();
        assert!(timed_out.contains("timed out"));

        // 3. 工具 panic 被 catch_unwind 隔离并落盘审计
        let panicked = env
            .execute_tool_json("panicky_tool", serde_json::json!({"x": 2}), false, |_| {
                Box::pin(async {
                    panic!("simulated tool panic");
                })
            })
            .await
            .unwrap_err();
        assert!(panicked.contains("panicked"));

        let audits = SessionDao::new(&storage)
            .list_tool_audits("sess-guard-1")
            .await
            .unwrap();
        assert!(audits.iter().any(|a| {
            a.tool_name == "slow_tool"
                && a.status == "failed"
                && a.error_summary
                    .as_deref()
                    .is_some_and(|s| s.contains("timed out"))
        }));
        assert!(audits.iter().any(|a| {
            a.tool_name == "panicky_tool"
                && a.status == "failed"
                && a.error_summary
                    .as_deref()
                    .is_some_and(|s| s.contains("panicked"))
        }));

        // 4. 死循环护栏：同一参数失败 2 次后第 3 次直接拦截
        let same_args = serde_json::json!({"bad": true});
        for _ in 0..2 {
            let _ = env
                .execute_tool_json("flaky_tool", same_args.clone(), false, |_| {
                    Box::pin(async { Err("invalid arg".to_string()) })
                })
                .await;
        }
        let blocked = env
            .execute_tool_json("flaky_tool", same_args, false, |_| {
                Box::pin(async {
                    Ok(ToolOutput {
                        summary: "should not run".into(),
                        artifact_ids: vec![],
                        evidence: vec![],
                        structured_data: serde_json::Value::Null,
                    })
                })
            })
            .await
            .unwrap_err();
        assert!(blocked.contains("Loop guard blocked"));

        // 5. 相同只读调用连续成功 3 次后第 4 次拦截
        let ro_args = serde_json::json!({"symbol": "NVDA"});
        for _ in 0..3 {
            env.execute_tool_json("get_quote_mock", ro_args.clone(), false, |_| {
                Box::pin(async {
                    Ok(ToolOutput {
                        summary: "158.37".into(),
                        artifact_ids: vec![],
                        evidence: vec![],
                        structured_data: serde_json::json!({"price": 158.37}),
                    })
                })
            })
            .await
            .unwrap();
        }
        let dup_blocked = env
            .execute_tool_json("get_quote_mock", ro_args, false, |_| {
                Box::pin(async { unreachable!("4th identical read call must be blocked") })
            })
            .await
            .unwrap_err();
        assert!(dup_blocked.contains("Loop guard blocked"));

        let mut loop_notices = 0;
        while let Ok(ev) = evt_rx.try_recv() {
            if let AgentEvent::StatusNotice(n) = ev
                && n.stage == "loop_guard"
            {
                loop_notices += 1;
            }
        }
        assert!(loop_notices >= 2);
        tools::clear_session_guards("sess-guard-1");
    }

    #[tokio::test]
    async fn evidence_reconciliation_detects_conflicts_and_event_pump_coalesces_deltas() {
        let storage = StoragePool::connect_in_memory().await.unwrap();
        let now = folio_storage::now_iso8601();
        SessionDao::new(&storage)
            .create(&folio_storage::SessionRecord {
                id: "sess-reconcile".to_string(),
                workspace_id: None,
                title: "Reconcile Test".to_string(),
                symbol: Some("NVDA".to_string()),
                skill_name: None,
                provider_id: Some("mock-demo".to_string()),
                status: SessionStatus::Running.as_str().to_string(),
                token_budget: 100_000,
                tool_call_budget: 10,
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
        let (ws_tx, _ws_rx) = mpsc::unbounded_channel();
        let (evt_tx, mut evt_rx) = mpsc::unbounded_channel();

        let env = Arc::new(ToolRuntimeEnv {
            session_id: "sess-reconcile".to_string(),
            kernel_session_id: "kernel-reconcile".to_string(),
            finance,
            storage: storage.clone(),
            sandbox,
            output_store: Arc::new(ToolOutputStore::default()),
            workspace_tx: ws_tx,
            event_tx: evt_tx.clone(),
            cancel: CancellationToken::new(),
            budget: BudgetPolicy::default(),
            tool_calls_used: Arc::new(AtomicU32::new(0)),
            created_artifact_ids: Arc::new(Mutex::new(Vec::new())),
            approval_gate: Arc::new(tools::AutoApproveGate),
            current_plan: Arc::new(Mutex::new(ResearchPlan::default())),
            plan_edited_by_agent: Arc::new(AtomicBool::new(false)),
            session_evidences: Arc::new(Mutex::new(vec![tools::make_evidence(
                "NVDA",
                "revenue",
                "130500000000",
                Some("USD".into()),
                Some("FY".into()),
                Some(2025),
                None,
                "FMP",
                "income-statement",
                folio_finance::DataOriginKind::HistoricalFiling,
            )])),
        });

        let report = tools::workspace_tools::run_create_research_report(
            env,
            tools::workspace_tools::CreateResearchReportInput {
                symbol: "NVDA".to_string(),
                title: "NVDA Reconciliation Test".to_string(),
                markdown_body: "Test body".to_string(),
                evidence: Some(vec![
                    tools::workspace_tools::EvidenceItemInput {
                        metric: "revenue".to_string(),
                        value: "$130.50B".to_string(),
                        currency: Some("USD".into()),
                        period: Some("FY".into()),
                        fiscal_year: Some(2025),
                        formula: None,
                        source: None,
                        endpoint: None,
                    },
                    tools::workspace_tools::EvidenceItemInput {
                        metric: "revenue".to_string(),
                        value: "$250.00B".to_string(), // 明显冲突数值
                        currency: Some("USD".into()),
                        period: Some("FY".into()),
                        fiscal_year: Some(2025),
                        formula: None,
                        source: None,
                        endpoint: None,
                    },
                ]),
            },
        )
        .await
        .unwrap();

        assert!(report.summary.contains("conflicts=1"));
        assert!(report.summary.contains("RECONCILIATION WARNING"));
        assert_eq!(
            report.structured_data["reconciliation"]["verified_count"],
            1
        );
        assert_eq!(
            report.structured_data["reconciliation"]["conflicts"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        // 测试 event_pump 微批合并高频 TextDelta 写库而 UI 通道实时收到全量 delta
        struct BurstDeltaBackend;
        #[async_trait::async_trait]
        impl AgentBackend for BurstDeltaBackend {
            async fn start(
                &self,
                request: AgentRequest,
                events: AgentEventSender,
                _cancel: CancellationToken,
            ) -> Result<AgentOutcome, AgentError> {
                for _ in 0..80 {
                    let _ = events.send(AgentEvent::TextDelta("xy".to_string()));
                }
                Ok(AgentOutcome {
                    session_id: request.session_id,
                    final_text: "xy".repeat(80),
                    artifact_ids: vec![],
                    tokens_used: 10,
                    tool_calls_used: 0,
                })
            }
        }

        let runtime = AgentRuntime::new(storage.clone(), SkillsRegistry::load_default(None));
        let outcome = runtime
            .run_session(
                Arc::new(BurstDeltaBackend),
                "burst test".into(),
                Some("NVDA".into()),
                vec![],
                None,
                test_provider_cfg(),
                BudgetPolicy::default(),
                evt_tx,
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let mut ui_deltas = 0usize;
        while let Ok(ev) = evt_rx.try_recv() {
            if matches!(ev, AgentEvent::TextDelta(_)) {
                ui_deltas += 1;
            }
        }
        assert_eq!(ui_deltas, 80);

        let db_events = SessionDao::new(&storage)
            .list_events(&outcome.session_id)
            .await
            .unwrap();
        let db_text_delta_rows = db_events
            .iter()
            .filter(|e| e.event_type == "text_delta")
            .count();
        assert!(
            db_text_delta_rows < 10,
            "expected coalesced delta rows < 10, got {db_text_delta_rows}"
        );
    }

    #[tokio::test]
    async fn fast_tasks_respect_cancellation_tokens() {
        let cfg = test_provider_cfg();
        let cancel = CancellationToken::new();
        cancel.cancel();

        let scan_err = scan_watchlist_movers(
            &cfg,
            None,
            vec![WatchlistScanInputItem {
                symbol: "NVDA".into(),
                display_name: "NVIDIA".into(),
                price_text: "$150".into(),
                change_pct_text: "+1%".into(),
                news_headlines: vec![],
            }],
            cancel.clone(),
        )
        .await
        .unwrap_err();
        assert!(matches!(scan_err, AgentError::Cancelled));

        let cell_err =
            explain_financial_cell(&cfg, None, "NVDA", "Revenue", "FY25", "$130B", "", cancel)
                .await
                .unwrap_err();
        assert!(matches!(cell_err, AgentError::Cancelled));
    }

    #[tokio::test]
    async fn workspace_file_tools_cover_graph_search_all_ops_and_block_arbitrary_paths() {
        let tmp = std::env::temp_dir().join(format!(
            "folio-agent-filetools-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let graph_path = tmp.join("graph.json");
        let graph_json = serde_json::json!({
            "graph_id": "industry-chain:ai-dc",
            "title": "AIDC 产业链研究",
            "slug": "ai-dc",
            "schema_version": "nb_alpha.industry_chain.graph.v2",
            "lifecycle_status": "active",
            "standardized_at": "2026-05-21T15:50:41+08:00",
            "stats": { "node_count": 2, "edge_count": 1, "company_count": 1 },
            "quality": {
                "status": "ready_with_warnings",
                "notices": [
                    { "code": "COMPANY_RELATIONS_REFERENCE_ONLY", "message": "仅表示关联提及" }
                ]
            },
            "research": {
                "coverage_note": "第一批核心节点命中集",
                "window": { "start": "2026-04-19", "end": "2026-07-18" }
            },
            "nodes": [
                {
                    "node_id": "icn_ai_dc_gpu",
                    "display_name": "GPU",
                    "node_type": "Product",
                    "chain_level": "upstream",
                    "industry_chain": ["AI算力/数据中心产业链", "AI服务器硬件"],
                    "company_refs": ["英伟达", "AMD"],
                    "description": "GPU是算力芯片的上游核心环节",
                    "evidence_state": "evidence_backed",
                    "impact_state": { "final_direction_text": "利多", "heat_score": 0.77 },
                    "extra_blob": "x".repeat(400)
                },
                {
                    "node_id": "icn_ai_dc_copper",
                    "display_name": "AI-铜箔",
                    "node_type": "RawMaterial",
                    "chain_level": "upstream",
                    "company_refs": ["铜冠铜箔"],
                    "description": "HVLP4 铜箔价值量说明",
                    "evidence_state": "evidence_backed"
                }
            ],
            "edges": [
                {
                    "edge_id": "ice_gpu_to_chip",
                    "source_node_id": "icn_ai_dc_gpu",
                    "target_node_id": "icn_ai_dc_compute_chip",
                    "relation_type": "upstream_of",
                    "polarity": "positive",
                    "lag_days": 30,
                    "current_impact_weight": 0.55,
                    "evidence_state": "evidence_backed",
                    "description": "GPU是算力芯片的上游组成"
                }
            ]
        });
        let graph_text = serde_json::to_string_pretty(&graph_json).unwrap();
        std::fs::write(&graph_path, &graph_text).unwrap();

        let md_path = tmp.join("notes.md");
        let mut md_lines = vec!["# AI 算力供应链笔记".to_string()];
        for i in 1..=250 {
            md_lines.push(format!(
                "Line {i}: NVDA Blackwell GB200 supply chain item {i} {}",
                "z".repeat(60)
            ));
        }
        let md_text = md_lines.join("\n");
        std::fs::write(&md_path, &md_text).unwrap();

        let storage = StoragePool::connect_in_memory().await.unwrap();
        let dao = folio_storage::WorkspaceFileDao::new(&storage);
        dao.upsert_by_sha256(&folio_storage::WorkspaceFileRecord {
            id: "file-graph-1".to_string(),
            name: "graph.json".to_string(),
            stored_path: graph_path.display().to_string(),
            source_path: None,
            mime_type: "application/json".to_string(),
            extension: "json".to_string(),
            size_bytes: graph_text.len() as i64,
            line_count: graph_text.lines().count() as i64,
            sha256: "sha-graph-1".to_string(),
            schema_hint: Some("nb_alpha.industry_chain.graph.v2".to_string()),
            summary: "AIDC 产业链研究 (2 节点 / 1 边)".to_string(),
            created_at: String::new(),
            updated_at: String::new(),
        })
        .await
        .unwrap();
        dao.upsert_by_sha256(&folio_storage::WorkspaceFileRecord {
            id: "file-md-1".to_string(),
            name: "notes.md".to_string(),
            stored_path: md_path.display().to_string(),
            source_path: None,
            mime_type: "text/markdown".to_string(),
            extension: "md".to_string(),
            size_bytes: md_text.len() as i64,
            line_count: md_text.lines().count() as i64,
            sha256: "sha-md-1".to_string(),
            schema_hint: None,
            summary: "AI 算力供应链笔记".to_string(),
            created_at: String::new(),
            updated_at: String::new(),
        })
        .await
        .unwrap();

        let (ws_tx, _ws_rx) = mpsc::unbounded_channel();
        let (evt_tx, _evt_rx) = mpsc::unbounded_channel();
        let env = Arc::new(ToolRuntimeEnv {
            session_id: "sess-file-tools".to_string(),
            kernel_session_id: "sess-file-tools".to_string(),
            finance: Arc::new(MockFinancialProvider::default()),
            storage: storage.clone(),
            sandbox: Arc::new(
                PythonSandbox::from_data_dir(&tmp, SandboxConfig::default()).unwrap(),
            ),
            output_store: Arc::new(ToolOutputStore::new(tmp.join("outputs"))),
            workspace_tx: ws_tx,
            event_tx: evt_tx,
            cancel: CancellationToken::new(),
            budget: BudgetPolicy::default(),
            tool_calls_used: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            created_artifact_ids: Arc::new(std::sync::Mutex::new(Vec::new())),
            approval_gate: Arc::new(tools::AutoApproveGate),
            current_plan: Arc::new(std::sync::Mutex::new(ResearchPlan {
                goal: "file tools".to_string(),
                task_type: Some("custom".to_string()),
                steps: vec![],
            })),
            plan_edited_by_agent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            session_evidences: Arc::new(std::sync::Mutex::new(Vec::new())),
        });

        // 1. list_workspace_files
        let listed = tools::file_tools::run_list_workspace_files(
            Arc::clone(&env),
            tools::file_tools::ListWorkspaceFilesInput {
                query: Some("graph".to_string()),
            },
        )
        .await
        .unwrap();
        assert_eq!(listed.structured_data["count"], 1);
        assert_eq!(listed.structured_data["files"][0]["name"], "graph.json");

        // 2. info & json_path & json_search on graph.json
        let info_out = tools::file_tools::run_query_workspace_file(
            Arc::clone(&env),
            tools::file_tools::WorkspaceFileQueryInput {
                file_id: "file-graph-1".to_string(),
                op: tools::file_tools::WorkspaceFileQueryOp::Info,
                n: None,
                start: None,
                end: None,
                pattern: None,
                ignore_case: None,
                context_lines: None,
                path: None,
                query: None,
                field: None,
                limit: None,
            },
        )
        .await
        .unwrap();
        let info_res = info_out.structured_data["result"].as_str().unwrap();
        assert!(info_res.contains("nb_alpha.industry_chain.graph.v2"));
        assert!(info_res.contains("COMPANY_RELATIONS_REFERENCE_ONLY"));

        let path_out = tools::file_tools::run_query_workspace_file(
            Arc::clone(&env),
            tools::file_tools::WorkspaceFileQueryInput {
                file_id: "graph.json".to_string(),
                op: tools::file_tools::WorkspaceFileQueryOp::JsonPath,
                n: None,
                start: None,
                end: None,
                pattern: None,
                ignore_case: None,
                context_lines: None,
                path: Some("stats.node_count".to_string()),
                query: None,
                field: None,
                limit: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            path_out.structured_data["result"].as_str().unwrap().trim(),
            "2"
        );

        let search_out = tools::file_tools::run_query_workspace_file(
            Arc::clone(&env),
            tools::file_tools::WorkspaceFileQueryInput {
                file_id: "file-graph-1".to_string(),
                op: tools::file_tools::WorkspaceFileQueryOp::JsonSearch,
                n: None,
                start: None,
                end: None,
                pattern: None,
                ignore_case: None,
                context_lines: None,
                path: None,
                query: Some("英伟达".to_string()),
                field: None,
                limit: Some(10),
            },
        )
        .await
        .unwrap();
        let search_res = search_out.structured_data["result"].as_str().unwrap();
        assert!(search_res.contains("icn_ai_dc_gpu"));
        assert!(search_res.contains("COMPANY_RELATIONS_REFERENCE_ONLY"));
        assert!(!search_res.contains("extra_blob"));

        // 3. head / tail / lines / grep + 12 KiB truncation on notes.md
        let head_out = tools::file_tools::run_query_workspace_file(
            Arc::clone(&env),
            tools::file_tools::WorkspaceFileQueryInput {
                file_id: "notes.md".to_string(),
                op: tools::file_tools::WorkspaceFileQueryOp::Head,
                n: Some(3),
                start: None,
                end: None,
                pattern: None,
                ignore_case: None,
                context_lines: None,
                path: None,
                query: None,
                field: None,
                limit: None,
            },
        )
        .await
        .unwrap();
        assert!(
            head_out.structured_data["result"]
                .as_str()
                .unwrap()
                .contains("1: # AI 算力供应链笔记")
        );

        let tail_out = tools::file_tools::run_query_workspace_file(
            Arc::clone(&env),
            tools::file_tools::WorkspaceFileQueryInput {
                file_id: "notes.md".to_string(),
                op: tools::file_tools::WorkspaceFileQueryOp::Tail,
                n: Some(2),
                start: None,
                end: None,
                pattern: None,
                ignore_case: None,
                context_lines: None,
                path: None,
                query: None,
                field: None,
                limit: None,
            },
        )
        .await
        .unwrap();
        assert!(
            tail_out.structured_data["result"]
                .as_str()
                .unwrap()
                .contains("Line 250")
        );

        let lines_out = tools::file_tools::run_query_workspace_file(
            Arc::clone(&env),
            tools::file_tools::WorkspaceFileQueryInput {
                file_id: "notes.md".to_string(),
                op: tools::file_tools::WorkspaceFileQueryOp::Lines,
                n: None,
                start: Some(2),
                end: Some(200),
                pattern: None,
                ignore_case: None,
                context_lines: None,
                path: None,
                query: None,
                field: None,
                limit: None,
            },
        )
        .await
        .unwrap();
        let lines_res = lines_out.structured_data["result"].as_str().unwrap();
        assert!(lines_res.contains("truncated at 12288 bytes"));

        let grep_out = tools::file_tools::run_query_workspace_file(
            Arc::clone(&env),
            tools::file_tools::WorkspaceFileQueryInput {
                file_id: "notes.md".to_string(),
                op: tools::file_tools::WorkspaceFileQueryOp::Grep,
                n: None,
                start: None,
                end: None,
                pattern: Some("item 42\\b".to_string()),
                ignore_case: Some(true),
                context_lines: Some(1),
                path: None,
                query: None,
                field: None,
                limit: None,
            },
        )
        .await
        .unwrap();
        let grep_res = grep_out.structured_data["result"].as_str().unwrap();
        assert!(grep_res.contains("43: Line 42:"));
        assert!(grep_res.contains("showing 1 of 1 matches"));

        // 4. Reject arbitrary filesystem paths
        let path_err = tools::file_tools::run_query_workspace_file(
            Arc::clone(&env),
            tools::file_tools::WorkspaceFileQueryInput {
                file_id: "../etc/passwd".to_string(),
                op: tools::file_tools::WorkspaceFileQueryOp::Head,
                n: None,
                start: None,
                end: None,
                pattern: None,
                ignore_case: None,
                context_lines: None,
                path: None,
                query: None,
                field: None,
                limit: None,
            },
        )
        .await
        .unwrap_err();
        assert!(path_err.contains("arbitrary filesystem paths are not allowed"));

        // 5. Context injection only when workspace_files is non-empty
        let without_files = context::build_system_preamble_with_context(
            Some("NVDA"),
            &["NVDA".to_string()],
            &[],
            &[],
            None,
            &[],
        );
        assert!(!without_files.contains("Imported local research files"));

        let files = dao.list(10).await.unwrap();
        let with_files = context::build_system_preamble_with_context(
            Some("NVDA"),
            &["NVDA".to_string()],
            &[],
            &[],
            None,
            &files,
        );
        assert!(with_files.contains("Imported local research files"));
        assert!(with_files.contains("graph.json"));

        // 6. MockAgentBackend end-to-end reads imported file when prompt mentions it
        let backend = Arc::new(
            MockAgentBackend::new(
                Arc::new(MockFinancialProvider::default()),
                storage.clone(),
                Arc::new(PythonSandbox::from_data_dir(&tmp, SandboxConfig::default()).unwrap()),
                mpsc::unbounded_channel().0,
            )
            .with_output_store(Arc::new(ToolOutputStore::new(tmp.join("outputs2")))),
        );
        let runtime = AgentRuntime::new(storage, SkillsRegistry::load_default(None));
        let (tx, _rx) = mpsc::unbounded_channel();
        let outcome = runtime
            .run_session(
                backend,
                "请结合导入的 graph.json 产业链图谱分析 NVDA".to_string(),
                Some("NVDA".to_string()),
                vec!["NVDA".to_string()],
                None,
                test_provider_cfg(),
                BudgetPolicy::default(),
                tx,
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert!(outcome.final_text.contains("导入资料检视"));
        assert!(outcome.final_text.contains("graph.json"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
