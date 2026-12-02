//! Restore and evict scoped Gemini thought signatures.

use ovload_core::provider_ports::{ThoughtSignatureLookup, ThoughtSignatureStorePort};
use ovload_protocol::gemini::GenerateContentPayload;
use sha2::{Digest, Sha256};

/// Cache identity is local to this gateway. Never send it as the upstream session ID.
pub struct SignatureScope(String);

impl SignatureScope {
    pub fn new(
        client_key: &str,
        account: &str,
        model: &str,
        conversation: Option<&str>,
        payload: &GenerateContentPayload,
    ) -> Result<Self, serde_json::Error> {
        let mut hash = Sha256::new();
        for field in [client_key, account, model, conversation.unwrap_or("")] {
            hash.update((field.len() as u64).to_be_bytes());
            hash.update(field.as_bytes());
        }
        // Native Gemini clients replay their conversation history. The first user turn
        // and system instruction give the same scope on subsequent HTTP requests.
        let first = payload
            .contents
            .iter()
            .find(|c| c.role.as_deref() != Some("model"));
        hash.update(serde_json::to_vec(&(&payload.system_instruction, first))?);
        Ok(Self(hex::encode(hash.finalize())))
    }

    pub fn lookup(&self, call_id: Option<&str>, text: Option<&str>) -> ThoughtSignatureLookup {
        let key = |kind: u8, value: &str| {
            let mut hash = Sha256::new();
            hash.update(self.0.as_bytes());
            hash.update([kind]);
            hash.update(value.as_bytes());
            hex::encode(hash.finalize())
        };
        ThoughtSignatureLookup::new(
            call_id.filter(|v| !v.is_empty()).map(|v| key(0, v)),
            text.filter(|v| !v.is_empty()).map(|v| key(1, v)),
        )
    }
}

/// Restore only genuine signatures captured in this scope.
pub async fn inject_thought_signatures(
    mut payload: GenerateContentPayload,
    scope: &SignatureScope,
    store: Option<&dyn ThoughtSignatureStorePort>,
) -> (GenerateContentPayload, Vec<ThoughtSignatureLookup>) {
    let mut injected_keys = Vec::new();
    for content in &mut payload.contents {
        if content.role.as_deref() != Some("model") {
            continue;
        }
        for part in &mut content.parts {
            let needs_sig = part.thought == Some(true) || part.function_call.is_some();
            if !needs_sig {
                continue;
            }
            if part
                .thought_signature
                .as_deref()
                .is_some_and(|s| !s.is_empty())
            {
                continue;
            }
            let call_id = part
                .function_call
                .as_ref()
                .and_then(|call| call.id.as_deref());
            let lookup = scope.lookup(call_id, part.text.as_deref());

            let resolved = if let Some(port) = store
                && !lookup.is_empty()
            {
                port.resolve_signature(&lookup).await.ok().flatten()
            } else {
                None
            };

            if let Some(sig) = resolved {
                injected_keys.push(lookup);
                part.thought_signature = Some(sig);
            }
        }
    }
    (payload, injected_keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn captured_signatures_are_stable_across_turns_and_isolated_by_owner() {
        let first: GenerateContentPayload = serde_json::from_value(json!({
            "contents": [{"role":"user","parts":[{"text":"hello"}]}]
        }))
        .unwrap();
        let mut next = first.clone();
        next.contents.push(
            serde_json::from_value(json!({
                "role":"model","parts":[{"text":"thinking","thought":true}]
            }))
            .unwrap(),
        );
        let lookup = |client: &str,
                      account: &str,
                      model: &str,
                      conversation: Option<&str>,
                      payload: &GenerateContentPayload| {
            SignatureScope::new(client, account, model, conversation, payload)
                .unwrap()
                .lookup(Some("same-id"), Some("thinking"))
        };
        let original = lookup("key-a", "account-a", "model", None, &first);
        assert_eq!(original, lookup("key-a", "account-a", "model", None, &next));
        let mut different_history = first.clone();
        different_history.contents[0].parts[0].text = Some("other".into());
        for other in [
            lookup("key-b", "account-a", "model", None, &first),
            lookup("key-a", "account-b", "model", None, &first),
            lookup("key-a", "account-a", "another-model", None, &first),
            lookup("key-a", "account-a", "model", Some("other-chat"), &first),
            lookup("key-a", "account-a", "model", None, &different_history),
        ] {
            assert_ne!(original.tool_call_id, other.tool_call_id);
            assert_ne!(original.session_text_digest, other.session_text_digest);
        }
    }
}
