// Modified for Ovload on 2026-10-27: workspace integration.

//! Builds Grok upstream headers with sensitive values explicitly marked.

use std::fmt;

use ovload_core::routing::UpstreamModelId;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{SecretValue, XaiWireProfileState};

use super::SelectedGrokSession;

fn scoped_identity(purpose: &str, account_id: &str, session_id: Option<&str>) -> SecretValue {
    let mut digest = Sha256::new();
    digest.update(purpose);
    digest.update((account_id.len() as u64).to_be_bytes());
    digest.update(account_id);
    if let Some(session_id) = session_id {
        digest.update(session_id);
    }
    let digest = digest.finalize();
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    SecretValue::new(Uuid::from_bytes(bytes).to_string())
}

/// Public or sensitive Grok request header values.
#[derive(Clone)]
pub enum GrokHeaderValue {
    /// Nonsensitive protocol metadata.
    Public(String),
    /// OAuth, identity, or session value that must be redacted.
    Sensitive(SecretValue),
}

impl GrokHeaderValue {
    /// Exposes the value at the HTTP transport boundary.
    #[must_use]
    pub fn expose(&self) -> &str {
        match self {
            Self::Public(value) => value,
            Self::Sensitive(value) => value.expose(),
        }
    }
}

impl fmt::Debug for GrokHeaderValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Public(value) => formatter.debug_tuple("Public").field(value).finish(),
            Self::Sensitive(_) => formatter.write_str("Sensitive([REDACTED])"),
        }
    }
}

/// A Grok CLI proxy request header.
#[derive(Debug, Clone)]
pub struct GrokHeader {
    name: String,
    value: GrokHeaderValue,
}

impl GrokHeader {
    /// Returns the header name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the typed header value.
    #[must_use]
    pub const fn value(&self) -> &GrokHeaderValue {
        &self.value
    }

    pub(crate) fn public(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: GrokHeaderValue::Public(value.into()),
        }
    }

    pub(crate) fn sensitive(name: impl Into<String>, value: SecretValue) -> Self {
        Self {
            name: name.into(),
            value: GrokHeaderValue::Sensitive(value),
        }
    }
}

pub fn build_grok_headers(
    profile: &XaiWireProfileState,
    session: &SelectedGrokSession,
    upstream_session_id: Option<&str>,
    model: &UpstreamModelId,
    turn_index: u32,
) -> Vec<GrokHeader> {
    let upstream_request_id = Uuid::new_v4().hyphenated().to_string();
    let trace_id = Uuid::new_v4().simple().to_string();
    let span_source = Uuid::new_v4().simple().to_string();
    let traceparent = format!("00-{trace_id}-{}-01", &span_source[..16]);

    // Preserve the Grok CLI Responses header order.
    let mut headers = vec![
        GrokHeader::public("content-type", "application/json"),
        GrokHeader::public("user-agent", profile.user_agent()),
        GrokHeader::public("x-grok-client-mode", profile.client_mode()),
        GrokHeader::public("x-xai-token-auth", "xai-grok-cli"),
        GrokHeader::public("x-authenticateresponse", "authenticate-response"),
        GrokHeader::public("x-compactions-remaining", "1"),
        GrokHeader::public("x-compaction-at", "204800"),
        GrokHeader::public("x-grok-client-version", profile.client_version()),
        GrokHeader::public("x-grok-client-identifier", profile.client_identifier()),
        GrokHeader::sensitive("x-grok-user-id", session.user_id().clone()),
        GrokHeader::sensitive(
            "x-grok-conv-group-id",
            scoped_identity(
                "x-grok-conv-group-id:",
                session.account_id().as_str(),
                Some(upstream_session_id.unwrap_or(&upstream_request_id)),
            ),
        ),
        GrokHeader::sensitive(
            "authorization",
            SecretValue::new(format!("Bearer {}", session.access_token().expose())),
        ),
        GrokHeader::public("traceparent", traceparent),
    ];
    if let Some(upstream_session_id) = upstream_session_id {
        headers.push(GrokHeader::sensitive(
            "x-grok-conv-id",
            SecretValue::new(upstream_session_id.to_owned()),
        ));
    }
    headers.push(GrokHeader::sensitive(
        "x-grok-req-id",
        SecretValue::new(upstream_request_id),
    ));
    headers.push(GrokHeader::public("x-grok-model-override", model.as_str()));
    if let Some(upstream_session_id) = upstream_session_id {
        headers.push(GrokHeader::sensitive(
            "x-grok-session-id",
            SecretValue::new(upstream_session_id.to_owned()),
        ));
    }
    headers.push(GrokHeader::sensitive(
        "x-grok-agent-id",
        scoped_identity("x-grok-agent-id:", session.account_id().as_str(), None),
    ));
    headers.push(GrokHeader::public("x-grok-turn-idx", turn_index.max(1).to_string()));
    headers.push(GrokHeader::public("accept", "text/event-stream"));
    headers.push(GrokHeader::public("x-grok-doom-loop-check", "1024"));
    headers.push(GrokHeader::public("x-grok-exact-repetition-check", "64"));
    headers
}
