use std::sync::Arc;

use chrono::Utc;
use regex::RegexBuilder;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use folio_finance::{DataOriginKind, EvidenceRef};
use folio_storage::{WorkspaceFileDao, WorkspaceFileRecord};

use crate::models::ToolOutput;
use crate::output_store::floor_char_boundary;
use crate::tools::ToolRuntimeEnv;

const DEFAULT_LINES_N: usize = 50;
const MAX_LINES_N: usize = 200;
const DEFAULT_SEARCH_LIMIT: usize = 15;
const MAX_SEARCH_LIMIT: usize = 40;
const MAX_QUERY_BYTES: usize = 12 * 1024;
const MAX_READABLE_FILE_BYTES: u64 = 32 * 1024 * 1024;
const GREP_NOTE_RESERVE: usize = 64;

/// 列出用户导入到当前工作区本地资料库的文件。
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListWorkspaceFilesInput {
    /// Optional case-insensitive filter matched against file name, summary, or schema hint
    #[serde(default)]
    pub query: Option<String>,
}

/// 本地导入研究文件的检索算子。
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceFileQueryOp {
    /// Return metadata, schema summary, and structure preview (recommended first call for large files)
    Info,
    /// Return the first `n` lines (default 50, max 200)
    Head,
    /// Return the last `n` lines (default 50, max 200)
    Tail,
    /// Return inclusive 1-based line slice [`start`..=`end`]
    Lines,
    /// Search matching lines with a Rust regex pattern
    Grep,
    /// Inspect a dot-separated JSON path (e.g. `"stats"`, `"quality.notices"`, `"nodes.0"`)
    JsonPath,
    /// Search JSON arrays or objects (e.g. industry graph `nodes` or `edges`) by keyword with compact projections
    JsonSearch,
}

/// 按需安全读取用户显式导入到工作区的本地研究资料（结果封顶 12 KiB）。
#[derive(Debug, Deserialize, JsonSchema)]
pub struct WorkspaceFileQueryInput {
    /// Imported file ID (e.g. `"file-..."`) or exact file name from `list_workspace_files`
    pub file_id: String,
    /// Query operator: `"info"`, `"head"`, `"tail"`, `"lines"`, `"grep"`, `"json_path"`, or `"json_search"`
    pub op: WorkspaceFileQueryOp,
    /// Line count for `op="head"` or `op="tail"` (default 50, max 200)
    #[serde(default)]
    pub n: Option<usize>,
    /// Inclusive 1-based start line number for `op="lines"`
    #[serde(default)]
    pub start: Option<usize>,
    /// Inclusive 1-based end line number for `op="lines"`
    #[serde(default)]
    pub end: Option<usize>,
    /// Rust regex pattern for `op="grep"`
    #[serde(default)]
    pub pattern: Option<String>,
    /// Case-insensitive matching for `op="grep"` (default true)
    #[serde(default)]
    pub ignore_case: Option<bool>,
    /// Context lines before/after each `grep` match (0..=5, default 0)
    #[serde(default)]
    pub context_lines: Option<usize>,
    /// Dot-separated JSON path for `op="json_path"` or target array path (e.g. `"nodes"`, `"edges"`) for `op="json_search"`
    #[serde(default)]
    pub path: Option<String>,
    /// Case-insensitive keyword for `op="json_search"`
    #[serde(default)]
    pub query: Option<String>,
    /// Optional specific field name inside each JSON item to inspect during `op="json_search"`
    #[serde(default)]
    pub field: Option<String>,
    /// Max matched items to return for `op="json_search"` (default 15, max 40)
    #[serde(default)]
    pub limit: Option<usize>,
}

