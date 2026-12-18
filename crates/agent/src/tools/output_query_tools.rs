use std::sync::Arc;

use regex::RegexBuilder;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::models::ToolOutput;
use crate::output_store::floor_char_boundary;
use crate::tools::ToolRuntimeEnv;

const DEFAULT_N: usize = 50;
const MAX_N: usize = 500;
const GREP_NOTE_RESERVE: usize = 48;

/// 对已落盘工具输出的检索算子。
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutputQueryOp {
    Head,
    Tail,
    Lines,
    Grep,
    Wc,
    JsonPath,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OutputQueryInput {
    /// Stored-output reference ID (e.g. `"out-1"`, scoped strictly to the current conversation)
    #[serde(rename = "ref")]
    pub ref_id: String,
    /// Query operator: `"head"`, `"tail"`, `"lines"`, `"grep"`, `"wc"`, or `"json_path"`
    pub op: OutputQueryOp,
    /// Number of lines for `op="head"` or `op="tail"` (default 50, max 500)
    #[serde(default)]
    pub n: Option<usize>,
    /// Inclusive 1-based start line number for `op="lines"`
    #[serde(default)]
    pub start: Option<usize>,
    /// Inclusive 1-based end line number for `op="lines"`
    #[serde(default)]
    pub end: Option<usize>,
    /// Rust regex pattern for `op="grep"` (per-line search)
    #[serde(default)]
    pub pattern: Option<String>,
    /// Case-insensitive regex matching for `op="grep"` (default false)
    #[serde(default)]
    pub ignore_case: Option<bool>,
    /// Dot-separated JSON path for `op="json_path"` (e.g. `"content.candles.0"` or empty for root structure)
    #[serde(default)]
    pub path: Option<String>,
}

/// 按按需切片/正则/结构路径检索本会话已落盘的超大工具输出，结果严格封顶 12 KiB。
pub async fn run_output_query(
    env: Arc<ToolRuntimeEnv>,
    input: OutputQueryInput,
) -> Result<ToolOutput, String> {
    let ref_id = input.ref_id.trim().to_string();
    let ref_valid = ref_id.strip_prefix("out-").is_some_and(|digits| {
        !digits.is_empty() && digits.len() <= 16 && digits.bytes().all(|b| b.is_ascii_digit())
    });
    if !ref_valid {
        return Err(format!(
            "Invalid `ref` ({ref_id:?}): expected \"out-\" followed by 1..16 digits from a `[STORED OUTPUT ref=\"out-...\"]` marker in this conversation."
        ));
    }

    let op = match input.op {
        OutputQueryOp::Head => "head",
        OutputQueryOp::Tail => "tail",
        OutputQueryOp::Lines => "lines",
        OutputQueryOp::Grep => "grep",
        OutputQueryOp::Wc => "wc",
        OutputQueryOp::JsonPath => "json_path",
    }
    .to_string();

    let (record, content) = env
        .output_store
        .read_content(&env.kernel_session_id, &ref_id)?;
    let cap = env.output_store.query_max_bytes();
    let lines: Vec<&str> = if content.is_empty() {
        Vec::new()
    } else {
        content.split('\n').collect()
    };
    let total_lines = lines.len();

    let raw_result = match op.as_str() {
        "wc" => format!(
            "ref={} tool={} lines={} bytes={}",
            record.ref_id, record.tool_name, record.line_count, record.orig_bytes
        ),
        "head" => {
            let n = input.n.unwrap_or(DEFAULT_N).clamp(1, MAX_N);
            let slice = &lines[..n.min(total_lines)];
            format_numbered_lines(slice, 1)
        }
        "tail" => {
            let n = input.n.unwrap_or(DEFAULT_N).clamp(1, MAX_N);
            let start_idx = total_lines.saturating_sub(n);
            let slice = &lines[start_idx..];
            format_numbered_lines(slice, start_idx + 1)
        }
        "lines" => {
            let start = input.start.ok_or_else(|| {
                "`start` is required for op=\"lines\" (1-based, inclusive)".to_string()
            })?;
            let end = input.end.ok_or_else(|| {
                "`end` is required for op=\"lines\" (1-based, inclusive)".to_string()
            })?;
            if start < 1 {
                return Err(format!("`start` must be >= 1 (got {start})"));
            }
            if end < start {
                return Err(format!(
                    "`start` must be <= `end` (got start={start}, end={end})"
                ));
            }
            if total_lines == 0 || start > total_lines {
                format!("(no lines in range {start}..={end}; total_lines={total_lines})")
            } else {
                let start_idx = start - 1;
                let end_idx = end.min(total_lines);
                format_numbered_lines(&lines[start_idx..end_idx], start)
            }
        }
        "grep" => {
            let pattern_raw = input
                .pattern
                .as_deref()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "`pattern` is required for op=\"grep\"".to_string())?;
            let re = RegexBuilder::new(pattern_raw)
                .case_insensitive(input.ignore_case.unwrap_or(false))
                .build()
                .map_err(|e| format!("Invalid regex `{pattern_raw}`: {e}"))?;

            let mut total_matches = 0usize;
            let mut formatted = String::new();
            let mut shown = 0usize;
            let mut budget_full = false;

            for (idx, line) in lines.iter().enumerate() {
                if re.is_match(line) {
                    total_matches += 1;
                    if !budget_full {
                        let entry = format!("{}: {}", idx + 1, line);
                        let sep = if formatted.is_empty() { 0 } else { 1 };
                        if cap != 0 && formatted.len() + sep + entry.len() + GREP_NOTE_RESERVE > cap
                        {
                            budget_full = true;
                        } else {
                            if sep == 1 {
                                formatted.push('\n');
                            }
                            formatted.push_str(&entry);
                            shown += 1;
                        }
                    }
                }
            }
            let note = format!("showing {shown} of {total_matches} matches");
            if cap != 0 && formatted.len() + 1 + note.len() > cap {
                let cut = floor_char_boundary(&formatted, cap.saturating_sub(note.len() + 1));
                formatted.truncate(cut);
            }
            if !formatted.is_empty() {
                formatted.push('\n');
            }
            formatted.push_str(&note);
            return Ok(ToolOutput {
                summary: format!(
                    "Queried `{}` (op=grep, tool={}): {}",
                    record.ref_id, record.tool_name, note
                ),
                artifact_ids: Vec::new(),
                evidence: Vec::new(),
                structured_data: json!({
                    "ref": record.ref_id,
                    "op": "grep",
                    "total_lines": total_lines,
                    "orig_bytes": record.orig_bytes,
                    "result": formatted,
                }),
            });
        }
        "json_path" => {
            let root: Value = serde_json::from_str(&content).map_err(|e| {
                format!("Stored output `{}` is not valid JSON ({e}); use op=head|tail|lines|grep instead", record.ref_id)
            })?;
            let path_str = input.path.as_deref().map(str::trim).unwrap_or("");
            let target = navigate_json_path(&root, path_str)?;
            summarize_json_node(target)
        }
        _ => unreachable!(),
    };

    let bounded = cap_with_notice(raw_result, cap);
    Ok(ToolOutput {
        summary: format!(
            "Queried `{}` (op={}, tool={}, total_lines={}, orig_bytes={})",
            record.ref_id, op, record.tool_name, total_lines, record.orig_bytes
        ),
        artifact_ids: Vec::new(),
        evidence: Vec::new(),
        structured_data: json!({
            "ref": record.ref_id,
            "op": op,
            "total_lines": total_lines,
            "orig_bytes": record.orig_bytes,
            "result": bounded,
        }),
    })
}

