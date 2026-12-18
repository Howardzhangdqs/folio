use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

use sha2::{Digest, Sha256};
use uuid::Uuid;

/// 计算任意字节切片的十六进制 SHA-256 摘要。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// 工具结果序列化超过该字节阈值后自动落盘并向模型返回紧凑头尾预览（12 KiB）。
pub const DEFAULT_OUTPUT_STORE_THRESHOLD: usize = 12 * 1024;

/// `output_query` 单次返回的文本封顶字节数（12 KiB）。
pub const DEFAULT_QUERY_MAX_BYTES: usize = 12 * 1024;

/// 本地磁盘缓存目录默认总容量上限（128 MiB），超出后按最近修改时间淘汰旧缓存。
pub const DEFAULT_MAX_DISK_BYTES: u64 = 128 * 1024 * 1024;

/// 预览头部与尾部最大保留字节数（UTF-8 字符边界安全）。
pub const PREVIEW_EDGE_BYTES: usize = 1024;

/// 落盘预览标记前缀。
pub const STORED_OUTPUT_MARKER: &str = "[STORED OUTPUT";

#[derive(Debug, Clone)]
pub struct StoredOutputRecord {
    pub ref_id: String,
    pub sha256: String,
    pub tool_name: String,
    pub orig_bytes: usize,
    pub line_count: usize,
    pub file_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredOutputReceipt {
    pub ref_id: String,
    pub orig_bytes: usize,
    pub line_count: usize,
}

#[derive(Debug, Default)]
struct SessionOutputBucket {
    next_seq: u64,
    by_ref: HashMap<String, StoredOutputRecord>,
    by_sha: HashMap<String, String>,
}

/// 长工具输出内容寻址本地文件存储器（严格按对话会话隔离 `out-N` 短引用，并带磁盘容量清理）。
pub struct ToolOutputStore {
    base_dir: PathBuf,
    threshold_bytes: usize,
    query_max_bytes: usize,
    max_disk_bytes: u64,
    sessions: Mutex<HashMap<String, SessionOutputBucket>>,
}

impl Default for ToolOutputStore {
    fn default() -> Self {
        Self::new(std::env::temp_dir().join("folio-tool-outputs"))
    }
}

impl ToolOutputStore {
    pub fn new(base_dir: impl Into<PathBuf>) -> Self {
        Self {
            base_dir: base_dir.into(),
            threshold_bytes: DEFAULT_OUTPUT_STORE_THRESHOLD,
            query_max_bytes: DEFAULT_QUERY_MAX_BYTES,
            max_disk_bytes: DEFAULT_MAX_DISK_BYTES,
            sessions: Mutex::new(HashMap::new()),
        }
    }

    pub fn with_threshold(mut self, bytes: usize) -> Self {
        self.threshold_bytes = bytes;
        self
    }

    pub fn with_query_max_bytes(mut self, bytes: usize) -> Self {
        self.query_max_bytes = bytes;
        self
    }

    pub fn with_max_disk_bytes(mut self, bytes: u64) -> Self {
        self.max_disk_bytes = bytes;
        self
    }

    pub fn threshold_bytes(&self) -> usize {
        self.threshold_bytes
    }

    pub fn query_max_bytes(&self) -> usize {
        self.query_max_bytes
    }

    pub fn base_dir(&self) -> &PathBuf {
        &self.base_dir
    }