pub async fn run_list_workspace_files(
    env: Arc<ToolRuntimeEnv>,
    input: ListWorkspaceFilesInput,
) -> Result<ToolOutput, String> {
    let dao = WorkspaceFileDao::new(&env.storage);
    let all = dao
        .list(50)
        .await
        .map_err(|e| format!("Failed to list workspace files: {e}"))?;

    let q = input
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);

    let filtered: Vec<&WorkspaceFileRecord> = all
        .iter()
        .filter(|rec| match &q {
            None => true,
            Some(kw) => {
                rec.name.to_lowercase().contains(kw)
                    || rec.summary.to_lowercase().contains(kw)
                    || rec
                        .schema_hint
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(kw)
            }
        })
        .collect();

    let items: Vec<Value> = filtered
        .iter()
        .map(|f| {
            json!({
                "id": f.id,
                "name": f.name,
                "extension": f.extension,
                "mime_type": f.mime_type,
                "size_bytes": f.size_bytes,
                "line_count": f.line_count,
                "schema_hint": f.schema_hint,
                "summary": f.summary,
                "updated_at": f.updated_at,
            })
        })
        .collect();

    Ok(ToolOutput {
        summary: format!("Found {} imported workspace file(s)", items.len()),
        artifact_ids: Vec::new(),
        evidence: Vec::new(),
        structured_data: json!({
            "count": items.len(),
            "files": items,
        }),
    })
}

