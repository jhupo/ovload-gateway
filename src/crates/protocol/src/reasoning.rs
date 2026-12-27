use serde_json::{Map, Value};

/// Extract a non-empty reasoning effort from supported request-body fields.
#[must_use]
pub fn extract_reasoning_effort(
    body: &Map<String, Value>,
    allow_positive_integer: bool,
) -> Option<String> {
    [
        body.get("output_config").and_then(|value| value.get("effort")),
        body.get("reasoning").and_then(|value| value.get("effort")),
        body.get("reasoning_effort"),
    ]
    .into_iter()
    .flatten()
    .find_map(|value| {
        value
            .as_str()
            .map(str::trim)
            .filter(|effort| !effort.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                allow_positive_integer
                    .then(|| value.as_u64())
                    .flatten()
                    .filter(|effort| *effort > 0)
                    .map(|effort| effort.to_string())
            })
    })
}

#[must_use]
pub fn has_explicit_reasoning_effort(body: &Map<String, Value>) -> bool {
    body.get("reasoning")
        .and_then(Value::as_object)
        .and_then(|reasoning| reasoning.get("effort"))
        .is_some_and(|effort| !effort.is_null())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extracts_strings_and_positive_integers_in_protocol_order() {
        for (body, allow_integer, expected) in [
            (
                json!({"output_config":{"effort":" high "},"reasoning_effort":"low"}),
                true,
                Some("high"),
            ),
            (
                json!({"reasoning":{"effort":4},"reasoning_effort":"medium"}),
                true,
                Some("4"),
            ),
            (
                json!({"reasoning":{"effort":4},"reasoning_effort":"medium"}),
                false,
                Some("medium"),
            ),
            (json!({"reasoning_effort":0}), true, None),
            (json!({"reasoning_effort":"  "}), true, None),
        ] {
            assert_eq!(
                extract_reasoning_effort(body.as_object().expect("body"), allow_integer)
                    .as_deref(),
                expected
            );
        }
    }

    #[test]
    fn any_non_null_object_effort_prevents_default_backfill() {
        for (body, expected) in [
            (json!({"reasoning":{"effort":"high"}}), true),
            (json!({"reasoning":{"effort":0}}), true),
            (json!({"reasoning":{"effort":"  "}}), true),
            (json!({"reasoning":{"effort":{}}}), true),
            (json!({"reasoning":{"effort":[]}}), true),
            (json!({"reasoning":{"effort":true}}), true),
            (json!({"reasoning":{"effort":1.5}}), true),
            (json!({"reasoning":{"effort":null}}), false),
            (json!({"reasoning":{"summary":"auto"}}), false),
            (json!({"reasoning":null}), false),
            (json!({}), false),
        ] {
            assert_eq!(
                has_explicit_reasoning_effort(body.as_object().expect("body")),
                expected
            );
        }
    }
}