    /// 将长工具输出内容脱敏后按 SHA-256 内容寻址落盘，返回当前会话专属 `out-N` 回执；
    /// 失败仅记录告警并返回 `None`，由调用方降级为本地截断。
    pub fn store(
        &self,
        session_id: &str,
        tool_name: &str,
        content: &str,
    ) -> Option<StoredOutputReceipt> {
        let mut hasher = Sha256::new();
        hasher.update(content.as_bytes());
        let sha256 = hex::encode(hasher.finalize());
        let orig_bytes = content.len();
        let line_count = count_lines_inclusive(content);

        // 1. 幂等查重：同会话相同内容复用已有 ref_id（前提是磁盘文件仍在）
        if let Ok(guard) = self.sessions.lock()
            && let Some(bucket) = guard.get(session_id)
            && let Some(existing_ref) = bucket.by_sha.get(&sha256)
            && let Some(rec) = bucket.by_ref.get(existing_ref)
            && rec.file_path.is_file()
        {
            return Some(StoredOutputReceipt {
                ref_id: rec.ref_id.clone(),
                orig_bytes: rec.orig_bytes,
                line_count: rec.line_count,
            });
        }

        // 2. 原子写盘（先写临时文件再 rename，确保后续读到则文件必完整）
        if let Err(err) = fs::create_dir_all(&self.base_dir) {
            tracing::warn!(error = %err, dir = %self.base_dir.display(), "创建 tool_outputs 目录失败");
            return None;
        }
        let target_path = self.base_dir.join(format!("{sha256}.txt"));
        let already_complete = fs::metadata(&target_path)
            .map(|m| m.is_file() && m.len() as usize == orig_bytes)
            .unwrap_or(false);
        if !already_complete {
            let tmp_path = self
                .base_dir
                .join(format!("{sha256}.tmp.{}", Uuid::new_v4().simple()));
            if let Err(err) = fs::write(&tmp_path, content.as_bytes()) {
                tracing::warn!(error = %err, "写入 tool_output 临时文件失败");
                let _ = fs::remove_file(&tmp_path);
                return None;
            }
            if let Err(err) = fs::rename(&tmp_path, &target_path) {
                tracing::warn!(error = %err, "原子重命名 tool_output 文件失败");
                let _ = fs::remove_file(&tmp_path);
                return None;
            }
        }

        // 3. 写入会话索引
        let receipt = {
            let mut guard = match self.sessions.lock() {
                Ok(g) => g,
                Err(_) => return None,
            };
            let bucket = guard.entry(session_id.to_string()).or_default();
            if let Some(existing_ref) = bucket.by_sha.get(&sha256)
                && let Some(rec) = bucket.by_ref.get(existing_ref)
            {
                Some(StoredOutputReceipt {
                    ref_id: rec.ref_id.clone(),
                    orig_bytes: rec.orig_bytes,
                    line_count: rec.line_count,
                })
            } else {
                bucket.next_seq = bucket.next_seq.saturating_add(1);
                let ref_id = format!("out-{}", bucket.next_seq);
                let record = StoredOutputRecord {
                    ref_id: ref_id.clone(),
                    sha256: sha256.clone(),
                    tool_name: tool_name.to_string(),
                    orig_bytes,
                    line_count,
                    file_path: target_path.clone(),
                };
                bucket.by_sha.insert(sha256.clone(), ref_id.clone());
                bucket.by_ref.insert(ref_id.clone(), record);

                Some(StoredOutputReceipt {
                    ref_id,
                    orig_bytes,
                    line_count,
                })
            }
        };

        // 4. 按目录配额淘汰最旧未保留文件（保留当前刚写入的 sha256）
        self.prune_disk_if_needed(&sha256);

        receipt
    }

    pub fn find(&self, session_id: &str, ref_id: &str) -> Option<StoredOutputRecord> {
        self.sessions.lock().ok().and_then(|g| {
            g.get(session_id)
                .and_then(|b| b.by_ref.get(ref_id))
                .cloned()
        })
    }

    /// 读取当前会话对应 `ref_id` 的完整文本，校验磁盘字节长度一致性。
    pub fn read_content(
        &self,
        session_id: &str,
        ref_id: &str,
    ) -> Result<(StoredOutputRecord, String), String> {
        let rec = self.find(session_id, ref_id).ok_or_else(|| {
            format!(
                "unknown stored-output ref \"{ref_id}\" in this session: no stored output matches this reference. References like \"out-1\" are strictly scoped to the current conversation."
            )
        })?;

        let raw = fs::read_to_string(&rec.file_path).map_err(|e| {
            format!(
                "failed to read stored output file `{}`: {e}",
                rec.file_path.display()
            )
        })?;
        if raw.len() != rec.orig_bytes {
            return Err(format!(
                "stored-output integrity check failed (read {} bytes, expected {})",
                raw.len(),
                rec.orig_bytes
            ));
        }
        Ok((rec, raw))
    }

    /// 清空指定会话索引，并回收不再被任何其他活跃会话引用的磁盘 `.txt` 文件。
    pub fn clear_session(&self, session_id: &str) {
        let (removed_paths, still_referenced): (Vec<PathBuf>, HashSet<PathBuf>) = {
            let Ok(mut guard) = self.sessions.lock() else {
                return;
            };
            let removed = guard
                .remove(session_id)
                .map(|b| b.by_ref.into_values().map(|r| r.file_path).collect())
                .unwrap_or_default();
            let active: HashSet<PathBuf> = guard
                .values()
                .flat_map(|b| b.by_ref.values().map(|r| r.file_path.clone()))
                .collect();
            (removed, active)
        };

        for path in removed_paths {
            if !still_referenced.contains(&path) {
                let _ = fs::remove_file(path);
            }
        }
    }