pub async fn run_query_workspace_file(
    env: Arc<ToolRuntimeEnv>,
    input: WorkspaceFileQueryInput,
) -> Result<ToolOutput, String> {
    let file_key = input.file_id.trim();
    if file_key.is_empty() {
        return Err("`file_id` must not be empty; call `list_workspace_files` first.".to_string());
    }
    if file_key.contains('/') || file_key.contains('\\') || file_key.contains("..") {
        return Err(format!(
            "Invalid `file_id` ({file_key:?}): arbitrary filesystem paths are not allowed; pass an imported file ID or exact file name from `list_workspace_files`."
        ));
    }

    let dao = WorkspaceFileDao::new(&env.storage);
    let rec = dao
        .find_by_id_or_name(file_key)
        .await
        .map_err(|e| format!("Failed to look up workspace file `{file_key}`: {e}"))?
        .ok_or_else(|| {
            format!(
                "Workspace file `{file_key}` not found; call `list_workspace_files` to inspect imported files."
            )
        })?;

    let meta = tokio::fs::metadata(&rec.stored_path)
        .await
        .map_err(|e| format!("Stored file `{}` is unavailable on disk: {e}", rec.name))?;
    if meta.len() > MAX_READABLE_FILE_BYTES {
        return Err(format!(
            "Workspace file `{}` is {} bytes (> 32 MiB limit).",
            rec.name,
            meta.len()
        ));
    }

    let content = tokio::fs::read_to_string(&rec.stored_path)
        .await
        .map_err(|e| format!("Failed to read UTF-8 text from `{}`: {e}", rec.name))?;

    let op_name = match input.op {
        WorkspaceFileQueryOp::Info => "info",
        WorkspaceFileQueryOp::Head => "head",
        WorkspaceFileQueryOp::Tail => "tail",
        WorkspaceFileQueryOp::Lines => "lines",
        WorkspaceFileQueryOp::Grep => "grep",
        WorkspaceFileQueryOp::JsonPath => "json_path",
        WorkspaceFileQueryOp::JsonSearch => "json_search",
    };

    let lines: Vec<&str> = if content.is_empty() {
        Vec::new()
    } else {
        content.split('\n').collect()
    };
    let total_lines = lines.len();

    let raw_result = match input.op {
        WorkspaceFileQueryOp::Info => build_file_info_text(&rec, &content, &lines),
        WorkspaceFileQueryOp::Head => {
            let n = input.n.unwrap_or(DEFAULT_LINES_N).clamp(1, MAX_LINES_N);
            format_numbered_lines(&lines[..n.min(total_lines)], 1)
        }
        WorkspaceFileQueryOp::Tail => {
            let n = input.n.unwrap_or(DEFAULT_LINES_N).clamp(1, MAX_LINES_N);
            let start_idx = total_lines.saturating_sub(n);
            format_numbered_lines(&lines[start_idx..], start_idx + 1)
        }
        WorkspaceFileQueryOp::Lines => {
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
        WorkspaceFileQueryOp::Grep => {
            let pattern_raw = input
                .pattern
                .as_deref()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "`pattern` is required for op=\"grep\"".to_string())?;
            let ignore_case = input.ignore_case.unwrap_or(true);
            let ctx = input.context_lines.unwrap_or(0).min(5);
            let re = RegexBuilder::new(pattern_raw)
                .case_insensitive(ignore_case)
                .build()
                .map_err(|e| format!("Invalid regex `{pattern_raw}`: {e}"))?;

            let mut total_matches = 0usize;
            let mut matched_indices = Vec::new();
            for (idx, line) in lines.iter().enumerate() {
                if re.is_match(line) {
                    total_matches += 1;
                    matched_indices.push(idx);
                }
            }

            let mut formatted = String::new();
            let mut shown_matches = 0usize;
            let mut last_printed_end = 0usize;
            'outer: for m_idx in matched_indices {
                let win_start = m_idx.saturating_sub(ctx);
                let win_end = (m_idx + ctx + 1).min(total_lines);
                if win_start > last_printed_end && !formatted.is_empty() && ctx > 0 {
                    formatted.push_str("\n---");
                }
                let start_from = win_start.max(last_printed_end);
                for (i, line) in lines.iter().enumerate().take(win_end).skip(start_from) {
                    let marker = if i == m_idx { ":" } else { "-" };
                    let entry = format!("{}{} {}", i + 1, marker, line);
                    let sep = if formatted.is_empty() { 0 } else { 1 };
                    if formatted.len() + sep + entry.len() + GREP_NOTE_RESERVE > MAX_QUERY_BYTES {
                        break 'outer;
                    }
                    if sep == 1 {
                        formatted.push('\n');
                    }
                    formatted.push_str(&entry);
                }
                last_printed_end = win_end;
                shown_matches += 1;
            }

            let note = format!("showing {shown_matches} of {total_matches} matches");
            if formatted.len() + 1 + note.len() > MAX_QUERY_BYTES {
                let cut =
                    floor_char_boundary(&formatted, MAX_QUERY_BYTES.saturating_sub(note.len() + 1));
                formatted.truncate(cut);
            }
            if !formatted.is_empty() {
                formatted.push('\n');
            }
            formatted.push_str(&note);
            formatted
        }
        WorkspaceFileQueryOp::JsonPath => {
            let root: Value = serde_json::from_str(&content).map_err(|e| {
                format!(
                    "File `{}` is not valid JSON ({e}); use op=info|head|tail|lines|grep instead",
                    rec.name
                )
            })?;
            let path_str = input.path.as_deref().map(str::trim).unwrap_or("");
            let target = navigate_json_path(&root, path_str)?;
            summarize_json_node(target)
        }
        WorkspaceFileQueryOp::JsonSearch => {
            let root: Value = serde_json::from_str(&content).map_err(|e| {
                format!(
                    "File `{}` is not valid JSON ({e}); use op=grep|lines instead",
                    rec.name
                )
            })?;
            let kw = input
                .query
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "`query` is required for op=\"json_search\"".to_string())?;
            let limit = input
                .limit
                .unwrap_or(DEFAULT_SEARCH_LIMIT)
                .clamp(1, MAX_SEARCH_LIMIT);
            run_json_search(
                &root,
                input.path.as_deref(),
                kw,
                input.field.as_deref(),
                limit,
            )?
        }
    };

    let bounded = cap_with_notice(raw_result, MAX_QUERY_BYTES);
    let ev = EvidenceRef {
        id: Uuid::new_v4().to_string(),
        symbol: "WORKSPACE".to_string(),
        metric: format!("workspace_file:{}", rec.name),
        value_text: format!("{} bytes / {} lines", rec.size_bytes, rec.line_count),
        currency: None,
        period: Some("IMPORTED".to_string()),
        fiscal_year: None,
        formula: None,
        source: format!("WorkspaceFile:{}", rec.name),
        endpoint: format!("file:{}#{}", rec.id, op_name),
        origin_kind: DataOriginKind::UserAssumption,
        retrieved_at: Utc::now(),
    };

    Ok(ToolOutput {
        summary: format!(
            "Queried imported file `{}` (id={}, op={}, total_lines={}, bytes={})",
            rec.name, rec.id, op_name, total_lines, rec.size_bytes
        ),
        artifact_ids: Vec::new(),
        evidence: vec![ev],
        structured_data: json!({
            "file_id": rec.id,
            "name": rec.name,
            "op": op_name,
            "schema_hint": rec.schema_hint,
            "total_lines": total_lines,
            "size_bytes": rec.size_bytes,
            "result": bounded,
        }),
    })
}

