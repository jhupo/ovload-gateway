use std::collections::BTreeSet;

use serde_json::{Map, Value};

use crate::GrokRequestEncodeError;

/// Restrict the actual upstream declarations, including the function schemas and search filters.
pub(crate) fn restrict_allowed_tools(
    body: &mut Map<String, Value>,
    function_name: impl Fn(&str, &str) -> Option<String>,
) -> Result<(), GrokRequestEncodeError> {
    let Some(choice) = body
        .get("tool_choice")
        .filter(|v| v["type"] == "allowed_tools")
    else {
        return Ok(());
    };
    let invalid = || GrokRequestEncodeError::InvalidRequestNormalization;
    let mode = choice["mode"]
        .as_str()
        .filter(|m| matches!(*m, "auto" | "required"))
        .ok_or_else(invalid)?
        .to_owned();
    let selectors = choice["tools"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or_else(invalid)?;
    let declarations = body
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    let mut selected = BTreeSet::new();
    for selector in selectors {
        let selector = selector.as_object().ok_or_else(invalid)?;
        let kind = selector
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        let name = match kind {
            "function" => {
                if selector
                    .keys()
                    .any(|k| !matches!(k.as_str(), "type" | "namespace" | "name"))
                {
                    return Err(invalid());
                }
                let namespace = match selector.get("namespace") {
                    None => "",
                    Some(v) => v.as_str().ok_or_else(invalid)?,
                };
                let name = selector
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(invalid)?;
                Some(function_name(namespace, name).ok_or_else(invalid)?)
            }
            "web_search" | "web_search_preview" | "x_search" | "code_execution" | "file_search"
            | "collections_search"
                if selector.len() == 1 =>
            {
                None
            }
            _ => return Err(invalid()),
        };
        let search_kind = |s: &str| matches!(s, "web_search" | "web_search_preview");
        let mut matches = declarations.iter().enumerate().filter(|(_, tool)| {
            let same_kind = tool["type"]
                .as_str()
                .is_some_and(|k| k == kind || (search_kind(k) && search_kind(kind)));
            same_kind
                && name
                    .as_ref()
                    .is_none_or(|n| tool["name"].as_str() == Some(n.as_str()))
        });
        let (index, _) = matches.next().ok_or_else(invalid)?;
        if matches.next().is_some() {
            return Err(invalid());
        }
        selected.insert(index);
    }
    let tools = selected
        .into_iter()
        .map(|i| declarations[i].clone())
        .collect();
    body.insert("tools".to_owned(), Value::Array(tools));
    body.insert("tool_choice".to_owned(), Value::String(mode));
    Ok(())
}