    /// 当缓存目录总字节数超出 `max_disk_bytes` 时，按修改时间升序删除未被活跃引用的最旧文件。
    fn prune_disk_if_needed(&self, protect_sha: &str) {
        if self.max_disk_bytes == 0 {
            return;
        }
        let Ok(entries) = fs::read_dir(&self.base_dir) else {
            return;
        };

        let protect_name = format!("{protect_sha}.txt");
        let mut total_bytes = 0u64;
        let mut files: Vec<(PathBuf, u64, SystemTime, bool)> = Vec::new();

        for ent in entries.flatten() {
            let path = ent.path();
            if !path.is_file() {
                continue;
            }
            let Ok(meta) = ent.metadata() else {
                continue;
            };
            let size = meta.len();
            total_bytes = total_bytes.saturating_add(size);
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let protected = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == protect_name);
            files.push((path, size, mtime, protected));
        }

        if total_bytes <= self.max_disk_bytes {
            return;
        }

        files.sort_by_key(|(_, _, mtime, _)| *mtime);
        for (path, size, _, protected) in files {
            if total_bytes <= self.max_disk_bytes {
                break;
            }
            if protected {
                continue;
            }
            if fs::remove_file(&path).is_ok() {
                total_bytes = total_bytes.saturating_sub(size);
            }
        }
    }
}

pub fn count_lines_inclusive(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    text.split('\n').count()
}

/// 向下对齐至有效 UTF-8 字符边界（用于头截断）。
pub fn floor_char_boundary(text: &str, mut idx: usize) -> usize {
    idx = idx.min(text.len());
    while !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// 向上对齐至有效 UTF-8 字符边界（用于尾截断）。
pub fn ceil_char_boundary(text: &str, mut idx: usize) -> usize {
    idx = idx.min(text.len());
    while !text.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

/// 生成供 LLM 上下文消费的紧凑头尾预览（head <= 1024B + omitted 元数据 + tail <= 1024B）。
pub fn build_preview(stored: &StoredOutputReceipt, content: &str) -> String {
    let total = content.len();
    let head_end = floor_char_boundary(content, PREVIEW_EDGE_BYTES);
    let tail_start =
        ceil_char_boundary(content, total.saturating_sub(PREVIEW_EDGE_BYTES)).max(head_end);
    let head = &content[..head_end];
    let tail = &content[tail_start..];
    let omitted = stored.orig_bytes.saturating_sub(head.len() + tail.len());

    format!(
        "{STORED_OUTPUT_MARKER} ref=\"{}\" size={} lines={}]\n{}\n[... {} bytes omitted ({} lines) — use `output_query` (op=head|tail|lines|grep|wc|json_path) to inspect ...]\n{}",
        stored.ref_id, stored.orig_bytes, stored.line_count, head, omitted, stored.line_count, tail,
    )
}

/// 当落盘不可用时的降级头尾安全截断。
pub fn build_fallback_truncation(content: &str) -> String {
    let total = content.len();
    let head_end = floor_char_boundary(content, PREVIEW_EDGE_BYTES);
    let tail_start =
        ceil_char_boundary(content, total.saturating_sub(PREVIEW_EDGE_BYTES)).max(head_end);
    let head = &content[..head_end];
    let tail = &content[tail_start..];
    let omitted = total.saturating_sub(head.len() + tail.len());
    format!("{head}\n[... {omitted} bytes omitted ...]\n{tail}")
}

#[cfg(test)]
mod tests {
    use super::ToolOutputStore;

    #[test]
    fn clear_session_and_disk_cap_prune_unreferenced_files() {
        let tmp = std::env::temp_dir().join(format!(
            "folio-out-store-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let store = ToolOutputStore::new(&tmp)
            .with_threshold(10)
            .with_max_disk_bytes(64);

        let r1 = store.store("sess-a", "test_tool", &"A".repeat(40)).unwrap();
        let rec1 = store.find("sess-a", &r1.ref_id).unwrap();
        assert!(rec1.file_path.exists());

        // 超过 64B 上限写入第二个大输出，旧文件应被淘汰
        let r2 = store.store("sess-b", "test_tool", &"B".repeat(50)).unwrap();
        let rec2 = store.find("sess-b", &r2.ref_id).unwrap();
        assert!(rec2.file_path.exists());
        assert!(!rec1.file_path.exists());

        // 清理 sess-b 后磁盘文件随之清理
        store.clear_session("sess-b");
        assert!(!rec2.file_path.exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
