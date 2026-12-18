use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex as AsyncMutex, oneshot};
use tokio_util::sync::CancellationToken;
use wasmtime::{
    AsContextMut, Caller, Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder,
    Trap, UpdateDeadline,
};
use wasmtime_wasi::p1::{self, WasiP1Ctx};
use wasmtime_wasi::p2::pipe::MemoryOutputPipe;
use wasmtime_wasi::{FsPerms, I32Exit, WasiCtxBuilder};

use folio_finance::EvidenceRef;

use crate::bridge::SandboxHostBridge;
use crate::error::SandboxError;
use crate::protocol::{
    EmittedMetrics, EmittedSeries, EmittedTable, KernelReleaseNotice, KernelReleaseReason,
    KernelStateSnapshot, KernelVariableSummary, RuntimeStatus, SandboxConfig, SandboxRunResult,
};
use crate::runtime_manager::RuntimeManager;

const BOOTSTRAP_PY: &str = include_str!("bootstrap.py");
const GUEST_STACK_SIZE_BYTES: usize = 10 * 1024 * 1024;
const EPOCH_TICK_MS: u64 = 50;
const KERNEL_BOOT_TIMEOUT_SECS: u64 = 30;
const MAX_SESSION_EVIDENCE: usize = 64;

/// 跨平台隔离 Python 科学计算沙箱引擎（Wasmtime 51 + `wasi-python` WASI p1）。
/// 支持两种执行模式：
/// - `run`: 一次性隔离运行；
/// - `run_in_session`: 按会话维护常驻持久化 Wasm 内核（类 IPython Notebook 内存复用）。
pub struct PythonSandbox {
    engine: Engine,
    runtime: RuntimeManager,
    config: RwLock<SandboxConfig>,
    cached_module: Mutex<Option<Module>>,
    kernels: Arc<Mutex<HashMap<String, Arc<PersistentKernelHandle>>>>,
    release_notices: Arc<Mutex<HashMap<String, KernelReleaseNotice>>>,
    pending_agent_notices: Arc<Mutex<HashMap<String, KernelReleaseNotice>>>,
    active_cells: Arc<AtomicUsize>,
    ticker_stop: Arc<AtomicBool>,
    ticker_handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}

#[derive(Debug, Clone)]
struct KernelLiveState {
    alive: bool,
    busy: bool,
    cell_index: u32,
    memory_bytes: usize,
    memory_limit_mb: usize,
    variables: Vec<KernelVariableSummary>,
    warning: Option<String>,
}

struct PersistentKernelHandle {
    exec_lock: AsyncMutex<()>,
    cmd_tx: std::sync::mpsc::SyncSender<KernelCommand>,
    live: Arc<Mutex<KernelLiveState>>,
    active_cancel: Arc<Mutex<Option<CancellationToken>>>,
    manually_released: Arc<AtomicBool>,
}

enum KernelCommand {
    RunCell {
        code: String,
        cfg: SandboxConfig,
        bridge: Arc<dyn SandboxHostBridge>,
        cancel: CancellationToken,
        reply: oneshot::Sender<Result<SandboxRunResult, SandboxError>>,
    },
    UpdateConfig(SandboxConfig),
    Shutdown,
}

struct PersistentState {
    session_id: String,
    cmd_rx: std::sync::mpsc::Receiver<KernelCommand>,
    live: Arc<Mutex<KernelLiveState>>,
    active_cancel: Arc<Mutex<Option<CancellationToken>>>,
    release_notices: Arc<Mutex<HashMap<String, KernelReleaseNotice>>>,
    pending_agent_notices: Arc<Mutex<HashMap<String, KernelReleaseNotice>>>,
    cell_running: bool,
    pending_reply: Option<oneshot::Sender<Result<SandboxRunResult, SandboxError>>>,
    session_evidence: Vec<EvidenceRef>,
}

struct ActiveCellGuard {
    active_cells: Arc<AtomicUsize>,
    counting: bool,
}

impl ActiveCellGuard {
    fn new(active_cells: Arc<AtomicUsize>) -> Self {
        Self {
            active_cells,
            counting: false,
        }
    }

    fn set(&mut self, active: bool) {
        if active && !self.counting {
            self.active_cells.fetch_add(1, Ordering::Relaxed);
            self.counting = true;
        } else if !active && self.counting {
            self.active_cells.fetch_sub(1, Ordering::Relaxed);
            self.counting = false;
        }
    }
}

impl Drop for ActiveCellGuard {
    fn drop(&mut self) {
        self.set(false);
    }
}

struct SandboxState {
    wasi: WasiP1Ctx,
    limits: StoreLimits,
    script: String,
    cfg: SandboxConfig,
    bridge: Arc<dyn SandboxHostBridge>,
    rt_handle: tokio::runtime::Handle,
    cancel: CancellationToken,
    cell_started: Instant,
    epoch_timed_out: Arc<AtomicBool>,
    active_cell: ActiveCellGuard,
    rpc_calls_used: usize,
    emit_bytes_used: usize,
    metrics: Vec<EmittedMetrics>,
    tables: Vec<EmittedTable>,
    series: Vec<EmittedSeries>,
    evidence: Mutex<Vec<EvidenceRef>>,
    persistent: Option<PersistentState>,
}

impl SandboxState {
    fn set_active_cell(&mut self, active: bool) {
        self.active_cell.set(active);
    }
}

#[derive(Debug, Deserialize)]
struct HostRpcRequest {
    #[serde(default = "default_v")]
    v: u32,
    id: Value,
    op: String,
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    args: Value,
}

#[derive(Debug, Deserialize)]
struct CellDoneArgs {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    stdout: String,
    #[serde(default)]
    stderr: String,
    #[serde(default)]
    error_message: String,
    #[serde(default)]
    closed: bool,
    #[serde(default)]
    variables: Vec<KernelVariableSummary>,
}

