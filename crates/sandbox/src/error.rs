use thiserror::Error;

#[derive(Debug, Clone, Error)]
pub enum SandboxError {
    #[error("Python 沙箱运行时尚未安装，请在「系统设置 → 计算沙箱」中点击下载初始化")]
    RuntimeNotInstalled,

    #[error("沙箱运行时文件完整性校验失败: {0}")]
    IntegrityMismatch(String),

    #[error("沙箱运行时下载或解压失败: {0}")]
    InstallFailed(String),

    #[error("Python 脚本执行超时（已超过 {0} 秒限制并被安全熔断）")]
    Timeout(u64),

    #[error("Python 沙箱执行被取消")]
    Cancelled,

    #[error("Python 沙箱触发内存上限或运行异常: {0}")]
    Trapped(String),

    #[error("Python 脚本返回非零退出码 {exit_code}: {stderr}")]
    ScriptFailed { exit_code: i32, stderr: String },

    #[error("宿主桥接或引擎内部错误: {0}")]
    Internal(String),
}
