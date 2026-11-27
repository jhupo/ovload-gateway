//! 递归剥离 Google `v1internal` 拒绝的 JSON Schema 关键字，同时无损保留 `properties` 字典键名

use ovload_protocol::gemini::GenerateContentPayload;
use serde_json::{Map, Value};

const UNSUPPORTED_SCHEMA_KEYS: &[&str] = &[
    "$schema",
    "$id",
    "$defs",
    "$ref",
    "additionalProperties",
    "propertyNames",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "multipleOf",
    "patternProperties",
    "default",
];

/// 纯函数：清洗 `tools[].functionDeclarations[].parameters`
#[must_use]
pub fn sanitize_function_schemas(mut payload: GenerateContentPayload) -> GenerateContentPayload {
    if let Some(tools) = &mut payload.tools {
        for tool in tools {
            if let Some(decls) = tool
                .get_mut("functionDeclarations")
                .and_then(Value::as_array_mut)
            {
                for decl in decls {
                    if let Some(params) = decl.get_mut("parameters") {
                        sanitize_schema_value(params);
                    }
                }
            }
        }
    }
    payload
}

/// 递归清洗单个 JSON Schema 节点（`properties` 下的业务字段名永不被剥离）
pub fn sanitize_schema_value(node: &mut Value) {
    let Some(obj) = node.as_object_mut() else {
        if let Some(arr) = node.as_array_mut() {
            for item in arr {
                sanitize_schema_value(item);
            }
        }
        return;
    };

    if let Some(const_val) = obj.remove("const") {
        obj.entry("enum".to_owned())
            .or_insert_with(|| Value::Array(vec![const_val]));
    }

    for key in UNSUPPORTED_SCHEMA_KEYS {
        obj.remove(*key);
    }

    // 扁平化简单 anyOf / oneOf（保留首个非 null 分支）
    for union_key in ["anyOf", "oneOf"] {
        if let Some(Value::Array(variants)) = obj.remove(union_key)
            && let Some(first_non_null) = variants.into_iter().find(|v| {
                v.get("type")
                    .and_then(Value::as_str)
                    .is_none_or(|t| t != "null")
            })
            && let Value::Object(inner) = first_non_null
        {
            for (k, v) in inner {
                obj.entry(k).or_insert(v);
            }
        }
    }

    if let Some(Value::Object(props)) = obj.get_mut("properties") {
        // properties 的键名是业务参数名（即使叫 "const" 或 "$schema" 也必须完整保留）
        for prop_schema in props.values_mut() {
            sanitize_schema_value(prop_schema);
        }
    }

    if let Some(items) = obj.get_mut("items") {
        sanitize_schema_value(items);
    }

    // 确保所有对象节点若未声明 type 但有 properties 则补全 "object"
    if obj.contains_key("properties") && !obj.contains_key("type") {
        obj.insert("type".to_owned(), Value::String("object".to_owned()));
    }
    let _ = Map::len(obj);
}
