// Modified for Ovload on 2026-10-27: workspace integration.

//! Tests Grok account, session, and client headers and their redaction.

use ovload_core::account::{CredentialRevision, ProviderAccountId};
use ovload_core::routing::UpstreamModelId;

use provider_xai::{
    GrokSessionBinding, SecretValue, SelectedGrokSession, build_grok_headers,
};
use uuid::Uuid;

fn selected_session(account_id: &str) -> SelectedGrokSession {
    SelectedGrokSession::new(
        ProviderAccountId::new(account_id).expect("account ID"),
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
        &selected_session("acct_grok_test"),
        Some("session-fixture"),
        &UpstreamModelId::new("grok-code-test").expect("model"),
        1,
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
        &selected_session("acct_grok_test"),
        Some("session-fixture"),
        &UpstreamModelId::new("grok-code-test").expect("model"),
        1,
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

    assert_response_header_order(&headers);
}

fn assert_response_header_order(headers: &[provider_xai::GrokHeader]) {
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
        &selected_session("acct_grok_test"),
        None,
        &UpstreamModelId::new("grok-code-test").expect("model"),
        1,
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
fn headers_should_send_both_stable_session_headers_and_turn_index() {
    let headers = build_grok_headers(
        &crate::support::xai_wire_profile(),
        &selected_session("acct_grok_test"),
        Some("session-fixture"),
        &UpstreamModelId::new("grok-code-test").expect("model"),
        2,
    );
    let value = |name: &str| {
        headers
            .iter()
            .find(|header| header.name().eq_ignore_ascii_case(name))
            .map(|header| header.value().expose())
    };

    assert_eq!(value("x-grok-conv-id"), Some("session-fixture"));
    assert_eq!(value("x-grok-session-id"), Some("session-fixture"));
    assert_eq!(value("x-grok-turn-idx"), Some("2"));
}

#[test]
fn headers_should_share_a_generated_session_uuid_without_a_signal() {
    let headers = build_grok_headers(
        &crate::support::xai_wire_profile(),
        &selected_session("acct_grok_test"),
        None,
        &UpstreamModelId::new("grok-code-test").expect("model"),
        0,
    );

    assert_response_header_order(&headers);
    let value = |name: &str| {
        headers.iter().find(|header| header.name() == name).unwrap().value().expose()
    };
    let session_id = value("x-grok-session-id");
    assert_eq!(value("x-grok-conv-id"), session_id);
    assert_eq!(Uuid::parse_str(session_id).unwrap().get_version_num(), 7);
    assert_eq!(value("x-grok-turn-idx"), "1");
}

#[test]
fn account_identities_are_stable_and_do_not_cross_accounts() {
    let profile = crate::support::xai_wire_profile();
    let model = UpstreamModelId::new("grok-4").unwrap();
    let build = |account, session_id| {
        build_grok_headers(&profile, &selected_session(account), session_id, &model, 1)
    };
    let first = build("acct_first", Some("same-session"));
    let retry = build("acct_first", Some("same-session"));
    let other = build("acct_other", Some("same-session"));
    let other_session = build("acct_first", Some("different-session"));
    let value = |headers: &[provider_xai::GrokHeader], name| {
        headers.iter().find(|header| header.name() == name).unwrap().value().expose().to_owned()
    };
    for header in ["x-grok-agent-id", "x-grok-conv-group-id"] {
        assert_eq!(value(&first, header), value(&retry, header));
        assert_ne!(value(&first, header), value(&other, header));
    }
    assert_eq!(value(&first, "x-grok-agent-id"), value(&other_session, "x-grok-agent-id"));
    assert_ne!(value(&first, "x-grok-conv-group-id"), value(&other_session, "x-grok-conv-group-id"));
    assert_ne!(
        value(&build("acct_first", None), "x-grok-conv-group-id"),
        value(&build("acct_first", None), "x-grok-conv-group-id"),
    );
    assert!(value(&first, "traceparent").ends_with("-00"));
    for header in ["x-grok-req-id", "traceparent"] {
        assert_ne!(value(&first, header), value(&retry, header));
    }
}