fn build_file_info_text(rec: &WorkspaceFileRecord, content: &str, lines: &[&str]) -> String {
    let mut header = format!(
        "File: {} (id={}, ext={}, mime={}, size={} bytes, lines={})\nSummary: {}\n",
        rec.name, rec.id, rec.extension, rec.mime_type, rec.size_bytes, rec.line_count, rec.summary
    );
    if let Some(hint) = &rec.schema_hint {
        header.push_str(&format!("Schema hint: {hint}\n"));
    }

    if let Ok(root) = serde_json::from_str::<Value>(content) {
        header.push_str("\nJSON Structure:\n");
        if is_industry_graph(&root) {
            let mut graph_meta = Map::new();
            for key in [
                "graph_id",
                "title",
                "slug",
                "schema_version",
                "lifecycle_status",
                "standardized_at",
            ] {
                if let Some(v) = root.get(key) {
                    graph_meta.insert(key.to_string(), v.clone());
                }
            }
            if let Some(nodes) = root.get("nodes").and_then(|v| v.as_array()) {
                graph_meta.insert("nodes_len".to_string(), json!(nodes.len()));
            }
            if let Some(edges) = root.get("edges").and_then(|v| v.as_array()) {
                graph_meta.insert("edges_len".to_string(), json!(edges.len()));
            }
            if let Some(stats) = root.get("stats") {
                graph_meta.insert("stats".to_string(), stats.clone());
            }
            if let Some(quality) = root.get("quality") {
                graph_meta.insert(
                    "quality_notices".to_string(),
                    quality.get("notices").cloned().unwrap_or(Value::Null),
                );
                graph_meta.insert(
                    "quality_status".to_string(),
                    quality.get("status").cloned().unwrap_or(Value::Null),
                );
            }
            if let Some(research) = root.get("research").and_then(|v| v.as_object()) {
                let mut r_compact = Map::new();
                for rk in [
                    "window",
                    "coverage_note",
                    "data_point_count",
                    "event_count",
                    "logic_count",
                    "source_count",
                ] {
                    if let Some(rv) = research.get(rk) {
                        r_compact.insert(rk.to_string(), rv.clone());
                    }
                }
                graph_meta.insert("research".to_string(), Value::Object(r_compact));
            }
            header.push_str(
                &serde_json::to_string_pretty(&Value::Object(graph_meta)).unwrap_or_default(),
            );
            header.push_str(
                "\n\nTip: Use `op=\"json_search\"` with `path=\"nodes\"` or `\"edges\"` and `query=\"<keyword>\"` (or `op=\"json_path\"`) to inspect specific entities, or `run_python_analysis` with `folio.read_workspace_file(..., as_json=True)` for graph traversal.",
            );
            return header;
        }
        header.push_str(&summarize_json_node(&root));
        return header;
    }

    let ext = rec.extension.to_ascii_lowercase();
    let preview_n = if matches!(ext.as_str(), "csv" | "tsv") {
        6
    } else {
        15
    };
    if !lines.is_empty() {
        header.push_str("\nPreview (head):\n");
        header.push_str(&format_numbered_lines(
            &lines[..preview_n.min(lines.len())],
            1,
        ));
    }
    header
}

fn is_industry_graph(root: &Value) -> bool {
    let has_graph_schema = root
        .get("schema_version")
        .and_then(|v| v.as_str())
        .is_some_and(|s| s.contains("industry_chain.graph"));
    let has_nodes_edges = root.get("nodes").is_some_and(|v| v.is_array())
        && root.get("edges").is_some_and(|v| v.is_array());
    has_graph_schema || has_nodes_edges
}

