use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use wasmtime::{Engine, Module};
use zip::ZipArchive;

use crate::error::SandboxError;
use crate::protocol::RuntimeStatus;

pub const WASI_PYTHON_VERSION: &str = "0.1.7";
pub const WASI_PYTHON_WHEEL_URL_PRIMARY: &str = "https://files.pythonhosted.org/packages/cc/9b/cf4dd5f322536a22386b7e8c03bf70fdb064b9e75abb8433b53b5291b253/wasi_python-0.1.7-py3-none-any.whl";
pub const WASI_PYTHON_WHEEL_URL_FALLBACK: &str = "https://github.com/ClayGendron/wasi-python/releases/download/v0.1.7/wasi_python-0.1.7-py3-none-any.whl";
pub const WASI_PYTHON_WHEEL_SHA256: &str =
    "56422778418171b1020d01e822ecba2393e9fcab704e90ecf6ae098469aa74fe";

const SNAPSHOT_WASM_FILE: &str = "python-snapshot.wasm";
const PLAIN_WASM_FILE: &str = "python.wasm";
const STDLIB_ZIP_REL: &str = "lib/python315.zip";
const CHECKSUMS_FILE: &str = "CHECKSUMS.sha256";
const CWASM_CACHE_REL: &str = "cache/python-snapshot.cwasm";

/// 管理私有 `wasi-python` Wasm 运行时及其 `.cwasm` AOT 编译缓存。
/// 所有操作严格限定在应用私有数据目录下，绝不探测或调用宿主机系统 Python。
#[derive(Debug, Clone)]
pub struct RuntimeManager {
    runtime_dir: PathBuf,
}

impl RuntimeManager {
    /// 根据系统标准应用数据目录解析默认运行时根目录：
    /// `<data_dir>/runtime/wasi-python-0.1.7`
    pub fn default_runtime_dir() -> PathBuf {
        Self::resolve_runtime_dir_under(&default_app_data_dir())
    }

    /// 根据显式提供的应用数据目录构造运行时根目录（便于测试隔离或自定义数据目录）
    pub fn resolve_runtime_dir_under(data_dir: &Path) -> PathBuf {
        data_dir
            .join("runtime")
            .join(format!("wasi-python-{WASI_PYTHON_VERSION}"))
    }

    pub fn new(runtime_dir: impl Into<PathBuf>) -> Self {
        Self {
            runtime_dir: runtime_dir.into(),
        }
    }

    pub fn from_data_dir(data_dir: &Path) -> Self {
        Self::new(Self::resolve_runtime_dir_under(data_dir))
    }

    pub fn runtime_dir(&self) -> &Path {
        &self.runtime_dir
    }

    /// 返回单独存放 `python315.zip` 的只读目录（将挂载到 WASI `/usr/local/lib`）
    pub fn lib_dir(&self) -> PathBuf {
        self.runtime_dir.join("lib")
    }

    pub fn snapshot_wasm_path(&self) -> PathBuf {
        self.runtime_dir.join(SNAPSHOT_WASM_FILE)
    }

    pub fn plain_wasm_path(&self) -> PathBuf {
        self.runtime_dir.join(PLAIN_WASM_FILE)
    }

    pub fn stdlib_zip_path(&self) -> PathBuf {
        self.runtime_dir.join(STDLIB_ZIP_REL)
    }

    pub fn cwasm_cache_path(&self) -> PathBuf {
        self.runtime_dir.join(CWASM_CACHE_REL)
    }

    pub fn checksums_path(&self) -> PathBuf {
        self.runtime_dir.join(CHECKSUMS_FILE)
    }

    pub fn is_installed(&self) -> bool {
        self.snapshot_wasm_path().is_file() && self.stdlib_zip_path().is_file()
    }

    /// 检查当前运行时文件状态与磁盘占用（不触发网络请求）
    pub fn status(&self) -> RuntimeStatus {
        let installed = self.is_installed();
        let cwasm_cached = self.cwasm_cache_path().is_file();
        let total_disk_bytes = dir_disk_usage(&self.runtime_dir);
        let wasm_sha256_prefix = if installed {
            sha256_file(&self.snapshot_wasm_path())
                .ok()
                .map(|h| h.chars().take(12).collect())
        } else {
            None
        };

        let detail = if !installed {
            "未安装隔离 Python Wasm 运行时（支持 numpy / scipy / pandas）".to_string()
        } else if cwasm_cached {
            "已安装并已完成 AOT 编译缓存（冷启动 < 50ms）".to_string()
        } else {
            "已安装，首次执行时将自动生成 AOT 编译缓存".to_string()
        };

        RuntimeStatus {
            installed,
            runtime_dir: self.runtime_dir.clone(),
            version: WASI_PYTHON_VERSION.to_string(),
            cwasm_cached,
            total_disk_bytes,
            wasm_sha256_prefix,
            detail,
        }
    }

