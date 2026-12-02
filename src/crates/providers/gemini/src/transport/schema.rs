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

/// Antigravity's GenerateContent endpoint reads the OpenAPI-style responseSchema field.
pub(super) fn antigravity_response_schema(
    payload: &mut GenerateContentPayload,
) -> Result<(), serde_json::Error> {
    use serde::ser::Error as _;

    let Some(config) = &mut payload.generation_config else {
        return Ok(());
    };
    if (config.response_schema.is_some() || config.response_json_schema.is_some())
        && payload
            .tools
            .as_ref()
            .is_some_and(|tools| !tools.is_empty())
    {
        if payload
            .tool_config
            .as_ref()
            .and_then(|config| config.pointer("/functionCallingConfig/mode"))
            .and_then(Value::as_str)
            != Some("NONE")
        {
            return Err(serde_json::Error::custom(
                "structured output cannot be combined with tools on Antigravity",
            ));
        }
        payload.tools = None;
        payload.tool_config = None;
    }
    let Some(schema) = config.response_json_schema.as_ref() else {
        return Ok(());
    };
    if !schema.is_object() {
        return Err(serde_json::Error::custom(
            "response schema must be an object",
        ));
    }
    if config.response_schema.is_some() {
        return Err(serde_json::Error::custom(
            "only one response schema may be specified",
        ));
    }
    let mut budget = 512 * 1024;
    let mut resolved = inline_response_refs(schema, schema, 0, &mut budget).ok_or_else(|| {
        serde_json::Error::custom(
            "response schema has an invalid reference or exceeds conversion limits",
        )
    })?;
    sanitize_response_schema(&mut resolved);
    config.response_schema = Some(resolved);
    config.response_json_schema = None;
    Ok(())
}

fn sanitize_response_schema(node: &mut Value) {
    let Some(object) = node.as_object_mut() else {
        return;
    };
    for key in UNSUPPORTED_SCHEMA_KEYS {
        object.remove(*key);
    }
    object.remove("definitions");
    if let Some(constant) = object.remove("const") {
        object
            .entry("enum")
            .or_insert_with(|| Value::Array(vec![constant]));
    }
    if let Some(types) = object.get("type").and_then(Value::as_array)
        && types.len() == 2
        && types.iter().any(|kind| kind == "null")
        && let Some(kind) = types
            .iter()
            .find(|kind| kind.as_str().is_some_and(|kind| kind != "null"))
    {
        object.insert("type".to_owned(), kind.clone());
        object.insert("nullable".to_owned(), Value::Bool(true));
    }
    if let Some(properties) = object.get_mut("properties").and_then(Value::as_object_mut) {
        for property in properties.values_mut() {
            sanitize_response_schema(property);
        }
    }
    if let Some(items) = object.get_mut("items") {
        sanitize_response_schema(items);
    }
    if let Some(variants) = object.get_mut("anyOf").and_then(Value::as_array_mut) {
        for variant in variants {
            sanitize_response_schema(variant);
        }
    }
}

fn inline_response_refs(
    value: &Value,
    root: &Value,
    depth: usize,
    budget: &mut usize,
) -> Option<Value> {
    if depth >= 64 {
        return None;
    }
    *budget = budget.checked_sub(8)?;
    match value {
        Value::Object(object) => {
            if let Some(reference) = object.get("$ref").and_then(Value::as_str) {
                let pointer = reference.strip_prefix("#/")?;
                // The schema dialect permits adjacent definitions and annotations.
                if object.keys().any(|key| {
                    !matches!(
                        key.as_str(),
                        "$ref" | "$defs" | "definitions" | "title" | "description" | "$comment"
                    )
                }) {
                    return None;
                }
                return inline_response_refs(
                    root.pointer(&format!("/{pointer}"))?,
                    root,
                    depth + 1,
                    budget,
                );
            }
            let mut result = Map::new();
            for (key, value) in object {
                if depth == 0 && matches!(key.as_str(), "$defs" | "definitions") {
                    continue;
                }
                *budget = budget.checked_sub(key.len())?;
                result.insert(
                    key.clone(),
                    inline_response_refs(value, root, depth + 1, budget)?,
                );
            }
            Some(Value::Object(result))
        }
        Value::Array(items) => items
            .iter()
            .map(|value| inline_response_refs(value, root, depth + 1, budget))
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        Value::String(text) => {
            *budget = budget.checked_sub(text.len())?;
            Some(value.clone())
        }
        _ => Some(value.clone()),
    }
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