fn run_json_search(
    root: &Value,
    path_opt: Option<&str>,
    query: &str,
    field: Option<&str>,
    limit: usize,
) -> Result<String, String> {
    let kw = query.to_lowercase();
    let field_filter = field.map(str::trim).filter(|s| !s.is_empty());

    let mut targets: Vec<(&str, &Vec<Value>)> = Vec::new();
    if let Some(path_str) = path_opt.map(str::trim).filter(|s| !s.is_empty()) {
        let node = navigate_json_path(root, path_str)?;
        let arr = node.as_array().ok_or_else(|| {
            format!("Target JSON path `{path_str}` is not an array; use op=\"json_path\" instead.")
        })?;
        targets.push((path_str, arr));
    } else if let Some(arr) = root.as_array() {
        targets.push(("$", arr));
    } else if let Some(obj) = root.as_object() {
        for preferred in ["nodes", "edges", "items", "records", "rows", "data"] {
            if let Some(Value::Array(arr)) = obj.get(preferred) {
                targets.push((preferred, arr));
            }
        }
        if targets.is_empty() {
            for (k, v) in obj {
                if let Value::Array(arr) = v {
                    targets.push((k.as_str(), arr));
                }
            }
        }
    }

    if targets.is_empty() {
        return Err(
            "No JSON array found to search; specify `path` or use op=\"json_path\".".to_string(),
        );
    }

    let mut matches = Vec::new();
    let mut total_hits = 0usize;
    for (bucket, arr) in &targets {
        for (idx, item) in arr.iter().enumerate() {
            let haystack_val = match field_filter {
                Some(f) => item.get(f),
                None => Some(item),
            };
            let Some(val) = haystack_val else {
                continue;
            };
            if value_contains_kw(val, &kw) {
                total_hits += 1;
                if matches.len() < limit {
                    matches.push(json!({
                        "collection": bucket,
                        "index": idx,
                        "item": project_json_item(item, bucket),
                    }));
                }
            }
        }
    }

    let mut out = Map::new();
    out.insert("query".to_string(), json!(query));
    out.insert("total_hits".to_string(), json!(total_hits));
    out.insert("returned".to_string(), json!(matches.len()));
    out.insert("matches".to_string(), Value::Array(matches));
    if is_industry_graph(root)
        && let Some(notices) = root.get("quality").and_then(|q| q.get("notices"))
    {
        out.insert("quality_notices".to_string(), notices.clone());
    }

    Ok(serde_json::to_string_pretty(&Value::Object(out)).unwrap_or_default())
}

fn value_contains_kw(val: &Value, kw_lower: &str) -> bool {
    match val {
        Value::String(s) => s.to_lowercase().contains(kw_lower),
        Value::Number(n) => n.to_string().to_lowercase().contains(kw_lower),
        Value::Bool(b) => b.to_string().contains(kw_lower),
        Value::Array(arr) => arr.iter().any(|item| value_contains_kw(item, kw_lower)),
        Value::Object(map) => map.values().any(|v| value_contains_kw(v, kw_lower)),
        Value::Null => false,
    }
}

fn project_json_item(item: &Value, collection: &str) -> Value {
    let Some(obj) = item.as_object() else {
        return item.clone();
    };

    if collection == "nodes" || obj.contains_key("node_id") {
        let mut p = Map::new();
        for k in [
            "node_id",
            "display_name",
            "standard_name",
            "node_type",
            "chain_level",
            "industry_chain",
            "aliases",
            "company_refs",
            "description",
            "evidence_state",
            "confidence",
        ] {
            if let Some(v) = obj.get(k) {
                p.insert(k.to_string(), v.clone());
            }
        }
        if let Some(impact) = obj.get("impact_state").and_then(|v| v.as_object()) {
            let mut imp = Map::new();
            for ik in [
                "final_direction",
                "final_direction_text",
                "heat_score",
                "confidence",
                "divergence",
                "event_count",
                "top_event_ids",
            ] {
                if let Some(iv) = impact.get(ik) {
                    imp.insert(ik.to_string(), iv.clone());
                }
            }
            p.insert("impact_state".to_string(), Value::Object(imp));
        }
        return Value::Object(p);
    }

    if collection == "edges" || obj.contains_key("edge_id") {
        let mut p = Map::new();
        for k in [
            "edge_id",
            "source_node_id",
            "target_node_id",
            "relation_type",
            "polarity",
            "impact_horizon",
            "lag_days",
            "current_impact_weight",
            "confidence_weight",
            "evidence_state",
            "description",
        ] {
            if let Some(v) = obj.get(k) {
                p.insert(k.to_string(), v.clone());
            }
        }
        return Value::Object(p);
    }

    if obj.len() > 14 {
        let mut compact = Map::new();
        for (k, v) in obj.iter().take(14) {
            compact.insert(k.clone(), v.clone());
        }
        compact.insert("_omitted_keys".to_string(), json!(obj.len() - 14));
        return Value::Object(compact);
    }
    item.clone()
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
        "\n[query_workspace_file: truncated at {cap} bytes — narrow line range, reduce limit, or use json_path/json_search]"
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
            let mut summary = Map::new();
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