fn default_v() -> u32 {
    1
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn build_store_limits(cfg: &SandboxConfig) -> StoreLimits {
    let memory_bytes = cfg.max_memory_mb.saturating_mul(1024 * 1024);
    StoreLimitsBuilder::new()
        .memory_size(memory_bytes)
        .tables(128)
        .instances(64)
        .build()
}

fn compute_memory_warning(memory_bytes: usize, limit_mb: usize) -> Option<String> {
    if limit_mb == 0 {
        return None;
    }
    let limit_bytes = limit_mb.saturating_mul(1024 * 1024);
    let pct = (memory_bytes as f64 / limit_bytes as f64) * 100.0;
    if pct >= 75.0 {
        let used_mb = memory_bytes as f64 / (1024.0 * 1024.0);
        Some(format!(
            "线性内存已使用 {:.1} MB / {} MB ({:.0}%)，建议对不再需要的大型矩阵调用 `folio.release(...)` 或 `folio.clear()`。",
            used_mb, limit_mb, pct
        ))
    } else {
        None
    }
}

impl PythonSandbox {
    /// 创建绑定到指定私有运行时目录的 `PythonSandbox` 实例
    pub fn new(
        runtime_dir: impl Into<PathBuf>,
        config: SandboxConfig,
    ) -> Result<Self, SandboxError> {
        let mut wasmtime_cfg = Config::new();
        wasmtime_cfg.wasm_gc(false);
        wasmtime_cfg.wasm_exceptions(true);
        wasmtime_cfg.epoch_interruption(true);
        wasmtime_cfg.async_stack_size(10 * 1024 * 1024);
        wasmtime_cfg.max_wasm_stack(8 * 1024 * 1024);

        let engine = Engine::new(&wasmtime_cfg)
            .map_err(|e| SandboxError::Internal(format!("初始化 Wasmtime Engine 失败: {e}")))?;

        let active_cells = Arc::new(AtomicUsize::new(0));
        let ticker_stop = Arc::new(AtomicBool::new(false));
        let ticker_engine = engine.clone();
        let ticker_active = Arc::clone(&active_cells);
        let ticker_stop_clone = Arc::clone(&ticker_stop);

        let ticker_handle = std::thread::Builder::new()
            .name("folio-wasm-epoch-hub".to_string())
            .spawn(move || {
                while !ticker_stop_clone.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(EPOCH_TICK_MS));
                    if ticker_stop_clone.load(Ordering::Relaxed) {
                        break;
                    }
                    if ticker_active.load(Ordering::Relaxed) > 0 {
                        ticker_engine.increment_epoch();
                    }
                }
            })
            .ok();

        Ok(Self {
            engine,
            runtime: RuntimeManager::new(runtime_dir),
            config: RwLock::new(config.clamped()),
            cached_module: Mutex::new(None),
            kernels: Arc::new(Mutex::new(HashMap::new())),
            release_notices: Arc::new(Mutex::new(HashMap::new())),
            pending_agent_notices: Arc::new(Mutex::new(HashMap::new())),
            active_cells,
            ticker_stop,
            ticker_handle: Mutex::new(ticker_handle),
        })
    }

    /// 根据应用数据目录创建实例（实际运行时位于 `<data_dir>/runtime/wasi-python-0.1.7`）
    pub fn from_data_dir(data_dir: &Path, config: SandboxConfig) -> Result<Self, SandboxError> {
        Self::new(RuntimeManager::resolve_runtime_dir_under(data_dir), config)
    }

    pub fn runtime_manager(&self) -> &RuntimeManager {
        &self.runtime
    }

    pub fn config(&self) -> SandboxConfig {
        self.config.read().map(|g| g.clone()).unwrap_or_default()
    }

    /// 更新全局默认配置，并实时热更新所有当前存活内核的内存上限与超时配置。
    pub fn update_config(&self, config: SandboxConfig) {
        let clamped = config.clamped();
        if let Ok(mut guard) = self.config.write() {
            *guard = clamped.clone();
        }
        let handles: Vec<Arc<PersistentKernelHandle>> = self
            .kernels
            .lock()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default();
        for handle in handles {
            if let Ok(mut live) = handle.live.lock() {
                live.memory_limit_mb = clamped.max_memory_mb;
                live.warning = compute_memory_warning(live.memory_bytes, live.memory_limit_mb);
            }
            let _ = handle
                .cmd_tx
                .send(KernelCommand::UpdateConfig(clamped.clone()));
        }
    }

    pub fn runtime_status(&self) -> RuntimeStatus {
        self.runtime.status()
    }

    pub async fn install_runtime(&self) -> Result<RuntimeStatus, SandboxError> {
        let status = self.runtime.install_from_official_wheel().await?;
        if let Ok(mut guard) = self.cached_module.lock() {
            *guard = None;
        }
        let engine = self.engine.clone();
        let rt = self.runtime.clone();
        let module = tokio::task::spawn_blocking(move || rt.load_or_compile_snapshot(&engine))
            .await
            .map_err(|e| SandboxError::Internal(format!("预编译 .cwasm 失败: {e}")))??;
        if let Ok(mut guard) = self.cached_module.lock() {
            *guard = Some(module);
        }
        let _ = status;
        Ok(self.runtime.status())
    }

    pub fn verify_runtime(&self) -> Result<(), SandboxError> {
        self.runtime.verify_integrity()
    }

    pub fn clear_cwasm_cache(&self) -> Result<bool, SandboxError> {
        if let Ok(mut guard) = self.cached_module.lock() {
            *guard = None;
        }
        self.runtime.clear_cwasm_cache()
    }

    async fn load_or_get_module(&self) -> Result<Module, SandboxError> {
        let cached = self.cached_module.lock().ok().and_then(|g| g.clone());
        match cached {
            Some(m) => Ok(m),
            None => {
                let rt_mgr = self.runtime.clone();
                let eng = self.engine.clone();
                let m = tokio::task::spawn_blocking(move || rt_mgr.load_or_compile_snapshot(&eng))
                    .await
                    .map_err(|e| SandboxError::Internal(format!("加载 Wasm 模块失败: {e}")))??;
                if let Ok(mut guard) = self.cached_module.lock() {
                    *guard = Some(m.clone());
                }
                Ok(m)
            }
        }
    }

    /// 零阻塞获取指定会话当前的持久内核快照（用于状态栏展示和 Agent 系统提示注入）。
    pub fn kernel_snapshot(&self, session_id: &str) -> KernelStateSnapshot {
        let cfg = self.config();
        let last_release = self
            .release_notices
            .lock()
            .ok()
            .and_then(|g| g.get(session_id).cloned());
        let handle = self
            .kernels
            .lock()
            .ok()
            .and_then(|g| g.get(session_id).cloned());

        if let Some(h) = handle
            && let Ok(live) = h.live.lock()
            && live.alive
        {
            return KernelStateSnapshot {
                session_id: session_id.to_string(),
                alive: true,
                busy: live.busy,
                cell_index: live.cell_index,
                memory_bytes: live.memory_bytes,
                memory_limit_mb: live.memory_limit_mb,
                variables: live.variables.clone(),
                warning: live.warning.clone(),
                last_release,
            };
        }

        KernelStateSnapshot {
            session_id: session_id.to_string(),
            alive: false,
            busy: false,
            cell_index: 0,
            memory_bytes: 0,
            memory_limit_mb: cfg.max_memory_mb,
            variables: Vec::new(),
            warning: None,
            last_release,
        }
    }

    /// 显式销毁指定会话的常驻 Python 内核并将线性内存归还操作系统，
    /// 同时生成释放记录供界面提示及 Agent 系统提示使用。
    pub fn release_session_kernel(
        &self,
        session_id: &str,
        reason: KernelReleaseReason,
        detail: impl Into<String>,
    ) -> Option<KernelReleaseNotice> {
        let handle = self
            .kernels
            .lock()
            .ok()
            .and_then(|mut g| g.remove(session_id));
        let h = handle?;
        let detail_str = detail.into();

        h.manually_released.store(true, Ordering::SeqCst);
        if let Ok(mut cancel_guard) = h.active_cancel.lock()
            && let Some(tok) = cancel_guard.take()
        {
            tok.cancel();
        }
        let prev_vars = h
            .live
            .lock()
            .map(|mut live| {
                live.alive = false;
                live.busy = false;
                live.variables
                    .iter()
                    .map(|v| v.name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let _ = h.cmd_tx.send(KernelCommand::Shutdown);

        let notice = KernelReleaseNotice {
            reason,
            detail: detail_str,
            released_at_unix_ms: now_unix_ms(),
            previous_variables: prev_vars,
        };
        if let Ok(mut g) = self.release_notices.lock() {
            g.insert(session_id.to_string(), notice.clone());
        }
        if let Ok(mut g) = self.pending_agent_notices.lock() {
            g.insert(session_id.to_string(), notice.clone());
        }
        Some(notice)
    }

    /// 读取尚未注入给 Agent 的内核释放系统提示（如果存在）。
    pub fn peek_pending_release_notice(&self, session_id: &str) -> Option<KernelReleaseNotice> {
        self.pending_agent_notices
            .lock()
            .ok()
            .and_then(|g| g.get(session_id).cloned())
    }

    /// 在系统提示已成功发送给 Agent 后清除挂起标志，避免无关重复提醒。
    pub fn clear_pending_release_notice(&self, session_id: &str) {
        if let Ok(mut g) = self.pending_agent_notices.lock() {
            g.remove(session_id);
        }
    }

    /// 在指定会话的常驻持久化 Wasm 内核中执行一段 Python Cell；
    /// 若该会话尚无存活内核，则自动启动新内核并在结束后保持挂起驻留。
    pub async fn run_in_session(
        &self,
        session_id: &str,
        code: &str,
        bridge: Arc<dyn SandboxHostBridge>,
        cancel: CancellationToken,
    ) -> Result<SandboxRunResult, SandboxError> {
        if cancel.is_cancelled() {
            return Err(SandboxError::Cancelled);
        }
        if !self.runtime.is_installed() {
            return Err(SandboxError::RuntimeNotInstalled);
        }

        let cfg = self.config();
        let existing = self
            .kernels
            .lock()
            .ok()
            .and_then(|g| g.get(session_id).cloned())
            .filter(|h| h.live.lock().map(|l| l.alive).unwrap_or(false));

        let handle = match existing {
            Some(h) => h,
            None => {
                let module = self.load_or_get_module().await?;
                self.spawn_persistent_kernel(session_id, module, &cfg, Arc::clone(&bridge))?
            }
        };

        let _serial_guard = tokio::select! {
            _ = cancel.cancelled() => {
                self.invalidate_stale_kernel(session_id, &handle);
                return Err(SandboxError::Cancelled);
            }
            guard = handle.exec_lock.lock() => guard,
        };
        if cancel.is_cancelled() {
            self.invalidate_stale_kernel(session_id, &handle);
            return Err(SandboxError::Cancelled);
        }

        let (reply_tx, reply_rx) = oneshot::channel();
        handle
            .cmd_tx
            .send(KernelCommand::RunCell {
                code: code.to_string(),
                cfg: self.config(),
                bridge,
                cancel: cancel.clone(),
                reply: reply_tx,
            })
            .map_err(|_| {
                self.invalidate_stale_kernel(session_id, &handle);
                SandboxError::Internal("持久 Python 内核通道已关闭，请重试".to_string())
            })?;

        let result = tokio::select! {
            _ = cancel.cancelled() => {
                self.invalidate_stale_kernel(session_id, &handle);
                Err(SandboxError::Cancelled)
            }
            res = reply_rx => {
                res.map_err(|_| SandboxError::Internal("持久 Python 内核意外退出".to_string()))?
            }
        };

        // 一旦在该会话里成功跑通新 Cell 且内核未被本轮代码关闭，清除历史挂起的旧释放提示
        if let Ok(ref ok_res) = result
            && !ok_res.kernel_closed_by_script
        {
            self.clear_pending_release_notice(session_id);
        }

        result
    }

    /// 取消或通道失效时立即将旧内核标记失活并从全局注册表摘除，消除随后重建内核时的 TOCTOU 窗口。
    fn invalidate_stale_kernel(&self, session_id: &str, handle: &Arc<PersistentKernelHandle>) {
        if let Ok(mut live) = handle.live.lock() {
            live.alive = false;
            live.busy = false;
        }
        if let Ok(mut map) = self.kernels.lock()
            && let Some(cur) = map.get(session_id)
            && Arc::ptr_eq(cur, handle)
        {
            map.remove(session_id);
        }
        let _ = handle.cmd_tx.try_send(KernelCommand::Shutdown);
    }

    fn spawn_persistent_kernel(
        &self,
        session_id: &str,
        module: Module,
        cfg: &SandboxConfig,
        initial_bridge: Arc<dyn SandboxHostBridge>,
    ) -> Result<Arc<PersistentKernelHandle>, SandboxError> {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::sync_channel::<KernelCommand>(16);
        let live = Arc::new(Mutex::new(KernelLiveState {
            alive: true,
            busy: false,
            cell_index: 0,
            memory_bytes: 0,
            memory_limit_mb: cfg.max_memory_mb,
            variables: Vec::new(),
            warning: None,
        }));
        let active_cancel = Arc::new(Mutex::new(None));
        let manually_released = Arc::new(AtomicBool::new(false));

        let handle = Arc::new(PersistentKernelHandle {
            exec_lock: AsyncMutex::new(()),
            cmd_tx,
            live: Arc::clone(&live),
            active_cancel: Arc::clone(&active_cancel),
            manually_released: Arc::clone(&manually_released),
        });

        if let Ok(mut map) = self.kernels.lock() {
            map.insert(session_id.to_string(), Arc::clone(&handle));
        }

        let engine = self.engine.clone();
        let lib_dir = self.runtime.lib_dir();
        let rt_handle = tokio::runtime::Handle::current();
        let cfg_clone = cfg.clone();
        let sid_owned = session_id.to_string();
        let active_cells = Arc::clone(&self.active_cells);
        let kernels_map = Arc::clone(&self.kernels);
        let release_notices = Arc::clone(&self.release_notices);
        let pending_agent_notices = Arc::clone(&self.pending_agent_notices);

        std::thread::Builder::new()
            .name(format!(
                "folio-py-kernel-{}",
                sid_owned.chars().take(12).collect::<String>()
            ))
            .stack_size(GUEST_STACK_SIZE_BYTES)
            .spawn(move || {
                run_persistent_kernel_thread(
                    sid_owned,
                    engine,
                    module,
                    lib_dir,
                    cfg_clone,
                    initial_bridge,
                    rt_handle,
                    cmd_rx,
                    live,
                    active_cancel,
                    manually_released,
                    active_cells,
                    kernels_map,
                    release_notices,
                    pending_agent_notices,
                );
            })
            .map_err(|e| SandboxError::Internal(format!("创建持久 Python 内核线程失败: {e}")))?;

        Ok(handle)
    }

    /// 在全新、一次性隔离的 Wasm 实例中执行 Python 分析脚本。
    pub async fn run(
        &self,
        code: &str,
        bridge: Arc<dyn SandboxHostBridge>,
        cancel: CancellationToken,
    ) -> Result<SandboxRunResult, SandboxError> {
        if cancel.is_cancelled() {
            return Err(SandboxError::Cancelled);
        }
        if !self.runtime.is_installed() {
            return Err(SandboxError::RuntimeNotInstalled);
        }

        let cfg = self.config();
        let engine = self.engine.clone();
        let rt_handle = tokio::runtime::Handle::current();
        let lib_dir = self.runtime.lib_dir();
        let code_owned = code.to_string();
        let sandbox_module = self.load_or_get_module().await?;
        let active_cells = Arc::clone(&self.active_cells);

        let (tx, rx) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("folio-wasm-guest".to_string())
            .stack_size(GUEST_STACK_SIZE_BYTES)
            .spawn(move || {
                let res = run_oneshot_guest_blocking(
                    engine,
                    sandbox_module,
                    lib_dir,
                    code_owned,
                    cfg,
                    bridge,
                    rt_handle,
                    cancel,
                    active_cells,
                );
                let _ = tx.send(res);
            })
            .map_err(|e| SandboxError::Internal(format!("创建 Wasm 隔离执行线程失败: {e}")))?;

        rx.await
            .map_err(|_| SandboxError::Internal("Wasm 隔离执行线程意外中止".to_string()))?
    }
}

impl Drop for PythonSandbox {
    fn drop(&mut self) {
        self.ticker_stop.store(true, Ordering::SeqCst);
        if let Ok(mut map) = self.kernels.lock() {
            for (_sid, handle) in map.drain() {
                handle.manually_released.store(true, Ordering::SeqCst);
                if let Ok(mut c) = handle.active_cancel.lock()
                    && let Some(tok) = c.take()
                {
                    tok.cancel();
                }
                let _ = handle.cmd_tx.send(KernelCommand::Shutdown);
            }
        }
        if let Ok(mut guard) = self.ticker_handle.lock()
            && let Some(h) = guard.take()
        {
            let _ = h.join();
        }
    }
}

fn build_isolated_wasi_p1(
    lib_dir: &Path,
    stdout_pipe: &MemoryOutputPipe,
    stderr_pipe: &MemoryOutputPipe,
) -> Result<WasiP1Ctx, SandboxError> {
    let mut wasi_builder = WasiCtxBuilder::new();
    wasi_builder
        .args(&["/usr/local/bin/python.wasm", "-I", "-c", BOOTSTRAP_PY])
        // 严格防环境变量/宿主机密钥泄露，仅设 WASI 内置只读运行必需项
        .env("TMPDIR", "/tmp")
        .env("PYTHONTZPATH", "")
        .stdout(stdout_pipe.clone())
        .stderr(stderr_pipe.clone());

    // 仅只读挂载单独存放 python315.zip 的 lib/ 目录至 /usr/local/lib；严禁任何其它宿主机挂载！
    wasi_builder
        .preopened_dir(lib_dir, "/usr/local/lib", FsPerms::ReadOnly)
        .map_err(|e| {
            SandboxError::Internal(format!(
                "只读挂载 Python 标准库目录 {} 失败: {e}",
                lib_dir.display()
            ))
        })?;

    Ok(wasi_builder.build_p1())
}

#[allow(clippy::too_many_arguments)]
fn run_oneshot_guest_blocking(
    engine: Engine,
    module: Module,
    lib_dir: PathBuf,
    script: String,
    cfg: SandboxConfig,
    bridge: Arc<dyn SandboxHostBridge>,
    rt_handle: tokio::runtime::Handle,
    cancel: CancellationToken,
    active_cells: Arc<AtomicUsize>,
) -> Result<SandboxRunResult, SandboxError> {
    let started = Instant::now();
    let pipe_cap = cfg.max_stdout_bytes.max(512 * 1024);
    let stdout_pipe = MemoryOutputPipe::new(pipe_cap);
    let stderr_pipe = MemoryOutputPipe::new(pipe_cap);

    let wasi = build_isolated_wasi_p1(&lib_dir, &stdout_pipe, &stderr_pipe)?;
    let epoch_timed_out = Arc::new(AtomicBool::new(false));
    let timeout_secs = cfg.timeout_secs;

    let mut state = SandboxState {
        wasi,
        limits: build_store_limits(&cfg),
        script,
        cfg: cfg.clone(),
        bridge,
        rt_handle,
        cancel: cancel.clone(),
        cell_started: started,
        epoch_timed_out: Arc::clone(&epoch_timed_out),
        active_cell: ActiveCellGuard::new(Arc::clone(&active_cells)),
        rpc_calls_used: 0,
        emit_bytes_used: 0,
        metrics: Vec::new(),
        tables: Vec::new(),
        series: Vec::new(),
        evidence: Mutex::new(Vec::new()),
        persistent: None,
    };
    state.set_active_cell(true);

    let mut store = Store::new(&engine, state);
    store.limiter(|s| &mut s.limits);
    store.set_epoch_deadline(1);
    store.epoch_deadline_callback(move |hook| {
        let s = hook.data();
        if s.cancel.is_cancelled() {
            return Ok(UpdateDeadline::Interrupt);
        }
        if s.cell_started.elapsed() >= Duration::from_secs(timeout_secs) {
            s.epoch_timed_out.store(true, Ordering::SeqCst);
            return Ok(UpdateDeadline::Interrupt);
        }
        Ok(UpdateDeadline::Continue(1))
    });

    let mut linker: Linker<SandboxState> = Linker::new(&engine);
    p1::add_to_linker_sync(&mut linker, |s: &mut SandboxState| &mut s.wasi)
        .map_err(|e| SandboxError::Internal(format!("注册 WASI p1 到 Linker 失败: {e}")))?;
    bind_host_call(&mut linker)?;

    let instance_res = linker.instantiate(&mut store, &module);
    let exec_result = match instance_res {
        Ok(instance) => match instance.get_typed_func::<(), i32>(&mut store, "run") {
            Ok(run_fn) => run_fn.call(&mut store, ()),
            Err(err) => Err(err),
        },
        Err(err) => Err(err),
    };

    let duration_ms = started.elapsed().as_millis() as u64;
    let stdout = truncate_utf8_bytes(&stdout_pipe.contents(), cfg.max_stdout_bytes);
    let stderr = truncate_utf8_bytes(&stderr_pipe.contents(), cfg.max_stdout_bytes);

    let mut data = store.into_data();
    data.set_active_cell(false);
    let evidence = data.evidence.into_inner().unwrap_or_default();

    match exec_result {
        Ok(exit_code) => {
            if exit_code == 0 {
                Ok(SandboxRunResult {
                    exit_code: Some(0),
                    trapped: None,
                    stdout,
                    stderr,
                    duration_ms,
                    metrics: data.metrics,
                    tables: data.tables,
                    series: data.series,
                    evidence,
                    rpc_calls_used: data.rpc_calls_used,
                    cell_index: 1,
                    kernel_state: None,
                    kernel_closed_by_script: false,
                    inherited_evidence_count: 0,
                })
            } else {
                Err(SandboxError::ScriptFailed { exit_code, stderr })
            }
        }
        Err(err) => {
            if let Some(exit) = err.downcast_ref::<I32Exit>() {
                if exit.0 == 0 {
                    return Ok(SandboxRunResult {
                        exit_code: Some(0),
                        trapped: None,
                        stdout,
                        stderr,
                        duration_ms,
                        metrics: data.metrics,
                        tables: data.tables,
                        series: data.series,
                        evidence,
                        rpc_calls_used: data.rpc_calls_used,
                        cell_index: 1,
                        kernel_state: None,
                        kernel_closed_by_script: false,
                        inherited_evidence_count: 0,
                    });
                }
                return Err(SandboxError::ScriptFailed {
                    exit_code: exit.0,
                    stderr,
                });
            }

            if let Some(trap) = err.downcast_ref::<Trap>()
                && *trap == Trap::Interrupt
            {
                if cancel.is_cancelled() {
                    return Err(SandboxError::Cancelled);
                }
                if epoch_timed_out.load(Ordering::SeqCst) {
                    return Err(SandboxError::Timeout(timeout_secs));
                }
                return Err(SandboxError::Timeout(timeout_secs));
            }

            let err_text = err.to_string();
            if stderr.contains("MemoryError") {
                return Err(SandboxError::Trapped(format!(
                    "超出 {} MB 内存配额 (MemoryError): {}",
                    cfg.max_memory_mb,
                    stderr.lines().last().unwrap_or(&err_text)
                )));
            }
            Err(SandboxError::Trapped(if stderr.is_empty() {
                err_text
            } else {
                format!("{err_text}\n{stderr}")
            }))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_persistent_kernel_thread(
    session_id: String,
    engine: Engine,
    module: Module,
    lib_dir: PathBuf,
    cfg: SandboxConfig,
    initial_bridge: Arc<dyn SandboxHostBridge>,
    rt_handle: tokio::runtime::Handle,
    cmd_rx: std::sync::mpsc::Receiver<KernelCommand>,
    live: Arc<Mutex<KernelLiveState>>,
    active_cancel: Arc<Mutex<Option<CancellationToken>>>,
    manually_released: Arc<AtomicBool>,
    active_cells: Arc<AtomicUsize>,
    kernels_map: Arc<Mutex<HashMap<String, Arc<PersistentKernelHandle>>>>,
    release_notices: Arc<Mutex<HashMap<String, KernelReleaseNotice>>>,
    pending_agent_notices: Arc<Mutex<HashMap<String, KernelReleaseNotice>>>,
) {
    let pipe_cap = 1024 * 1024;
    let stdout_pipe = MemoryOutputPipe::new(pipe_cap);
    let stderr_pipe = MemoryOutputPipe::new(pipe_cap);

    let wasi = match build_isolated_wasi_p1(&lib_dir, &stdout_pipe, &stderr_pipe) {
        Ok(w) => w,
        Err(err) => {
            while let Ok(cmd) = cmd_rx.try_recv() {
                if let KernelCommand::RunCell { reply, .. } = cmd {
                    let _ = reply.send(Err(err.clone()));
                }
            }
            return;
        }
    };

    let epoch_timed_out = Arc::new(AtomicBool::new(false));
    let mut state = SandboxState {
        wasi,
        limits: build_store_limits(&cfg),
        script: String::new(),
        cfg: cfg.clone(),
        bridge: initial_bridge,
        rt_handle,
        cancel: CancellationToken::new(),
        cell_started: Instant::now(),
        epoch_timed_out: Arc::clone(&epoch_timed_out),
        active_cell: ActiveCellGuard::new(Arc::clone(&active_cells)),
        rpc_calls_used: 0,
        emit_bytes_used: 0,
        metrics: Vec::new(),
        tables: Vec::new(),
        series: Vec::new(),
        evidence: Mutex::new(Vec::new()),
        persistent: Some(PersistentState {
            session_id: session_id.clone(),
            cmd_rx,
            live: Arc::clone(&live),
            active_cancel: Arc::clone(&active_cancel),
            release_notices: Arc::clone(&release_notices),
            pending_agent_notices: Arc::clone(&pending_agent_notices),
            cell_running: false,
            pending_reply: None,
            session_evidence: Vec::new(),
        }),
    };
    state.set_active_cell(true);

    let mut store = Store::new(&engine, state);
    store.limiter(|s| &mut s.limits);
    store.set_epoch_deadline(1);
    store.epoch_deadline_callback(|hook| {
        let s = hook.data();
        if s.cancel.is_cancelled() {
            return Ok(UpdateDeadline::Interrupt);
        }
        let running = s.persistent.as_ref().is_some_and(|p| p.cell_running);
        let limit_secs = if running {
            s.cfg.timeout_secs
        } else {
            KERNEL_BOOT_TIMEOUT_SECS
        };
        if s.cell_started.elapsed() >= Duration::from_secs(limit_secs) {
            s.epoch_timed_out.store(true, Ordering::SeqCst);
            return Ok(UpdateDeadline::Interrupt);
        }
        Ok(UpdateDeadline::Continue(1))
    });

    let mut linker: Linker<SandboxState> = Linker::new(&engine);
    if let Err(err) = p1::add_to_linker_sync(&mut linker, |s: &mut SandboxState| &mut s.wasi) {
        let mut data = store.into_data();
        data.set_active_cell(false);
        if let Some(p) = data.persistent.as_mut() {
            while let Ok(cmd) = p.cmd_rx.try_recv() {
                if let KernelCommand::RunCell { reply, .. } = cmd {
                    let _ = reply.send(Err(SandboxError::Internal(format!(
                        "注册 WASI p1 失败: {err}"
                    ))));
                }
            }
        }
        return;
    }
    if let Err(err) = bind_host_call(&mut linker) {
        let mut data = store.into_data();
        data.set_active_cell(false);
        if let Some(p) = data.persistent.as_mut() {
            while let Ok(cmd) = p.cmd_rx.try_recv() {
                if let KernelCommand::RunCell { reply, .. } = cmd {
                    let _ = reply.send(Err(err.clone()));
                }
            }
        }
        return;
    }

    let instance_res = linker.instantiate(&mut store, &module);
    let exec_result = match instance_res {
        Ok(instance) => match instance.get_typed_func::<(), i32>(&mut store, "run") {
            Ok(run_fn) => run_fn.call(&mut store, ()),
            Err(err) => Err(err),
        },
        Err(err) => Err(err),
    };

    let stderr_raw = String::from_utf8_lossy(&stderr_pipe.contents()).into_owned();
    let mut data = store.into_data();
    data.set_active_cell(false);

    if let Ok(mut guard) = active_cancel.lock() {
        *guard = None;
    }

    let prev_vars: Vec<String> = live
        .lock()
        .map(|mut l| {
            l.alive = false;
            l.busy = false;
            l.variables.iter().map(|v| v.name.clone()).collect()
        })
        .unwrap_or_default();

    let (pending_reply, extra_cmds_rx) = if let Some(mut p) = data.persistent.take() {
        (p.pending_reply.take(), Some(p.cmd_rx))
    } else {
        (None, None)
    };

    // 从全局映射中摘除（若是 code close 或 Trap 导致退出）
    if let Ok(mut map) = kernels_map.lock()
        && let Some(cur) = map.get(&session_id)
        && Arc::ptr_eq(&cur.live, &live)
    {
        map.remove(&session_id);
    }

    let mut clean_exit = false;
    let trap_error: Option<(SandboxError, KernelReleaseReason, String)> = match exec_result {
        Ok(0) => {
            clean_exit = true;
            None
        }
        Ok(code) => Some((
            SandboxError::Trapped(format!(
                "Python 持久内核异常退出 (exit={code})\n{stderr_raw}"
            )),
            KernelReleaseReason::FatalTrap,
            format!("Python 持久内核意外退出 (exit={code})"),
        )),
        Err(err) => {
            if let Some(exit) = err.downcast_ref::<I32Exit>()
                && exit.0 == 0
            {
                clean_exit = true;
                None
            } else if let Some(trap) = err.downcast_ref::<Trap>()
                && *trap == Trap::Interrupt
            {
                if manually_released.load(Ordering::SeqCst) || data.cancel.is_cancelled() {
                    Some((
                        SandboxError::Cancelled,
                        KernelReleaseReason::CancelledTrap,
                        "用户取消执行导致 Python 内核中止并释放".to_string(),
                    ))
                } else {
                    Some((
                        SandboxError::Timeout(data.cfg.timeout_secs),
                        KernelReleaseReason::TimeoutTrap,
                        format!(
                            "脚本运行超过 {} 秒熔断超时，Python 内核已销毁释放",
                            data.cfg.timeout_secs
                        ),
                    ))
                }
            } else {
                let err_text = err.to_string();
                let is_oom = stderr_raw.contains("MemoryError")
                    || err_text.to_lowercase().contains("memory");
                if is_oom {
                    Some((
                        SandboxError::Trapped(format!(
                            "超出 {} MB 线性内存配额，Python 内核已终止释放: {}",
                            data.cfg.max_memory_mb,
                            stderr_raw.lines().last().unwrap_or(&err_text)
                        )),
                        KernelReleaseReason::OutOfMemoryTrap,
                        format!(
                            "超出 {} MB 内存配额 (OOM)，Python 内核已自动销毁释放",
                            data.cfg.max_memory_mb
                        ),
                    ))
                } else {
                    let msg = if stderr_raw.is_empty() {
                        err_text.clone()
                    } else {
                        format!("{err_text}\n{stderr_raw}")
                    };
                    Some((
                        SandboxError::Trapped(msg),
                        KernelReleaseReason::FatalTrap,
                        format!("Wasm 内核异常中止: {err_text}"),
                    ))
                }
            }
        }
    };

    if let Some((err, reason, detail)) = trap_error {
        if !manually_released.load(Ordering::SeqCst) {
            let notice = KernelReleaseNotice {
                reason,
                detail,
                released_at_unix_ms: now_unix_ms(),
                previous_variables: prev_vars,
            };
            if let Ok(mut g) = release_notices.lock() {
                g.insert(session_id.clone(), notice.clone());
            }
            if let Ok(mut g) = pending_agent_notices.lock() {
                g.insert(session_id.clone(), notice);
            }
        }
        if let Some(reply) = pending_reply {
            let _ = reply.send(Err(err.clone()));
        }
        if let Some(rx) = extra_cmds_rx {
            while let Ok(cmd) = rx.try_recv() {
                if let KernelCommand::RunCell { reply, .. } = cmd {
                    let _ = reply.send(Err(err.clone()));
                }
            }
        }
    } else if clean_exit {
        // 正常退出（Shutdown 或 folio.close() 已在 cell_done 处理完回复）
        if let Some(reply) = pending_reply {
            let _ = reply.send(Err(SandboxError::Cancelled));
        }
    }
}

fn bind_host_call(linker: &mut Linker<SandboxState>) -> Result<(), SandboxError> {
    linker
        .func_wrap(
            "host",
            "call",
            |mut caller: Caller<'_, SandboxState>,
             ptr: i32,
             len: i32,
             out_ptr_ptr: i32,
             out_len_ptr: i32|
             -> i32 {
                handle_host_call(&mut caller, ptr, len, out_ptr_ptr, out_len_ptr)
            },
        )
        .map_err(|e| SandboxError::Internal(format!("绑定 host::call 失败: {e}")))?;
    Ok(())
}

fn handle_host_call(
    caller: &mut Caller<'_, SandboxState>,
    ptr: i32,
    len: i32,
    out_ptr_ptr: i32,
    out_len_ptr: i32,
) -> i32 {
    if ptr < 0 || len < 0 || out_ptr_ptr < 0 || out_len_ptr < 0 {
        return -2;
    }
    let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
        return -2;
    };

    let mem_bytes = memory.data_size(&*caller);

    let mut req_buf = vec![0u8; len as usize];
    if memory.read(&*caller, ptr as usize, &mut req_buf).is_err() {
        return -2;
    }

    let req: HostRpcRequest = match serde_json::from_slice(&req_buf) {
        Ok(r) => r,
        Err(err) => {
            let err_resp = serde_json::to_vec(&json!({
                "v": 1,
                "id": Value::Null,
                "ok": false,
                "error": { "kind": "bad_request", "message": format!("无效 RPC JSON: {err}") }
            }))
            .unwrap_or_default();
            return write_host_response(caller, &memory, out_ptr_ptr, out_len_ptr, &err_resp);
        }
    };

    let resp_json = if req.op == "call" && req.tool.as_deref() == Some("next_cell") {
        let resp = handle_next_cell(caller.data_mut(), &req, mem_bytes);
        caller.as_context_mut().set_epoch_deadline(1);
        resp
    } else if req.op == "call" && req.tool.as_deref() == Some("cell_done") {
        let resp = handle_cell_done(caller.data_mut(), &req, mem_bytes);
        caller.as_context_mut().set_epoch_deadline(1);
        resp
    } else {
        dispatch_host_request(caller.data_mut(), &req)
    };

    let resp_bytes = serde_json::to_vec(&resp_json).unwrap_or_else(|e| {
        serde_json::to_vec(&json!({
            "v": req.v,
            "id": req.id,
            "ok": false,
            "error": { "kind": "serialize_error", "message": e.to_string() }
        }))
        .unwrap_or_default()
    });

    write_host_response(caller, &memory, out_ptr_ptr, out_len_ptr, &resp_bytes)
}

fn handle_next_cell(state: &mut SandboxState, req: &HostRpcRequest, mem_bytes: usize) -> Value {
    // 进入空闲等待前，停止消费全局 Epoch Tick
    state.set_active_cell(false);

    let Some(mut p) = state.persistent.take() else {
        return rpc_err(
            req.v,
            &req.id,
            "unsupported_op",
            "next_cell 仅可在持久内核模式下调用".to_string(),
        );
    };

    p.cell_running = false;
    if let Ok(mut cancel_guard) = p.active_cancel.lock() {
        *cancel_guard = None;
    }
    if let Ok(mut live) = p.live.lock() {
        live.busy = false;
        live.memory_bytes = mem_bytes;
        live.warning = compute_memory_warning(mem_bytes, live.memory_limit_mb);
    }

    let response = loop {
        match p.cmd_rx.recv() {
            Ok(KernelCommand::UpdateConfig(new_cfg)) => {
                let clamped = new_cfg.clamped();
                state.cfg = clamped.clone();
                state.limits = build_store_limits(&clamped);
                if let Ok(mut live) = p.live.lock() {
                    live.memory_limit_mb = clamped.max_memory_mb;
                    live.warning = compute_memory_warning(live.memory_bytes, live.memory_limit_mb);
                }
            }
            Ok(KernelCommand::Shutdown) | Err(_) => {
                break rpc_ok(req.v, &req.id, json!({ "action": "shutdown" }));
            }
            Ok(KernelCommand::RunCell {
                code,
                cfg,
                bridge,
                cancel,
                reply,
            }) => {
                if cancel.is_cancelled() {
                    let _ = reply.send(Err(SandboxError::Cancelled));
                    continue;
                }
                let clamped = cfg.clamped();
                state.cfg = clamped.clone();
                state.limits = build_store_limits(&clamped);
                state.bridge = bridge;
                state.cancel = cancel.clone();
                state.cell_started = Instant::now();
                state.epoch_timed_out.store(false, Ordering::SeqCst);
                state.rpc_calls_used = 0;
                state.emit_bytes_used = 0;
                state.metrics.clear();
                state.tables.clear();
                state.series.clear();
                if let Ok(mut ev) = state.evidence.lock() {
                    ev.clear();
                }

                if let Ok(mut cancel_guard) = p.active_cancel.lock() {
                    *cancel_guard = Some(cancel);
                }
                if let Ok(mut live) = p.live.lock() {
                    live.busy = true;
                    live.cell_index = live.cell_index.saturating_add(1);
                    live.memory_limit_mb = clamped.max_memory_mb;
                    live.warning = compute_memory_warning(live.memory_bytes, live.memory_limit_mb);
                }

                p.cell_running = true;
                p.pending_reply = Some(reply);
                state.set_active_cell(true);

                break rpc_ok(
                    req.v,
                    &req.id,
                    json!({
                        "action": "exec",
                        "code": code,
                    }),
                );
            }
        }
    };

    state.persistent = Some(p);
    response
}

fn handle_cell_done(state: &mut SandboxState, req: &HostRpcRequest, mem_bytes: usize) -> Value {
    state.set_active_cell(false);

    let args: CellDoneArgs = match serde_json::from_value(req.args.clone()) {
        Ok(a) => a,
        Err(err) => CellDoneArgs {
            ok: false,
            stdout: String::new(),
            stderr: format!("解析 cell_done 参数失败: {err}"),
            error_message: format!("cell_done_decode_error: {err}"),
            closed: false,
            variables: Vec::new(),
        },
    };

    let duration_ms = state.cell_started.elapsed().as_millis() as u64;
    let stdout = truncate_utf8_bytes(args.stdout.as_bytes(), state.cfg.max_stdout_bytes);
    let stderr = truncate_utf8_bytes(args.stderr.as_bytes(), state.cfg.max_stdout_bytes);

    let metrics = std::mem::take(&mut state.metrics);
    let tables = std::mem::take(&mut state.tables);
    let series = std::mem::take(&mut state.series);
    let mut cell_evidence = state
        .evidence
        .lock()
        .map(|mut ev| std::mem::take(&mut *ev))
        .unwrap_or_default();

    let Some(mut p) = state.persistent.take() else {
        return rpc_err(
            req.v,
            &req.id,
            "unsupported_op",
            "cell_done 仅可在持久内核模式下调用".to_string(),
        );
    };

    p.cell_running = false;
    if let Ok(mut cancel_guard) = p.active_cancel.lock() {
        *cancel_guard = None;
    }

    // 合并并继承会话级证据链：若本轮未发 RPC 但复用了先前内存变量，仍继承已有证据溯源
    let mut inherited_evidence_count = 0usize;
    if !cell_evidence.is_empty() {
        for ev in &cell_evidence {
            let duplicate = p.session_evidence.iter().any(|existing| {
                existing.symbol == ev.symbol
                    && existing.metric == ev.metric
                    && existing.endpoint == ev.endpoint
                    && existing.period == ev.period
            });
            if !duplicate && p.session_evidence.len() < MAX_SESSION_EVIDENCE {
                p.session_evidence.push(ev.clone());
            }
        }
    } else if !p.session_evidence.is_empty() {
        inherited_evidence_count = p.session_evidence.len();
        cell_evidence = p.session_evidence.clone();
    }

    let snapshot = {
        let mut live = p.live.lock().ok();
        let prev_vars = live
            .as_ref()
            .map(|l| {
                l.variables
                    .iter()
                    .map(|v| v.name.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let cell_index = live.as_ref().map(|l| l.cell_index).unwrap_or(1);
        let warning = compute_memory_warning(mem_bytes, state.cfg.max_memory_mb);

        let last_release = if args.closed {
            let notice = KernelReleaseNotice {
                reason: KernelReleaseReason::ExplicitCodeClose,
                detail: "分析脚本调用 folio.close() 主动清理并释放内核".to_string(),
                released_at_unix_ms: now_unix_ms(),
                previous_variables: prev_vars,
            };
            if let Ok(mut g) = p.release_notices.lock() {
                g.insert(p.session_id.clone(), notice.clone());
            }
            if let Ok(mut g) = p.pending_agent_notices.lock() {
                g.insert(p.session_id.clone(), notice.clone());
            }
            Some(notice)
        } else {
            None
        };

        if let Some(ref mut l) = live {
            l.busy = false;
            l.memory_bytes = mem_bytes;
            l.memory_limit_mb = state.cfg.max_memory_mb;
            l.warning = warning.clone();
            if args.closed {
                l.alive = false;
                l.variables.clear();
            } else {
                l.variables = args.variables.clone();
            }
        }

        KernelStateSnapshot {
            session_id: p.session_id.clone(),
            alive: !args.closed,
            busy: false,
            cell_index,
            memory_bytes: mem_bytes,
            memory_limit_mb: state.cfg.max_memory_mb,
            variables: if args.closed {
                Vec::new()
            } else {
                args.variables
            },
            warning,
            last_release,
        }
    };

    if let Some(reply) = p.pending_reply.take() {
        if args.ok {
            let _ = reply.send(Ok(SandboxRunResult {
                exit_code: Some(0),
                trapped: None,
                stdout,
                stderr,
                duration_ms,
                metrics,
                tables,
                series,
                evidence: cell_evidence,
                rpc_calls_used: state.rpc_calls_used,
                cell_index: snapshot.cell_index,
                kernel_state: Some(snapshot),
                kernel_closed_by_script: args.closed,
                inherited_evidence_count,
            }));
        } else {
            let err_text = if stderr.trim().is_empty() {
                args.error_message
            } else {
                stderr
            };
            let _ = reply.send(Err(SandboxError::ScriptFailed {
                exit_code: 1,
                stderr: err_text,
            }));
        }
    }

    state.persistent = Some(p);
    rpc_ok(req.v, &req.id, Value::Bool(true))
}

fn write_host_response(
    caller: &mut Caller<'_, SandboxState>,
    memory: &wasmtime::Memory,
    out_ptr_ptr: i32,
    out_len_ptr: i32,
    resp_bytes: &[u8],
) -> i32 {
    let Some(alloc_func) = caller
        .get_export("host_alloc")
        .and_then(|e| e.into_func())
        .and_then(|f| f.typed::<i32, i32>(&*caller).ok())
    else {
        return -2;
    };

    let Ok(out_ptr) = alloc_func.call(&mut *caller, resp_bytes.len() as i32) else {
        return -2;
    };
    if out_ptr < 0 || (out_ptr == 0 && !resp_bytes.is_empty()) {
        return -2;
    }
    if memory
        .write(&mut *caller, out_ptr as usize, resp_bytes)
        .is_err()
    {
        return -2;
    }

    let ptr_bytes = (out_ptr as u32).to_le_bytes();
    let len_bytes = (resp_bytes.len() as u32).to_le_bytes();
    if memory
        .write(&mut *caller, out_ptr_ptr as usize, &ptr_bytes)
        .is_err()
        || memory
            .write(&mut *caller, out_len_ptr as usize, &len_bytes)
            .is_err()
    {
        return -2;
    }
    0
}

fn dispatch_host_request(state: &mut SandboxState, req: &HostRpcRequest) -> Value {
    if req.op == "list" {
        return json!({
            "v": req.v,
            "id": req.id,
            "ok": true,
            "tools": registered_host_tools_schema(),
        });
    }

    if req.op != "call" {
        return rpc_err(
            req.v,
            &req.id,
            "unsupported_op",
            format!("未知操作: {}", req.op),
        );
    }

    let tool = req.tool.as_deref().unwrap_or("");
    match tool {
        "get_script" => {
            if state.persistent.is_some() {
                rpc_ok(req.v, &req.id, json!({ "mode": "persistent", "code": "" }))
            } else {
                rpc_ok(
                    req.v,
                    &req.id,
                    json!({ "mode": "oneshot", "code": state.script }),
                )
            }
        }
        "emit_metrics" => match handle_emit_metrics(state, &req.args) {
            Ok(()) => rpc_ok(req.v, &req.id, Value::Bool(true)),
            Err(msg) => rpc_err(req.v, &req.id, "emit_error", msg),
        },
        "emit_table" => match handle_emit_table(state, &req.args) {
            Ok(()) => rpc_ok(req.v, &req.id, Value::Bool(true)),
            Err(msg) => rpc_err(req.v, &req.id, "emit_error", msg),
        },
        "emit_series" => match handle_emit_series(state, &req.args) {
            Ok(()) => rpc_ok(req.v, &req.id, Value::Bool(true)),
            Err(msg) => rpc_err(req.v, &req.id, "emit_error", msg),
        },
        _ => {
            if state.rpc_calls_used >= state.cfg.max_rpc_calls {
                return rpc_err(
                    req.v,
                    &req.id,
                    "quota_exceeded",
                    format!(
                        "已达到单次脚本最大数据取数次数限制 ({})",
                        state.cfg.max_rpc_calls
                    ),
                );
            }
            state.rpc_calls_used += 1;

            let bridge = state.bridge.clone();
            let cancel = state.cancel.clone();
            let args = if req.args.is_null() {
                json!({})
            } else {
                req.args.clone()
            };
            let tool_name = tool.to_string();
            let evidence_ref = &state.evidence;

            // 当前运行于独立的 10 MiB 原生 OS 线程（非 Tokio worker、非 GPUI UI 线程），
            // 可安全通过 rt_handle.block_on 阻塞等待异步桥接结果。
            let res =
                state
                    .rt_handle
                    .block_on(bridge.call_tool(&tool_name, args, evidence_ref, cancel));

            match res {
                Ok(val) => rpc_ok(req.v, &req.id, val),
                Err(msg) => rpc_err(req.v, &req.id, "tool_error", msg),
            }
        }
    }
}

fn handle_emit_metrics(state: &mut SandboxState, args: &Value) -> Result<(), String> {
    let payload_size = serde_json::to_vec(args).map(|b| b.len()).unwrap_or(0);
    reserve_emit_quota(state, payload_size)?;

    let title = args
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("Metrics")
        .to_string();
    let data_obj = args
        .get("data")
        .and_then(|v| v.as_object())
        .ok_or_else(|| "emit_metrics 缺少 data 字典".to_string())?;
    let mut data = BTreeMap::new();
    for (k, v) in data_obj {
        data.insert(k.clone(), v.clone());
    }
    state.metrics.push(EmittedMetrics { title, data });
    Ok(())
}

fn handle_emit_table(state: &mut SandboxState, args: &Value) -> Result<(), String> {
    let payload_size = serde_json::to_vec(args).map(|b| b.len()).unwrap_or(0);
    reserve_emit_quota(state, payload_size)?;

    let title = args
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("Table")
        .to_string();
    let columns: Vec<String> = args
        .get("columns")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|c| c.as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default();
    let all_rows: Vec<Vec<Value>> = args
        .get("rows")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|r| r.as_array().cloned()).collect())
        .unwrap_or_default();
    let total_rows = all_rows.len();
    let rows = all_rows.into_iter().take(500).collect();

    state.tables.push(EmittedTable {
        title,
        columns,
        rows,
        total_rows,
    });
    Ok(())
}

fn handle_emit_series(state: &mut SandboxState, args: &Value) -> Result<(), String> {
    let payload_size = serde_json::to_vec(args).map(|b| b.len()).unwrap_or(0);
    reserve_emit_quota(state, payload_size)?;

    let title = args
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("Series")
        .to_string();
    let x_labels: Vec<String> = args
        .get("x_labels")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|x| {
                    x.as_str()
                        .map(ToOwned::to_owned)
                        .unwrap_or_else(|| x.to_string())
                })
                .collect()
        })
        .unwrap_or_default();

    let series_obj = args
        .get("series")
        .and_then(|v| v.as_object())
        .ok_or_else(|| "emit_series 缺少 series 字典".to_string())?;
    let mut series = BTreeMap::new();
    for (name, arr) in series_obj {
        let vals = arr
            .as_array()
            .ok_or_else(|| format!("series[{name}] 必须为数值数组"))?
            .iter()
            .map(|v| v.as_f64().unwrap_or(0.0))
            .collect();
        series.insert(name.clone(), vals);
    }

    state.series.push(EmittedSeries {
        title,
        x_labels,
        series,
    });
    Ok(())
}

fn reserve_emit_quota(state: &mut SandboxState, bytes: usize) -> Result<(), String> {
    let next = state.emit_bytes_used.saturating_add(bytes);
    if next > state.cfg.max_emit_bytes {
        return Err(format!(
            "单次脚本结构化输出总大小已超过上限 ({} 字节)",
            state.cfg.max_emit_bytes
        ));
    }
    state.emit_bytes_used = next;
    Ok(())
}

fn rpc_ok(v: u32, id: &Value, value: Value) -> Value {
    json!({
        "v": v,
        "id": id,
        "ok": true,
        "value": value,
    })
}

fn rpc_err(v: u32, id: &Value, kind: &str, message: String) -> Value {
    json!({
        "v": v,
        "id": id,
        "ok": false,
        "error": {
            "kind": kind,
            "message": message,
        }
    })
}

fn registered_host_tools_schema() -> Vec<Value> {
    vec![
        json!({
            "name": "get_script",
            "description": "Fetch sandbox boot mode and optional oneshot python code",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "next_cell",
            "description": "Block and wait for the next python cell in persistent kernel mode",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "cell_done",
            "description": "Report persistent cell execution output, variables snapshot, and close flag",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ok": { "type": "boolean" },
                    "stdout": { "type": "string" },
                    "stderr": { "type": "string" },
                    "error_message": { "type": "string" },
                    "closed": { "type": "boolean" },
                    "variables": { "type": "array" }
                },
                "required": ["ok"]
            }
        }),
        json!({
            "name": "get_watchlist",
            "description": "Get user watchlist symbols",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "get_quote",
            "description": "Get real-time quote for symbol",
            "inputSchema": {
                "type": "object",
                "properties": { "symbol": { "type": "string" } },
                "required": ["symbol"]
            }
        }),
        json!({
            "name": "get_quotes",
            "description": "Batch get quotes for symbols",
            "inputSchema": {
                "type": "object",
                "properties": { "symbols": { "type": "array", "items": { "type": "string" } } },
                "required": ["symbols"]
            }
        }),
        json!({
            "name": "get_candles",
            "description": "Get historical OHLCV candles",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "symbol": { "type": "string" },
                    "range": { "type": "string" },
                    "days": { "type": "integer" },
                    "interval": { "type": "string" }
                },
                "required": ["symbol"]
            }
        }),
        json!({
            "name": "get_candles_batch",
            "description": "Batch get historical OHLCV candles",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "symbols": { "type": "array", "items": { "type": "string" } },
                    "range": { "type": "string" },
                    "days": { "type": "integer" },
                    "interval": { "type": "string" }
                },
                "required": ["symbols"]
            }
        }),
        json!({
            "name": "get_financials",
            "description": "Get historical financial statements",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "symbol": { "type": "string" },
                    "period": { "type": "string" },
                    "limit": { "type": "integer" }
                },
                "required": ["symbol"]
            }
        }),
        json!({
            "name": "get_peers",
            "description": "Get sector peer companies",
            "inputSchema": {
                "type": "object",
                "properties": { "symbol": { "type": "string" } },
                "required": ["symbol"]
            }
        }),
        json!({
            "name": "get_news",
            "description": "Get recent stock news",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "symbol": { "type": "string" },
                    "limit": { "type": "integer" }
                },
                "required": ["symbol"]
            }
        }),
        json!({
            "name": "read_artifact",
            "description": "Read workspace artifact",
            "inputSchema": {
                "type": "object",
                "properties": { "artifact_id": { "type": "string" } },
                "required": ["artifact_id"]
            }
        }),
        json!({
            "name": "list_workspace_files",
            "description": "List user-imported local research files",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "name": "read_workspace_file",
            "description": "Read user-imported local research file by id or name",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_id": { "type": "string" },
                    "as_json": { "type": "boolean" }
                },
                "required": ["file_id"]
            }
        }),
        json!({
            "name": "emit_metrics",
            "description": "Emit structured KPI metrics",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "data": { "type": "object" }
                },
                "required": ["title", "data"]
            }
        }),
        json!({
            "name": "emit_table",
            "description": "Emit structured table rows",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "columns": { "type": "array", "items": { "type": "string" } },
                    "rows": { "type": "array" }
                },
                "required": ["title", "columns", "rows"]
            }
        }),
        json!({
            "name": "emit_series",
            "description": "Emit structured time/distribution series",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "x_labels": { "type": "array", "items": { "type": "string" } },
                    "series": { "type": "object" }
                },
                "required": ["title", "x_labels", "series"]
            }
        }),
    ]
}

fn truncate_utf8_bytes(bytes: &[u8], max_bytes: usize) -> String {
    if bytes.len() <= max_bytes {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let slice = &bytes[..max_bytes];
    let mut s = String::from_utf8_lossy(slice).into_owned();
    s.push_str("\n...[已按最大输出配额截断]");
    s
}
