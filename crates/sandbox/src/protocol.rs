use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use folio_finance::EvidenceRef;

/// 沙箱资源配额与审批策略配置
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SandboxConfig {
    /// 会话内核最大线性内存（MB），默认 1024，硬上限 2048
    pub max_memory_mb: usize,
    /// 单次执行最大耗时（秒），默认 30，硬上限 120
    pub timeout_secs: u64,
    /// 标准输出/错误流最大保留字节数，默认 64 KiB
    pub max_stdout_bytes: usize,
    /// 单次脚本最多向宿主发起的 `folio.*` RPC 取数次数
    pub max_rpc_calls: usize,
    /// 单次结构化输出（`emit_*`）允许的最大负载字节数
    pub max_emit_bytes: usize,
    /// 是否在 Agent 运行 Python 代码前弹出审批确认
    pub require_approval: bool,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            max_memory_mb: 1024,
            timeout_secs: 30,
            max_stdout_bytes: 64 * 1024,
            max_rpc_calls: 30,
            max_emit_bytes: 4 * 1024 * 1024,
            require_approval: false,
        }
    }
}

impl SandboxConfig {
    pub fn clamped(&self) -> Self {
        Self {
            max_memory_mb: self.max_memory_mb.clamp(64, 2048),
            timeout_secs: self.timeout_secs.clamp(1, 120),
            max_stdout_bytes: self.max_stdout_bytes.clamp(4 * 1024, 256 * 1024),
            max_rpc_calls: self.max_rpc_calls.clamp(1, 100),
            max_emit_bytes: self.max_emit_bytes.clamp(64 * 1024, 8 * 1024 * 1024),
            require_approval: self.require_approval,
        }
    }
}

/// 沙箱运行时与 AOT 缓存健康状态
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeStatus {
    pub installed: bool,
    pub runtime_dir: PathBuf,
    pub version: String,
    pub cwasm_cached: bool,
    pub total_disk_bytes: u64,
    pub wasm_sha256_prefix: Option<String>,
    pub detail: String,
}

/// `folio.emit_metrics(title, data)` 产出的结构化指标卡片
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmittedMetrics {
    pub title: String,
    pub data: BTreeMap<String, Value>,
}

/// `folio.emit_table(title, df_or_rows)` 产出的结构化二维表格
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmittedTable {
    pub title: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub total_rows: usize,
}

/// `folio.emit_series(title, x_labels, series)` 产出的结构化时间序列/曲线数据
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmittedSeries {
    pub title: String,
    pub x_labels: Vec<String>,
    pub series: BTreeMap<String, Vec<f64>>,
}

/// 持久 Python 内核命名空间中的单个变量摘要
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KernelVariableSummary {
    pub name: String,
    pub type_name: String,
    #[serde(default)]
    pub shape: Option<String>,
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub approx_bytes: Option<u64>,
}

/// 会话级持久 Python 内核被释放或销毁的原因分类
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KernelReleaseReason {
    ExplicitCodeClose,
    ManualUserRelease,
    TimeoutTrap,
    CancelledTrap,
    OutOfMemoryTrap,
    FatalTrap,
}

impl KernelReleaseReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ExplicitCodeClose => "explicit_code_close",
            Self::ManualUserRelease => "manual_user_release",
            Self::TimeoutTrap => "timeout_trap",
            Self::CancelledTrap => "cancelled_trap",
            Self::OutOfMemoryTrap => "out_of_memory_trap",
            Self::FatalTrap => "fatal_trap",
        }
    }

    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::ExplicitCodeClose => "代码显式调用 folio.close() 释放",
            Self::ManualUserRelease => "用户手动释放内核",
            Self::TimeoutTrap => "执行超时熔断导致内核释放",
            Self::CancelledTrap => "执行被取消导致内核释放",
            Self::OutOfMemoryTrap => "超出内存上限 (OOM) 导致内核释放",
            Self::FatalTrap => "异常 Trap 导致内核释放",
        }
    }
}

/// 内核释放/重置事件记录（用于桌面端展示及向 Agent 注入系统提示）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KernelReleaseNotice {
    pub reason: KernelReleaseReason,
    pub detail: String,
    pub released_at_unix_ms: u64,
    #[serde(default)]
    pub previous_variables: Vec<String>,
}

/// 会话级持久 Python 内核实时状态快照
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KernelStateSnapshot {
    pub session_id: String,
    pub alive: bool,
    pub busy: bool,
    pub cell_index: u32,
    pub memory_bytes: usize,
    pub memory_limit_mb: usize,
    #[serde(default)]
    pub variables: Vec<KernelVariableSummary>,
    #[serde(default)]
    pub warning: Option<String>,
    #[serde(default)]
    pub last_release: Option<KernelReleaseNotice>,
}

/// Python 沙箱单次运行完整结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxRunResult {
    pub exit_code: Option<i32>,
    pub trapped: Option<String>,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
    pub metrics: Vec<EmittedMetrics>,
    pub tables: Vec<EmittedTable>,
    pub series: Vec<EmittedSeries>,
    pub evidence: Vec<EvidenceRef>,
    pub rpc_calls_used: usize,
    #[serde(default)]
    pub cell_index: u32,
    #[serde(default)]
    pub kernel_state: Option<KernelStateSnapshot>,
    #[serde(default)]
    pub kernel_closed_by_script: bool,
    #[serde(default)]
    pub inherited_evidence_count: usize,
}
