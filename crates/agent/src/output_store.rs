use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use sha2::{Digest, Sha256};
use uuid::Uuid;

/// 工具结果序列化超过该字节阈值后自动落盘并向模型返回紧凑头尾预览（12 KiB）。
pub const DEFAULT_OUTPUT_STORE_THRESHOLD: usize = 12 * 1024;

/// `output_query` 单次返回的文本封顶字节数（12 KiB）。
pub const DEFAULT_QUERY_MAX_BYTES: usize = 12 * 1024;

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

/// 长工具输出内容寻址本地文件存储器（严格按对话会话隔离 `out-N` 短引用）。
pub struct ToolOutputStore {
    base_dir: PathBuf,
    threshold_bytes: usize,
    query_max_bytes: usize,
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

        // 1. 幂等查重：同会话相同内容复用已有 ref_id
        if let Ok(guard) = self.sessions.lock()
            && let Some(bucket) = guard.get(session_id)
            && let Some(existing_ref) = bucket.by_sha.get(&sha256)
            && let Some(rec) = bucket.by_ref.get(existing_ref)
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
        let mut guard = match self.sessions.lock() {
            Ok(g) => g,
            Err(_) => return None,
        };
        let bucket = guard.entry(session_id.to_string()).or_default();
        if let Some(existing_ref) = bucket.by_sha.get(&sha256)
            && let Some(rec) = bucket.by_ref.get(existing_ref)
        {
            return Some(StoredOutputReceipt {
                ref_id: rec.ref_id.clone(),
                orig_bytes: rec.orig_bytes,
                line_count: rec.line_count,
            });
        }

        bucket.next_seq = bucket.next_seq.saturating_add(1);
        let ref_id = format!("out-{}", bucket.next_seq);
        let record = StoredOutputRecord {
            ref_id: ref_id.clone(),
            sha256: sha256.clone(),
            tool_name: tool_name.to_string(),
            orig_bytes,
            line_count,
            file_path: target_path,
        };
        bucket.by_sha.insert(sha256, ref_id.clone());
        bucket.by_ref.insert(ref_id.clone(), record);

        Some(StoredOutputReceipt {
            ref_id,
            orig_bytes,
            line_count,
        })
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

    pub fn clear_session(&self, session_id: &str) {
        if let Ok(mut guard) = self.sessions.lock() {
            guard.remove(session_id);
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