    /// 校验核心运行时文件（`python-snapshot.wasm`、`python.wasm`、`lib/python315.zip`）与已记录 SHA-256 是否一致
    pub fn verify_integrity(&self) -> Result<(), SandboxError> {
        if !self.is_installed() {
            return Err(SandboxError::RuntimeNotInstalled);
        }
        let checksums_path = self.checksums_path();
        let raw = fs::read_to_string(&checksums_path).map_err(|e| {
            SandboxError::IntegrityMismatch(format!(
                "无法读取校验清单 {}: {e}",
                checksums_path.display()
            ))
        })?;
        let mut verified = 0usize;
        for line in raw.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Some((expected_hex, rel_path)) = line.split_once("  ") else {
                continue;
            };
            let target = self.runtime_dir.join(rel_path.trim());
            if !target.is_file() {
                return Err(SandboxError::IntegrityMismatch(format!(
                    "缺少运行时文件: {rel_path}"
                )));
            }
            let actual_hex = sha256_file(&target).map_err(|e| {
                SandboxError::IntegrityMismatch(format!("读取 {rel_path} 失败: {e}"))
            })?;
            if !actual_hex.eq_ignore_ascii_case(expected_hex.trim()) {
                return Err(SandboxError::IntegrityMismatch(format!(
                    "{rel_path} 校验和不匹配（期望 {}，实际 {}）",
                    expected_hex.trim(),
                    actual_hex
                )));
            }
            verified += 1;
        }
        if verified < 2 {
            return Err(SandboxError::IntegrityMismatch(
                "校验清单记录不完整，请重新初始化运行时".to_string(),
            ));
        }
        Ok(())
    }

    /// 删除 `.cwasm` AOT 编译缓存
    pub fn clear_cwasm_cache(&self) -> Result<bool, SandboxError> {
        let cache = self.cwasm_cache_path();
        if cache.exists() {
            fs::remove_file(&cache).map_err(|e| {
                SandboxError::Internal(format!("清理 .cwasm 缓存失败 {}: {e}", cache.display()))
            })?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// 加载已验证的 `.cwasm` AOT 缓存；若缓存缺失或版本不兼容，则从 `python-snapshot.wasm` 重新编译并落盘
    pub fn load_or_compile_snapshot(&self, engine: &Engine) -> Result<Module, SandboxError> {
        static COMPILE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

        if !self.is_installed() {
            return Err(SandboxError::RuntimeNotInstalled);
        }
        let cwasm_path = self.cwasm_cache_path();
        if cwasm_path.is_file() {
            // SAFETY: `.cwasm` 仅由当前应用的 Wasmtime Engine 编译生成于私有目录内；
            // 若版本或 CPU 特性不匹配，deserialize_file 会返回 Err 并由下方回退重新编译。
            if let Ok(module) = unsafe { Module::deserialize_file(engine, &cwasm_path) } {
                return Ok(module);
            }
        }

        let _compile_guard = COMPILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        // 二次检查，防止并发调用同时编译 114MB Wasm 模块
        if cwasm_path.is_file() {
            match unsafe { Module::deserialize_file(engine, &cwasm_path) } {
                Ok(module) => return Ok(module),
                Err(err) => {
                    tracing::warn!(
                        path = %cwasm_path.display(),
                        error = %err,
                        "检测到过期或损坏的 .cwasm 缓存，正在自动重建"
                    );
                    let _ = fs::remove_file(&cwasm_path);
                }
            }
        }

        let snapshot_path = self.snapshot_wasm_path();
        tracing::info!(
            path = %snapshot_path.display(),
            "首次加载正在 AOT 编译 python-snapshot.wasm（通常耗时 1-4 秒）..."
        );
        let module = Module::from_file(engine, &snapshot_path)
            .map_err(|e| SandboxError::Internal(format!("编译 python-snapshot.wasm 失败: {e}")))?;

        if let Some(parent) = cwasm_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match module.serialize() {
            Ok(bytes) => {
                let tmp = cwasm_path.with_extension("cwasm.tmp");
                if fs::write(&tmp, &bytes).is_ok() {
                    let _ = fs::rename(&tmp, &cwasm_path);
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "序列化 .cwasm AOT 缓存失败，本次仅使用内存模块");
            }
        }
        Ok(module)
    }

    /// 从官方 `wasi-python v0.1.7` wheel 下载、校验固定 SHA-256 并原子解压到私有目录。
    /// 若已完整通过校验则直接幂等返回。
    pub async fn install_from_official_wheel(&self) -> Result<RuntimeStatus, SandboxError> {
        if self.is_installed() && self.verify_integrity().is_ok() {
            return Ok(self.status());
        }

        fs::create_dir_all(&self.runtime_dir).map_err(|e| {
            SandboxError::InstallFailed(format!(
                "创建运行时目录失败 {}: {e}",
                self.runtime_dir.display()
            ))
        })?;

        let wheel_tmp = self.runtime_dir.join(".wasi_python.whl.part");
        let _ = fs::remove_file(&wheel_tmp);

        let urls = [
            WASI_PYTHON_WHEEL_URL_PRIMARY,
            WASI_PYTHON_WHEEL_URL_FALLBACK,
        ];
        let mut last_err: Option<String> = None;
        let mut downloaded_ok = false;

        let client = reqwest::Client::builder()
            .user_agent(concat!("folio/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(std::time::Duration::from_secs(20))
            .timeout(std::time::Duration::from_secs(600))
            .build()
            .map_err(|e| SandboxError::InstallFailed(format!("创建 HTTP 客户端失败: {e}")))?;

        for url in urls {
            tracing::info!(
                url = url,
                "开始下载官方 wasi-python v{} 运行时...",
                WASI_PYTHON_VERSION
            );
            match download_and_verify_wheel(&client, url, &wheel_tmp, WASI_PYTHON_WHEEL_SHA256)
                .await
            {
                Ok(()) => {
                    downloaded_ok = true;
                    break;
                }
                Err(err) => {
                    tracing::warn!(url = url, error = %err, "下载或校验 wasi-python 失败，尝试下一个镜像");
                    last_err = Some(err.to_string());
                    let _ = fs::remove_file(&wheel_tmp);
                }
            }
        }

        if !downloaded_ok {
            return Err(SandboxError::InstallFailed(
                last_err.unwrap_or_else(|| "所有下载源均失败".to_string()),
            ));
        }

        // 在阻塞线程完成 ZIP 解压与原子写入
        let wheel_path = wheel_tmp.clone();
        let runtime_dir = self.runtime_dir.clone();
        let unpack_res = tokio::task::spawn_blocking(move || {
            let res = extract_wheel_artifacts(&wheel_path, &runtime_dir);
            let _ = fs::remove_file(&wheel_path);
            res
        })
        .await
        .map_err(|e| SandboxError::InstallFailed(format!("解压任务异常退出: {e}")))?;

        unpack_res?;
        self.verify_integrity()?;
        Ok(self.status())
    }
}

async fn download_and_verify_wheel(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    expected_sha256: &str,
) -> Result<(), SandboxError> {
    let mut resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| SandboxError::InstallFailed(format!("请求失败: {e}")))?;

    if !resp.status().is_success() {
        return Err(SandboxError::InstallFailed(format!(
            "HTTP 状态异常: {}",
            resp.status()
        )));
    }

    let mut file = File::create(dest)
        .map_err(|e| SandboxError::InstallFailed(format!("创建临时文件失败: {e}")))?;
    let mut hasher = Sha256::new();

    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| SandboxError::InstallFailed(format!("读取下载流失败: {e}")))?
    {
        file.write_all(&chunk)
            .map_err(|e| SandboxError::InstallFailed(format!("写入临时文件失败: {e}")))?;
        hasher.update(&chunk);
    }
    file.flush()
        .map_err(|e| SandboxError::InstallFailed(format!("刷新文件失败: {e}")))?;

    let actual_hex = hex::encode(hasher.finalize());
    if !actual_hex.eq_ignore_ascii_case(expected_sha256) {
        return Err(SandboxError::IntegrityMismatch(format!(
            "wheel SHA-256 校验失败（期望 {expected_sha256}，实际 {actual_hex}）"
        )));
    }
    Ok(())
}

fn extract_wheel_artifacts(wheel_path: &Path, runtime_dir: &Path) -> Result<(), SandboxError> {
    let file = File::open(wheel_path)
        .map_err(|e| SandboxError::InstallFailed(format!("打开 wheel 文件失败: {e}")))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| SandboxError::InstallFailed(format!("解析 wheel ZIP 失败: {e}")))?;

    // 确保 lib/ 只包含 python315.zip，防止无关文件污染 WASI preopen 目录
    let lib_dir = runtime_dir.join("lib");
    if lib_dir.exists() {
        fs::remove_dir_all(&lib_dir)
            .map_err(|e| SandboxError::InstallFailed(format!("清理旧 lib 目录失败: {e}")))?;
    }
    fs::create_dir_all(&lib_dir)
        .map_err(|e| SandboxError::InstallFailed(format!("创建 lib 目录失败: {e}")))?;

    // 解压关键 artifact 并立即计算各自 SHA-256
    let targets = [
        (
            "wasi_python/artifacts/python-snapshot.wasm",
            SNAPSHOT_WASM_FILE,
        ),
        ("wasi_python/artifacts/python.wasm", PLAIN_WASM_FILE),
        ("wasi_python/artifacts/python-stdlib.zip", STDLIB_ZIP_REL),
        ("wasi_python/artifacts/MANIFEST", "MANIFEST"),
    ];

    let mut checksum_lines = Vec::new();
    for (zip_entry, dest_rel) in targets {
        match archive.by_name(zip_entry) {
            Ok(mut entry) => {
                let dest_path = runtime_dir.join(dest_rel);
                if let Some(parent) = dest_path.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| SandboxError::InstallFailed(format!("创建父目录失败: {e}")))?;
                }
                let tmp_path = dest_path.with_extension("part");
                let mut out = File::create(&tmp_path).map_err(|e| {
                    SandboxError::InstallFailed(format!("写入 {dest_rel} 失败: {e}"))
                })?;
                let mut hasher = Sha256::new();
                let mut buf = [0u8; 64 * 1024];
                loop {
                    let n = entry.read(&mut buf).map_err(|e| {
                        SandboxError::InstallFailed(format!("解压 {zip_entry} 失败: {e}"))
                    })?;
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buf[..n]).map_err(|e| {
                        SandboxError::InstallFailed(format!("落盘 {dest_rel} 失败: {e}"))
                    })?;
                    hasher.update(&buf[..n]);
                }
                out.flush().map_err(|e| {
                    SandboxError::InstallFailed(format!("刷新 {dest_rel} 失败: {e}"))
                })?;
                drop(out);
                fs::rename(&tmp_path, &dest_path).map_err(|e| {
                    SandboxError::InstallFailed(format!("提交 {dest_rel} 失败: {e}"))
                })?;

                if dest_rel != "MANIFEST" {
                    checksum_lines.push(format!(
                        "{}  {}",
                        hex::encode(hasher.finalize()),
                        dest_rel
                    ));
                }
            }
            Err(_) if dest_rel == "MANIFEST" => {
                // MANIFEST 为可选文件
            }
            Err(err) => {
                return Err(SandboxError::InstallFailed(format!(
                    "wheel 中缺少必要组件 {zip_entry}: {err}"
                )));
            }
        }
    }

    // 清理旧的 .cwasm 缓存避免跨版本残留
    let cache_path = runtime_dir.join(CWASM_CACHE_REL);
    if cache_path.exists() {
        let _ = fs::remove_file(&cache_path);
    }

    fs::write(
        runtime_dir.join(CHECKSUMS_FILE),
        checksum_lines.join("\n") + "\n",
    )
    .map_err(|e| SandboxError::InstallFailed(format!("写入校验清单失败: {e}")))?;

    Ok(())
}

fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn dir_disk_usage(dir: &Path) -> u64 {
    if !dir.exists() {
        return 0;
    }
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                total = total.saturating_add(dir_disk_usage(&path));
            } else if let Ok(meta) = entry.metadata() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn default_app_data_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("folio");
    }

    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("folio");
    }

    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return PathBuf::from(xdg).join("folio");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("folio");
    }
    PathBuf::from(".folio-data")
}
