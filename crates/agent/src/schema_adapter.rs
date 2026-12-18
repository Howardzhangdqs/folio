use std::collections::HashSet;

use serde_json::{Map, Value};

use crate::models::LlmProviderKind;

/// 针对不同模型供应商对 JSON Schema 子集的支持差异做规范化裁剪（研发计划 5.2.4 节）：
/// - 内联展开局部 `$defs` / `definitions` 中的 `$ref` 引用（避免网关拒绝 `$ref`）；
/// - 移除 `$schema`、`$id`、`title`、`$defs`、`definitions` 等网关易报错关键字；
/// - 针对 Gemini / CustomOpenAi / Ollama 移除 `format`/`minimum`/`maximum`/`default`/`additionalProperties`；
/// - 确保所有 `object` 均显式包含 `properties` 对象，并将 `oneOf` 规整为 `anyOf`。
pub fn normalize_tool_schema(mut schema: Value, kind: LlmProviderKind) -> Value {
    let defs = collect_local_defs(&schema);
    if !defs.is_empty() {
        let mut stack = HashSet::new();
        inline_refs(&mut schema, &defs, &mut stack, 0);
    }
    sanitize_node(&mut schema, kind);
    schema
}

fn collect_local_defs(root: &Value) -> Map<String, Value> {
    let mut defs = Map::new();
    let Some(obj) = root.as_object() else {
        return defs;
    };
    for key in ["$defs", "definitions"] {
        if let Some(Value::Object(map)) = obj.get(key) {
            for (name, def_val) in map {
                defs.insert(format!("#/{key}/{name}"), def_val.clone());
            }
        }
    }
    defs
}

fn inline_refs(
    node: &mut Value,
    defs: &Map<String, Value>,
    active_refs: &mut HashSet<String>,
    depth: usize,
) {
    if depth > 16 {
        return;
    }

    if let Some(obj) = node.as_object_mut()
        && let Some(ref_str) = obj.get("$ref").and_then(Value::as_str).map(str::to_string)
        && !active_refs.contains(&ref_str)
        && let Some(target) = defs.get(&ref_str)
    {
        let sibling_desc = obj.get("description").cloned();
        let mut expanded = target.clone();
        active_refs.insert(ref_str.clone());
        inline_refs(&mut expanded, defs, active_refs, depth + 1);
        active_refs.remove(&ref_str);
        if let (Some(desc), Value::Object(exp_obj)) = (sibling_desc, &mut expanded) {
            exp_obj.entry("description".to_string()).or_insert(desc);
        }
        *node = expanded;
        return;
    }

    match node {
        Value::Object(obj) => {
            for (k, v) in obj.iter_mut() {
                if k != "$defs" && k != "definitions" {
                    inline_refs(v, defs, active_refs, depth + 1);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                inline_refs(item, defs, active_refs, depth + 1);
            }
        }
        _ => {}
    }
}

fn sanitize_node(node: &mut Value, kind: LlmProviderKind) {
    let Some(obj) = node.as_object_mut() else {
        return;
    };

    // 1. 移除各家网关常报错的元关键字（$defs 已内联展开）
    obj.remove("$schema");
    obj.remove("$id");
    obj.remove("title");
    obj.remove("$defs");
    obj.remove("definitions");

    // 2. Gemini 与部分 OpenAI Compatible 网关不支持 format/minimum/maximum/default/additionalProperties
    if matches!(
        kind,
        LlmProviderKind::Gemini | LlmProviderKind::CustomOpenAi | LlmProviderKind::Ollama
    ) {
        obj.remove("format");
        obj.remove("minimum");
        obj.remove("maximum");
        obj.remove("exclusiveMinimum");
        obj.remove("exclusiveMaximum");
        obj.remove("default");
        obj.remove("additionalProperties");
    }

    // 3. OpenAI 严格模式要求 object 必须有 properties，且 oneOf 归并为 anyOf
    if let Some(one_of) = obj.remove("oneOf")
        && !obj.contains_key("anyOf")
    {
        obj.insert("anyOf".to_string(), one_of);
    }

    if obj.get("type").and_then(Value::as_str) == Some("object") && !obj.contains_key("properties")
    {
        obj.insert("properties".to_string(), Value::Object(Map::new()));
    }

    // 4. 递归处理子节点
    if let Some(Value::Object(props)) = obj.get_mut("properties") {
        for v in props.values_mut() {
            sanitize_node(v, kind);
        }
    }
    if let Some(items) = obj.get_mut("items") {
        sanitize_node(items, kind);
    }
    for comb in ["anyOf", "allOf"] {
        if let Some(Value::Array(arr)) = obj.get_mut(comb) {
            for item in arr.iter_mut() {
                sanitize_node(item, kind);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::normalize_tool_schema;
    use crate::models::LlmProviderKind;

    #[test]
    fn normalize_inlines_local_defs_refs_and_removes_meta_keys() {
        let raw = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "ReportInput",
            "type": "object",
            "properties": {
                "evidence": {
                    "type": ["array", "null"],
                    "items": { "$ref": "#/$defs/EvidenceItemInput" }
                }
            },
            "$defs": {
                "EvidenceItemInput": {
                    "type": "object",
                    "properties": {
                        "metric": { "type": "string" },
                        "fiscal_year": { "type": ["integer", "null"], "format": "int32" }
                    },
                    "required": ["metric"]
                }
            }
        });

        let cleaned = normalize_tool_schema(raw, LlmProviderKind::Gemini);
        assert!(cleaned.get("$schema").is_none());
        assert!(cleaned.get("$defs").is_none());
        let item_schema = &cleaned["properties"]["evidence"]["items"];
        assert!(item_schema.get("$ref").is_none());
        assert_eq!(item_schema["type"], "object");
        assert!(
            item_schema["properties"]["fiscal_year"]
                .get("format")
                .is_none()
        );
    }
}
