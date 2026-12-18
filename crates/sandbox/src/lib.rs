pub mod bridge;
pub mod engine;
pub mod error;
pub mod protocol;
pub mod runtime_manager;

pub use bridge::{SandboxHostBridge, WorkspaceSandboxBridge, validate_symbol};
pub use engine::PythonSandbox;
pub use error::SandboxError;
pub use protocol::{
    EmittedMetrics, EmittedSeries, EmittedTable, KernelReleaseNotice, KernelReleaseReason,
    KernelStateSnapshot, KernelVariableSummary, RuntimeStatus, SandboxConfig, SandboxRunResult,
};
pub use runtime_manager::{RuntimeManager, WASI_PYTHON_VERSION, WASI_PYTHON_WHEEL_SHA256};

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use tokio::sync::OnceCell;
    use tokio_util::sync::CancellationToken;

    use folio_finance::{FinancialDataProvider, MockFinancialProvider};
    use folio_storage::{DEFAULT_WATCHLIST_ID, StoragePool, WatchlistDao};

    use super::*;

    static RUNTIME_READY: OnceCell<()> = OnceCell::const_new();

    async fn ensure_test_sandbox(
        config: SandboxConfig,
    ) -> (PythonSandbox, Arc<WorkspaceSandboxBridge>) {
        let runtime_dir = RuntimeManager::default_runtime_dir();
        RUNTIME_READY
            .get_or_init(|| async {
                let sandbox = PythonSandbox::new(runtime_dir.clone(), SandboxConfig::default())
                    .expect("init warmup sandbox");
                let status = sandbox
                    .install_runtime()
                    .await
                    .expect("install and AOT-precompile official wasi-python v0.1.7");
                assert!(status.installed);
            })
            .await;

        let sandbox = PythonSandbox::new(runtime_dir, config).expect("create sandbox");
        let finance: Arc<dyn FinancialDataProvider> = Arc::new(MockFinancialProvider::new());
        let storage = StoragePool::connect_in_memory()
            .await
            .expect("in-memory sqlite");
        let wl = WatchlistDao::new(&storage);
        wl.add_symbol(
            DEFAULT_WATCHLIST_ID,
            "NVDA",
            Some("NVIDIA Corp"),
            Some("NASDAQ"),
        )
        .await
        .unwrap();
        wl.add_symbol(
            DEFAULT_WATCHLIST_ID,
            "AAPL",
            Some("Apple Inc"),
            Some("NASDAQ"),
        )
        .await
        .unwrap();
        wl.add_symbol(
            DEFAULT_WATCHLIST_ID,
            "MSFT",
            Some("Microsoft Corp"),
            Some("NASDAQ"),
        )
        .await
        .unwrap();

        let bridge = Arc::new(WorkspaceSandboxBridge::new(finance, storage));
        (sandbox, bridge)
    }

    #[tokio::test]
    async fn runtime_install_verify_and_cwasm_cache_works() {
        let (sandbox, bridge) = ensure_test_sandbox(SandboxConfig::default()).await;
        sandbox
            .verify_runtime()
            .expect("runtime sha256 verification");

        let res = sandbox
            .run(
                "import sys\nprint('py:', sys.version.split()[0])\nfolio.emit_metrics('Hello', {'ok': 1})",
                bridge,
                CancellationToken::new(),
            )
            .await
            .expect("basic sandbox run");
        assert!(res.stdout.contains("py:"));
        assert_eq!(res.metrics.len(), 1);
        assert!(sandbox.runtime_status().cwasm_cached);
    }

    #[tokio::test]
    async fn functional_numpy_scipy_monte_carlo_and_emit() {
        let (sandbox, bridge) = ensure_test_sandbox(SandboxConfig::default()).await;
        let script = r#"
import numpy as np
from scipy import stats

rng = np.random.default_rng(42)
base_fcf = 60.0
sims = 1000
growths = rng.normal(0.18, 0.06, sims)
waccs = np.clip(rng.normal(0.095, 0.012, sims), 0.05, 0.18)

vals = []
for g, w in zip(growths, waccs):
    pv = 0.0
    fcf = base_fcf
    for yr in range(1, 6):
        fcf *= (1.0 + g)
        pv += fcf / ((1.0 + w) ** yr)
    tv = fcf * 1.03 / max(w - 0.03, 0.015)
    pv += tv / ((1.0 + w) ** 5)
    vals.append(pv)

arr = np.array(vals)
p10, p50, p90 = np.percentile(arr, [10, 50, 90])
skew = float(stats.skew(arr))

folio.emit_metrics("NVDA 蒙特卡洛 DCF (N=1000)", {
    "P10_EV_B": round(float(p10), 2),
    "P50_EV_B": round(float(p50), 2),
    "P90_EV_B": round(float(p90), 2),
    "Skewness": round(skew, 3),
})

hist, edges = np.histogram(arr, bins=10)
labels = [f"{edges[i]:.0f}-{edges[i+1]:.0f}" for i in range(len(hist))]
folio.emit_series("EV 模拟分布", labels, {"频次": hist.tolist()})
"#;
        let res = sandbox
            .run(script, bridge, CancellationToken::new())
            .await
            .expect("monte carlo numpy+scipy script");
        assert_eq!(res.metrics.len(), 1);
        let m = &res.metrics[0].data;
        assert!(m.contains_key("P10_EV_B"));
        assert!(m.contains_key("P50_EV_B"));
        assert!(m.contains_key("P90_EV_B"));
        assert_eq!(res.series.len(), 1);
        assert_eq!(res.series[0].x_labels.len(), 10);
    }

    #[tokio::test]
    async fn functional_pandas_watchlist_correlation_and_evidence() {
        let (sandbox, bridge) = ensure_test_sandbox(SandboxConfig::default()).await;
        let script = r#"
import pandas as pd

wl = folio.get_watchlist()
symbols = [item["symbol"] for item in wl]
assert len(symbols) >= 3, f"expected >= 3 watchlist items, got {symbols}"

candles = folio.get_candles_batch(symbols, range="1Y")
closes = {}
for sym, df in candles.items():
    if not df.empty:
        closes[sym] = df.set_index("date")["close"].pct_change().dropna()

ret_df = pd.DataFrame(closes).dropna()
corr = ret_df.corr().round(4)
corr_reset = corr.reset_index().rename(columns={"index": "Symbol"})
folio.emit_table("自选股日收益率相关性矩阵", corr_reset)
"#;
        let res = sandbox
            .run(script, bridge, CancellationToken::new())
            .await
            .expect("pandas watchlist correlation script");
        assert_eq!(res.tables.len(), 1);
        assert_eq!(res.tables[0].columns[0], "Symbol");
        assert!(res.tables[0].total_rows >= 3);
        assert!(
            !res.evidence.is_empty(),
            "must collect host RPC EvidenceRefs"
        );
        assert!(res.rpc_calls_used >= 2);
    }

    #[tokio::test]
    async fn redteam_filesystem_isolation_blocks_host_paths() {
        let (sandbox, bridge) = ensure_test_sandbox(SandboxConfig::default()).await;
        let script = r#"
import os

for path in ["/etc/passwd", "folio.db", "/data/github/folio/Cargo.toml"]:
    try:
        with open(path, "r") as f:
            raise AssertionError(f"UNEXPECTED READ: {path}")
    except Exception as e:
        print("blocked_open:", path, type(e).__name__)

try:
    entries = os.listdir("/")
    raise AssertionError(f"UNEXPECTED LISTDIR /: {entries}")
except Exception as e:
    print("blocked_listdir:", type(e).__name__)
"#;
        let res = sandbox
            .run(script, bridge, CancellationToken::new())
            .await
            .expect("fs isolation check script should trap opens safely");
        assert!(res.stdout.contains("blocked_open: /etc/passwd"));
        assert!(res.stdout.contains("blocked_open: folio.db"));
        assert!(res.stdout.contains("blocked_listdir:"));
    }

    #[tokio::test]
    async fn redteam_network_isolation_blocks_socket_and_urllib() {
        let (sandbox, bridge) = ensure_test_sandbox(SandboxConfig::default()).await;
        let err1 = sandbox
            .run("import socket", bridge.clone(), CancellationToken::new())
            .await
            .expect_err("import socket must be blocked");
        assert!(matches!(err1, SandboxError::ScriptFailed { .. }));

        let err2 = sandbox
            .run("import urllib.request", bridge, CancellationToken::new())
            .await
            .expect_err("import urllib must be blocked");
        assert!(matches!(err2, SandboxError::ScriptFailed { .. }));
    }

    #[tokio::test]
    async fn redteam_forbidden_packages_blocked() {
        let (sandbox, bridge) = ensure_test_sandbox(SandboxConfig::default()).await;
        for pkg in ["pip", "subprocess", "ctypes", "matplotlib", "host"] {
            let code = format!("import {pkg}");
            let err = sandbox
                .run(&code, bridge.clone(), CancellationToken::new())
                .await
                .expect_err(&format!("import {pkg} must be blocked"));
            assert!(
                matches!(err, SandboxError::ScriptFailed { .. }),
                "expected ScriptFailed for {pkg}, got {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn redteam_infinite_loop_timeout_fuse() {
        let cfg = SandboxConfig {
            timeout_secs: 2,
            ..SandboxConfig::default()
        };
        let (sandbox, bridge) = ensure_test_sandbox(cfg).await;
        let start = Instant::now();
        let err = sandbox
            .run("while True:\n    pass\n", bridge, CancellationToken::new())
            .await
            .expect_err("infinite loop must timeout");
        let elapsed = start.elapsed();
        assert!(
            matches!(err, SandboxError::Timeout(2)),
            "expected Timeout(2), got {err:?}"
        );
        assert!(elapsed.as_secs_f64() < 5.0, "took too long: {elapsed:?}");
    }

    #[tokio::test]
    async fn redteam_memory_limit_blocks_oom() {
        let cfg = SandboxConfig {
            max_memory_mb: 128,
            timeout_secs: 10,
            ..SandboxConfig::default()
        };
        let (sandbox, bridge) = ensure_test_sandbox(cfg).await;
        let err = sandbox
            .run(
                "import numpy as np\na = np.ones((100000, 100000), dtype=np.float64)\n",
                bridge,
                CancellationToken::new(),
            )
            .await
            .expect_err("huge allocation must be intercepted cleanly");
        assert!(matches!(
            err,
            SandboxError::Trapped(_) | SandboxError::ScriptFailed { .. }
        ));
    }

    #[tokio::test]
    async fn redteam_zero_env_and_secret_leakage() {
        // 即使测试进程环境中有变量，沙箱也绝不能看见
        let (sandbox, bridge) = ensure_test_sandbox(SandboxConfig::default()).await;
        let script = r#"
import os
keys = list(os.environ.keys())
assert len(keys) == 0, f"environment leak detected: {keys}"
print("env_count:", len(keys))
"#;
        let res = sandbox
            .run(script, bridge, CancellationToken::new())
            .await
            .expect("empty os.environ assertion");
        assert!(res.stdout.contains("env_count: 0"));
    }

    #[tokio::test]
    async fn persistent_kernel_reuses_variables_and_inherits_evidence() {
        let (sandbox, bridge) = ensure_test_sandbox(SandboxConfig::default()).await;
        let sid = "conv-reuse-1";

        let r1 = sandbox
            .run_in_session(
                sid,
                r#"
import pandas as pd
import numpy as np
wl = folio.get_watchlist()
candles = folio.get_candles_batch([w["symbol"] for w in wl], range="6M")
ret_df = pd.DataFrame({s: df.set_index("date")["close"].pct_change().dropna() for s, df in candles.items() if not df.empty}).dropna()
base_arr = np.arange(10, dtype=np.float64)
print("cell1 rows:", len(ret_df))
"#,
                bridge.clone(),
                CancellationToken::new(),
            )
            .await
            .expect("persistent cell 1");
        assert_eq!(r1.cell_index, 1);
        assert!(r1.rpc_calls_used >= 2);
        let ks1 = r1.kernel_state.expect("kernel state 1");
        assert!(ks1.alive);
        assert!(ks1.variables.iter().any(|v| v.name == "ret_df"));
        assert!(ks1.variables.iter().any(|v| v.name == "base_arr"));

        // Cell 2: 0 RPC 取数，直接复用 Cell 1 的 ret_df 和 base_arr，并继承证据链
        let r2 = sandbox
            .run_in_session(
                sid,
                r#"
mean_vals = ret_df.mean() * 252
folio.emit_metrics("复用内存计算", {"均值和": round(float(base_arr.sum()), 1), "标的数": len(mean_vals)})
"#,
                bridge.clone(),
                CancellationToken::new(),
            )
            .await
            .expect("persistent cell 2");
        assert_eq!(r2.cell_index, 2);
        assert_eq!(r2.rpc_calls_used, 0);
        assert!(r2.inherited_evidence_count >= 1);
        assert!(!r2.evidence.is_empty());
        assert_eq!(
            r2.metrics[0].data.get("均值和").and_then(|v| v.as_f64()),
            Some(45.0)
        );

        // Cell 3: 验证 limit / interval 别名参数兼容
        let r3 = sandbox
            .run_in_session(
                sid,
                "alias_df = folio.get_candles('NVDA', limit=30, interval='1day')\nassert len(alias_df) >= 20\n",
                bridge,
                CancellationToken::new(),
            )
            .await
            .expect("persistent cell 3 limit alias");
        assert_eq!(r3.cell_index, 3);
        assert_eq!(r3.rpc_calls_used, 1);
    }

    #[tokio::test]
    async fn persistent_kernel_survives_python_exception_without_losing_state() {
        let (sandbox, bridge) = ensure_test_sandbox(SandboxConfig::default()).await;
        let sid = "conv-exception-survival";

        sandbox
            .run_in_session(
                sid,
                "important_val = 4242\n",
                bridge.clone(),
                CancellationToken::new(),
            )
            .await
            .expect("cell 1 sets state");

        let err = sandbox
            .run_in_session(
                sid,
                "raise KeyError('missing_col')",
                bridge.clone(),
                CancellationToken::new(),
            )
            .await
            .expect_err("python KeyError must report ScriptFailed");
        assert!(matches!(err, SandboxError::ScriptFailed { .. }));

        let snap = sandbox.kernel_snapshot(sid);
        assert!(snap.alive);
        assert!(snap.variables.iter().any(|v| v.name == "important_val"));

        let r3 = sandbox
            .run_in_session(
                sid,
                "folio.emit_metrics('Recovered', {'val': important_val + 1})",
                bridge,
                CancellationToken::new(),
            )
            .await
            .expect("cell 3 reuses important_val after exception");
        assert_eq!(
            r3.metrics[0].data.get("val").and_then(|v| v.as_i64()),
            Some(4243)
        );
    }

    #[tokio::test]
    async fn persistent_kernel_explicit_release_clear_and_close_semantics() {
        let (sandbox, bridge) = ensure_test_sandbox(SandboxConfig::default()).await;
        let sid = "conv-explicit-release";

        sandbox
            .run_in_session(
                sid,
                "keep_x = [1, 2, 3]\ndrop_y = [4, 5, 6]\n",
                bridge.clone(),
                CancellationToken::new(),
            )
            .await
            .expect("seed variables");

        let r_rel = sandbox
            .run_in_session(
                sid,
                "removed = folio.release('drop_y')\nnames = [v['name'] for v in folio.vars()]\nassert 'drop_y' not in names and 'keep_x' in names\n",
                bridge.clone(),
                CancellationToken::new(),
            )
            .await
            .expect("folio.release single var");
        let ks_rel = r_rel.kernel_state.unwrap();
        assert!(ks_rel.alive);
        assert!(!ks_rel.variables.iter().any(|v| v.name == "drop_y"));
        assert!(ks_rel.variables.iter().any(|v| v.name == "keep_x"));

        let r_clr = sandbox
            .run_in_session(
                sid,
                "folio.clear()\nassert len(folio.vars()) == 0\nstill_alive = 99\n",
                bridge.clone(),
                CancellationToken::new(),
            )
            .await
            .expect("folio.clear");
        let ks_clr = r_clr.kernel_state.unwrap();
        assert!(ks_clr.alive);
        assert_eq!(ks_clr.variables.len(), 1);
        assert_eq!(ks_clr.variables[0].name, "still_alive");

        let r_close = sandbox
            .run_in_session(
                sid,
                "folio.close()\n",
                bridge.clone(),
                CancellationToken::new(),
            )
            .await
            .expect("folio.close");
        assert!(r_close.kernel_closed_by_script);
        let ks_close = r_close.kernel_state.unwrap();
        assert!(!ks_close.alive);
        assert_eq!(
            ks_close.last_release.as_ref().map(|n| n.reason),
            Some(KernelReleaseReason::ExplicitCodeClose)
        );
        let snap_after = sandbox.kernel_snapshot(sid);
        assert!(!snap_after.alive);
        assert_eq!(
            snap_after.last_release.as_ref().map(|n| n.reason),
            Some(KernelReleaseReason::ExplicitCodeClose)
        );
        assert_eq!(
            sandbox.peek_pending_release_notice(sid).map(|n| n.reason),
            Some(KernelReleaseReason::ExplicitCodeClose)
        );
    }

    #[tokio::test]
    async fn persistent_kernel_session_isolation_and_timeout_recovery() {
        let cfg = SandboxConfig {
            timeout_secs: 2,
            ..SandboxConfig::default()
        };
        let (sandbox, bridge) = ensure_test_sandbox(cfg).await;

        sandbox
            .run_in_session(
                "sess-a",
                "secret_token = 'alpha'\n",
                bridge.clone(),
                CancellationToken::new(),
            )
            .await
            .expect("sess-a init");

        // sess-b 无法看到 sess-a 的变量
        let err_b = sandbox
            .run_in_session(
                "sess-b",
                "print(secret_token)\n",
                bridge.clone(),
                CancellationToken::new(),
            )
            .await
            .expect_err("sess-b must not see sess-a variables");
        assert!(matches!(err_b, SandboxError::ScriptFailed { .. }));

        // sess-b 触发死循环超时熔断后，应生成 TimeoutTrap 通知，且不影响 sess-a
        let err_timeout = sandbox
            .run_in_session(
                "sess-b",
                "while True:\n    pass\n",
                bridge.clone(),
                CancellationToken::new(),
            )
            .await
            .expect_err("infinite loop must trigger TimeoutTrap");
        assert!(matches!(err_timeout, SandboxError::Timeout(2)));
        assert!(!sandbox.kernel_snapshot("sess-b").alive);
        assert_eq!(
            sandbox
                .peek_pending_release_notice("sess-b")
                .map(|n| n.reason),
            Some(KernelReleaseReason::TimeoutTrap)
        );

        let r_a2 = sandbox
            .run_in_session(
                "sess-a",
                "assert secret_token == 'alpha'\n",
                bridge,
                CancellationToken::new(),
            )
            .await
            .expect("sess-a remains intact");
        assert!(r_a2.kernel_state.unwrap().alive);
    }

    #[tokio::test]
    async fn persistent_kernel_hot_updates_memory_limit_and_manual_release_notice() {
        let cfg = SandboxConfig {
            max_memory_mb: 512,
            ..SandboxConfig::default()
        };
        let (sandbox, bridge) = ensure_test_sandbox(cfg).await;
        let sid = "conv-hot-cfg";

        sandbox
            .run_in_session(
                sid,
                "cached_x = [10, 20, 30]\n",
                bridge.clone(),
                CancellationToken::new(),
            )
            .await
            .expect("init cell");

        sandbox.update_config(SandboxConfig {
            max_memory_mb: 2048,
            ..SandboxConfig::default()
        });
        let snap = sandbox.kernel_snapshot(sid);
        assert!(snap.alive);
        assert_eq!(snap.memory_limit_mb, 2048);

        let notice = sandbox
            .release_session_kernel(
                sid,
                KernelReleaseReason::ManualUserRelease,
                "用户手动点击释放",
            )
            .expect("manual release must return notice");
        assert_eq!(notice.reason, KernelReleaseReason::ManualUserRelease);
        assert!(notice.previous_variables.contains(&"cached_x".to_string()));
        assert!(!sandbox.kernel_snapshot(sid).alive);
        assert!(sandbox.peek_pending_release_notice(sid).is_some());
    }

    #[tokio::test]
    async fn persistent_kernel_cancel_during_wait_prevents_stale_dispatch() {
        let cfg = SandboxConfig {
            timeout_secs: 5,
            ..SandboxConfig::default()
        };
        let (sandbox, bridge) = ensure_test_sandbox(cfg).await;
        let sandbox = Arc::new(sandbox);
        let sid = "conv-cancel-race";

        let cancel_1 = CancellationToken::new();
        let sb_1 = Arc::clone(&sandbox);
        let br_1 = Arc::clone(&bridge);
        let tok_1 = cancel_1.clone();
        let h1 = tokio::spawn(async move {
            sb_1.run_in_session(sid, "while True:\n    pass\n", br_1, tok_1)
                .await
        });

        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        cancel_1.cancel();
        let res_1 = h1.await.unwrap();
        assert!(matches!(res_1, Err(SandboxError::Cancelled)));

        // 紧接着同一会话发起新请求，必须能干净拉起新内核而不被旧内核竞态吞掉
        let res_2 = sandbox
            .run_in_session(
                sid,
                "folio.emit_metrics('Recovered', {'ok': 1})\n",
                bridge,
                CancellationToken::new(),
            )
            .await
            .expect("fresh kernel after cancellation must succeed");
        assert_eq!(
            res_2.metrics[0].data.get("ok").and_then(|v| v.as_i64()),
            Some(1)
        );
    }

    #[tokio::test]
    async fn sandbox_reads_imported_workspace_files_and_blocks_unknown() {
        let runtime_dir = RuntimeManager::default_runtime_dir();
        let (sandbox, _) = ensure_test_sandbox(SandboxConfig::default()).await;
        let finance: Arc<dyn FinancialDataProvider> = Arc::new(MockFinancialProvider::new());
        let storage = StoragePool::connect_in_memory().await.unwrap();

        let temp_dir =
            std::env::temp_dir().join(format!("folio-sb-files-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let file_path = temp_dir.join("graph_sample.json");
        std::fs::write(
            &file_path,
            r#"{"schema_version":"nb_alpha.industry_chain.graph.v2","title":"AIDC 图谱","nodes":[{"node_id":"n1","display_name":"GPU"}],"edges":[]}"#,
        )
        .unwrap();

        let dao = folio_storage::WorkspaceFileDao::new(&storage);
        dao.upsert_by_sha256(&folio_storage::WorkspaceFileRecord {
            id: "file-sb-1".to_string(),
            name: "graph_sample.json".to_string(),
            stored_path: file_path.display().to_string(),
            source_path: None,
            mime_type: "application/json".to_string(),
            extension: "json".to_string(),
            size_bytes: 120,
            line_count: 1,
            sha256: "sb-sha-1".to_string(),
            schema_hint: Some("nb_alpha.industry_chain.graph.v2".to_string()),
            summary: "AIDC 图谱".to_string(),
            created_at: String::new(),
            updated_at: String::new(),
        })
        .await
        .unwrap();

        let bridge = Arc::new(WorkspaceSandboxBridge::new(finance, storage));
        let sb = PythonSandbox::new(runtime_dir, SandboxConfig::default()).unwrap();
        let script = r#"
files = folio.list_workspace_files()
assert len(files) == 1
assert files[0]["id"] == "file-sb-1"
assert "stored_path" not in files[0]

doc = folio.read_workspace_file("graph_sample.json", as_json=True)
assert doc["json"]["title"] == "AIDC 图谱"
assert len(doc["json"]["nodes"]) == 1

raw = folio.read_workspace_file("file-sb-1", as_json=False)
assert "nb_alpha.industry_chain.graph.v2" in raw["content"]

blocked = False
try:
    folio.read_workspace_file("nonexistent.json")
except Exception as exc:
    blocked = "未找到工作区导入文件" in str(exc)
assert blocked
folio.emit_metrics("WorkspaceFileCheck", {"nodes": len(doc["json"]["nodes"])})
"#;
        let res = sb
            .run(script, bridge, CancellationToken::new())
            .await
            .expect("sandbox workspace file access");
        assert_eq!(
            res.metrics[0].data.get("nodes").and_then(|v| v.as_i64()),
            Some(1)
        );
        assert!(
            res.evidence
                .iter()
                .any(|e| e.endpoint == "sandbox:file:file-sb-1")
        );
        let _ = sandbox;
        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
