use std::time::Duration;

use provider_gemini::transport::error_classification::{
    GeminiFailureDisposition, classify_upstream_failure,
};

#[test]
fn classifies_429_403_validation_and_400_thought_signature() {
    let body_429 = br#"{"error":{"details":[{"retryDelay":"45s"}]}}"#;
    assert_eq!(
        classify_upstream_failure(429, body_429),
        GeminiFailureDisposition::ModelGroupRateLimited {
            cooldown: Duration::from_secs(45),
        }
    );

    let body_403 = br#"{"error":{"message":"VALIDATION_REQUIRED","details":[{"metadata":{"validation_url":"https://accounts.google.com/verify"}}]}}"#;
    assert_eq!(
        classify_upstream_failure(403, body_403),
        GeminiFailureDisposition::AccountActionRequired {
            verify_url: Some("https://accounts.google.com/verify".to_owned()),
        }
    );

    let body_400 = br#"{"error":{"message":"THOUGHT_SIGNATURE_INVALID"}}"#;
    assert_eq!(
        classify_upstream_failure(400, body_400),
        GeminiFailureDisposition::ThoughtSignatureCorrupted
    );
}

#[test]
fn distinguishes_account_suspension_and_permission_denial() {
    for body in [br#"{"error":{"status":"PERMISSION_DENIED"}}"#.as_slice(), b"Forbidden"] {
        assert_eq!(classify_upstream_failure(403, body), GeminiFailureDisposition::AccountPermissionDenied);
    }
    assert_eq!(
        classify_upstream_failure(403, br#"{"error":{"message":"ACCOUNT_SUSPENDED"}}"#),
        GeminiFailureDisposition::AccountBanned,
    );
}
