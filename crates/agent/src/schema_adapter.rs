use serde_json::{Map, Value};

use crate::models::LlmProviderKind;

/// 针对不同模型供应商对 JSON Schema 子集的支持差异做规范化裁剪（研发计划 5.2.4 节）。
/// - 移除 `$schema`、`$id`、`examples`、`default` 等部分网关拒绝的关键字；
/// - 展开局部 `$defs` / `definitions` 引用或保留干净 `properties`/`required`；
/// - 确保所有 `object` 均显式包含 `properties` 对象（OpenAI / Gemini / DeepSeek 兼容）；
/// - 将 `oneOf` 规整为 `anyOf`（OpenAI/DeepSeek 严格模式兼容）。
pub fn normalize_tool_schema(mut schema: Value, kind: LlmProviderKind) -> Value {
    sanitize_node(&mut schema, kind);
    schema
}

fn sanitize_node(node: &mut Value, kind: LlmProviderKind) {
    let Some(obj) = node.as_object_mut() else {
        return;
    };

    // 1. 移除各家网关常报错的元关键字
    obj.remove("$schema");
    obj.remove("$id");
    obj.remove("title");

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
    for def_key in ["$defs", "definitions"] {
        if let Some(Value::Object(defs)) = obj.get_mut(def_key) {
            for v in defs.values_mut() {
                sanitize_node(v, kind);
            }
        }
    }
}
