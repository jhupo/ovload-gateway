// Modified for Ovload on 2026-10-27: workspace integration.

//! 验证 Grok 请求头绑定所选账号、会话与客户端身份并保持脱敏

use ovload_core::account::{CredentialRevision, ProviderAccountId};
use ovload_core::engine::ModelRequestId;
use ovload_core::routing::UpstreamModelId;

use provider_xai::{
    GrokClientIdentity, GrokSessionBinding, SecretValue, SelectedGrokSession, build_grok_headers,
};
use uuid::Uuid;

fn selected_session() -> SelectedGrokSession {
    SelectedGrokSession::new(
        ProviderAccountId::new("acct_grok_test").expect("account ID"),
        CredentialRevision::new(1).expect("revision"),
        SecretValue::new("fixture-access-token".to_owned()),
        SecretValue::new("fixture-user-id".to_owned()),
        Some(SecretValue::new("fixture@example.test".to_owned())),
        GrokSessionBinding::new("egress-fixture").expect("binding"),
        (),
    )
    .expect("selected session")
}

#[test]
fn header_debug_should_redact_oauth_and_identity_values() {
    let headers = build_grok_headers(
        &crate::support::xai_wire_profile(),
        &selected_session(),
        &GrokClientIdentity::new(),
        &ModelRequestId::new("req_grok_test").expect("request ID"),
        Some("session-fixture"),
        Some("7"),
        &UpstreamModelId::new("grok-code-test").expect("model"),
    );

    let debug = format!("{headers:?}");

    for secret in [
        "fixture-access-token",
        "fixture-user-id",
        "fixture@example.test",
        "req_grok_test",
        "session-fixture",
    ] {
        assert!(!debug.contains(secret), "debug output was {debug}");
    }
}

#[test]
fn headers_should_bind_identity_to_the_selected_oauth_account() {
    let headers = build_grok_headers(
        &crate::support::xai_wire_profile(),
        &selected_session(),
        &GrokClientIdentity::new(),
        &ModelRequestId::new("req_grok_identity").expect("request ID"),
        Some("session-fixture"),
        Some("7"),
        &UpstreamModelId::new("grok-code-test").expect("model"),
    );
    let value = |name: &str| {
        headers
            .iter()
            .find(|header| header.name().eq_ignore_ascii_case(name))
            .map(|header| header.value().expose())
    };

    assert_eq!(value("x-grok-user-id"), Some("fixture-user-id"));
    assert_eq!(value("x-userid"), None);
    assert_eq!(value("x-email"), None);
    assert_eq!(value("x-grok-conv-id"), Some("session-fixture"));
    assert_eq!(value("x-grok-session-id"), Some("session-fixture"));
    assert_eq!(value("x-grok-client-version"), Some("0.2.106"));
    assert_eq!(value("x-grok-client-identifier"), Some("grok-shell"));
    assert_eq!(value("x-grok-client-mode"), Some("headless"));
    assert_eq!(value("x-compactions-remaining"), Some("1"));
    assert_eq!(value("x-compaction-at"), Some("204800"));
    assert_eq!(value("x-grok-doom-loop-check"), Some("1024"));
    assert_eq!(value("x-grok-exact-repetition-check"), Some("64"));
    assert_eq!(value("accept-encoding"), None);
    assert_eq!(value("x-grok-turn-idx"), Some("7"));
    assert_eq!(
        value("user-agent"),
        Some("grok-shell/0.2.106 (linux; x86_64)")
    );
    assert_eq!(value("idempotency-key"), None);
    assert!(
        value("x-grok-conv-group-id")
            .and_then(|value| Uuid::parse_str(value).ok())
            .is_some()
    );
    assert!(
        value("x-grok-agent-id")
            .and_then(|value| Uuid::parse_str(value).ok())
            .is_some()
    );
    assert!(
        value("x-grok-req-id")
            .and_then(|value| Uuid::parse_str(value).ok())
            .is_some()
    );

    let names: Vec<&str> = headers.iter().map(|header| header.name()).collect();
    assert_eq!(
        names,
        vec![
            "content-type",
            "user-agent",
            "x-grok-client-mode",
            "x-xai-token-auth",
            "x-authenticateresponse",
            "x-compactions-remaining",
            "x-compaction-at",
            "x-grok-client-version",
            "x-grok-client-identifier",
            "x-grok-user-id",
            "x-grok-conv-group-id",
            "authorization",
            "traceparent",
            "x-grok-conv-id",
            "x-grok-req-id",
            "x-grok-model-override",
            "x-grok-session-id",
            "x-grok-agent-id",
            "x-grok-turn-idx",
            "accept",
            "x-grok-doom-loop-check",
            "x-grok-exact-repetition-check",
        ]
    );
}

#[test]
fn custom_client_identifier_should_not_replace_grok_shell_user_agent() {
    let mut profile = crate::support::xai_wire_profile().snapshot();
    profile.client_identifier = "custom-client".to_owned();
    let headers = build_grok_headers(
        &provider_xai::XaiWireProfileState::new(profile),
        &selected_session(),
        &GrokClientIdentity::new(),
        &ModelRequestId::new("req_custom_identifier").expect("request ID"),
        None,
        None,
        &UpstreamModelId::new("grok-code-test").expect("model"),
    );
    let value = |name: &str| {
        headers
            .iter()
            .find(|header| header.name() == name)
            .map(|header| header.value().expose())
    };

    assert_eq!(value("x-grok-client-identifier"), Some("custom-client"));
    assert_eq!(
        value("user-agent"),
        Some("grok-shell/0.2.106 (linux; x86_64)")
    );
}

#[test]
fn headers_should_send_both_stable_session_headers_without_inventing_a_turn_index() {
    let headers = build_grok_headers(
        &crate::support::xai_wire_profile(),
        &selected_session(),
        &GrokClientIdentity::new(),
        &ModelRequestId::new("req_grok_cache_route").expect("request ID"),
        Some("session-fixture"),
        None,
        &UpstreamModelId::new("grok-code-test").expect("model"),
    );
    let value = |name: &str| {
        headers
            .iter()
            .find(|header| header.name().eq_ignore_ascii_case(name))
            .map(|header| header.value().expose())
    };

    assert_eq!(value("x-grok-conv-id"), Some("session-fixture"));
    assert_eq!(value("x-grok-session-id"), Some("session-fixture"));
    assert_eq!(value("x-grok-turn-idx"), None);
}

#[test]
fn headers_should_not_invent_session_identity_without_a_signal() {
    let headers = build_grok_headers(
        &crate::support::xai_wire_profile(),
        &selected_session(),
        &GrokClientIdentity::new(),
        &ModelRequestId::new("req_grok_stateless").expect("request ID"),
        None,
        Some("7"),
        &UpstreamModelId::new("grok-code-test").expect("model"),
    );

    assert!(headers.iter().all(|header| !matches!(
        header.name(),
        "x-grok-conv-id" | "x-grok-session-id" | "x-grok-turn-idx"
    )));
}