fn format_numbered_lines(slice: &[&str], first_line_no: usize) -> String {
    if slice.is_empty() {
        return "(empty)".to_string();
    }
    let mut out = String::new();
    for (offset, line) in slice.iter().enumerate() {
        if offset > 0 {
            out.push('\n');
        }
        out.push_str(&format!("{}: {}", first_line_no + offset, line));
    }
    out
}

fn cap_with_notice(mut text: String, cap: usize) -> String {
    if cap == 0 || text.len() <= cap {
        return text;
    }
    let cut = floor_char_boundary(&text, cap);
    text.truncate(cut);
    text.push_str(&format!(
        "\n[output_query: result truncated at {cap} bytes — narrow start/end, reduce n, or use grep/json_path]"
    ));
    text
}

fn navigate_json_path<'a>(root: &'a Value, path: &str) -> Result<&'a Value, String> {
    if path.is_empty() || path == "." || path == "$" {
        return Ok(root);
    }
    let clean = path.trim_start_matches("$.").trim_start_matches('.');
    let mut cur = root;
    for seg in clean.split('.').filter(|s| !s.is_empty()) {
        match cur {
            Value::Object(map) => {
                cur = map.get(seg).ok_or_else(|| {
                    let keys: Vec<&str> = map.keys().take(12).map(String::as_str).collect();
                    format!(
                        "JSON path segment `{seg}` not found in `{path}`; available keys: {:?}",
                        keys
                    )
                })?;
            }
            Value::Array(arr) => {
                let idx: usize = seg.parse().map_err(|_| {
                    format!(
                        "JSON path segment `{seg}` must be an array index (0..{})",
                        arr.len()
                    )
                })?;
                cur = arr.get(idx).ok_or_else(|| {
                    format!("Array index {idx} out of bounds (len={})", arr.len())
                })?;
            }
            other => {
                return Err(format!(
                    "Cannot traverse `{seg}` into primitive JSON value: {other}"
                ));
            }
        }
    }
    Ok(cur)
}

fn summarize_json_node(val: &Value) -> String {
    match val {
        Value::Object(map) => {
            let mut summary = serde_json::Map::new();
            for (k, v) in map {
                let compact = match v {
                    Value::Array(arr) if arr.len() > 6 => json!({
                        "_type": "array",
                        "len": arr.len(),
                        "head_2": arr.iter().take(2).collect::<Vec<_>>(),
                        "tail_1": arr.last(),
                    }),
                    Value::Object(inner) if inner.len() > 25 => json!({
                        "_type": "object",
                        "key_count": inner.len(),
                        "sample_keys": inner.keys().take(15).collect::<Vec<_>>(),
                    }),
                    other => other.clone(),
                };
                summary.insert(k.clone(), compact);
            }
            serde_json::to_string_pretty(&Value::Object(summary)).unwrap_or_default()
        }
        Value::Array(arr) if arr.len() > 10 => {
            let compact = json!({
                "_type": "array",
                "len": arr.len(),
                "head_3": arr.iter().take(3).collect::<Vec<_>>(),
                "tail_2": arr.iter().skip(arr.len().saturating_sub(2)).collect::<Vec<_>>(),
            });
            serde_json::to_string_pretty(&compact).unwrap_or_default()
        }
        other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
    }
}
