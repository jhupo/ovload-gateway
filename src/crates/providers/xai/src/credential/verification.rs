// Modified for Ovload on 2026-10-27: workspace integration.

//! xAI token verification context, evidence, and verifier port.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use url::Url;

use crate::{SecretValue, VerificationFailure};

/// OAuth flow whose initial access token is being verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationFlow {
    /// Authorization Code and PKCE require a nonce-bound ID token.
    AuthorizationCode,
    /// Imported active tokens require verification through the official user-info endpoint.
    CredentialImport,
    /// Imported expired tokens are refreshed, then verified through official user-info.
    CredentialImportRefreshed,
}

/// Verification method reported by the trusted verifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationMethod {
    /// Full JWT and JWKS validation, including issuer, audience, expiration, and nonce.
    IdToken,
    /// Official user-info verification using the access token.
    UserInfo,
}

/// Evidence from a trusted verifier.
/// Debug output redacts the identity.
/// Never infer identity from an unverified JWT.
#[derive(Clone)]
pub struct VerificationEvidence {
    method: VerificationMethod,
    subject: SecretValue,
}

impl VerificationEvidence {
    /// Constructs evidence after validating an ID token.
    #[must_use]
    pub fn id_token(subject: String) -> Self {
        Self {
            method: VerificationMethod::IdToken,
            subject: SecretValue::new(subject),
        }
    }

    /// Constructs evidence from authoritative user-info.
    #[must_use]
    pub fn user_info(subject: String) -> Self {
        Self {
            method: VerificationMethod::UserInfo,
            subject: SecretValue::new(subject),
        }
    }

    /// Returns the verification method.
    #[must_use]
    pub const fn method(&self) -> VerificationMethod {
        self.method
    }

    /// Exposes the verified subject at the credential boundary.
    #[must_use]
    pub fn subject(&self) -> &str {
        self.subject.expose()
    }
}

impl fmt::Debug for VerificationEvidence {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VerificationEvidence")
            .field("method", &self.method)
            .field("subject", &"[REDACTED]")
            .finish()
    }
}

/// Immutable trust context supplied to token verification.
#[derive(Debug, Clone, Copy)]
pub struct TokenVerificationContext<'a> {
    flow: VerificationFlow,
    issuer: &'a Url,
    client_id: &'a str,
    jwks_uri: &'a Url,
    userinfo_endpoint: &'a Url,
    signing_algorithms: &'a [String],
    expected_nonce: Option<&'a SecretValue>,
    outbound_proxy: Option<&'a ovload_core::account::OutboundProxy>,
}

impl<'a> TokenVerificationContext<'a> {
    pub fn new(
        flow: VerificationFlow,
        issuer: &'a Url,
        client_id: &'a str,
        jwks_uri: &'a Url,
        userinfo_endpoint: &'a Url,
        signing_algorithms: &'a [String],
        expected_nonce: Option<&'a SecretValue>,
    ) -> Self {
        Self {
            flow,
            issuer,
            client_id,
            jwks_uri,
            userinfo_endpoint,
            signing_algorithms,
            expected_nonce,
            outbound_proxy: None,
        }
    }

    /// Binds the selected account egress so [`TokenVerifier`] implementations use the same proxy.
    /// Egress changes routing only, not issuer, JWKS, signature, or nonce checks.
    #[must_use]
    pub fn with_outbound_proxy(
        mut self,
        proxy: Option<&'a ovload_core::account::OutboundProxy>,
    ) -> Self {
        self.outbound_proxy = proxy;
        self
    }

    /// Returns the explicit egress. `None` means direct, with no environment proxy.
    #[must_use]
    pub fn outbound_proxy(&self) -> Option<&ovload_core::account::OutboundProxy> {
        self.outbound_proxy
    }

    /// Returns the flow being verified.
    #[must_use]
    pub const fn flow(&self) -> VerificationFlow {
        self.flow
    }

    /// Returns the exact expected issuer.
    #[must_use]
    pub fn issuer(&self) -> &Url {
        self.issuer
    }

    /// Returns the exact expected audience or client ID.
    #[must_use]
    pub const fn client_id(&self) -> &str {
        self.client_id
    }

    /// Returns the validated same-origin JWKS URL.
    #[must_use]
    pub fn jwks_uri(&self) -> &Url {
        self.jwks_uri
    }

    /// Returns the validated same-origin user-info URL.
    #[must_use]
    pub fn userinfo_endpoint(&self) -> &Url {
        self.userinfo_endpoint
    }

    /// Returns the advertised signing algorithms.
    /// Implementations must intersect this list with their local allowlist and reject `none`.
    #[must_use]
    pub const fn signing_algorithms(&self) -> &[String] {
        self.signing_algorithms
    }

    /// Returns the expected authorization code nonce.
    #[must_use]
    pub const fn expected_nonce(&self) -> Option<&SecretValue> {
        self.expected_nonce
    }
}

/// Borrowed token material available only at the verification boundary.
pub struct TokenCandidate<'a> {
    access_token: &'a SecretValue,
    id_token: Option<&'a SecretValue>,
    expires_in: Option<Duration>,
}

impl<'a> TokenCandidate<'a> {
    pub const fn new(
        access_token: &'a SecretValue,
        id_token: Option<&'a SecretValue>,
        expires_in: Option<Duration>,
    ) -> Self {
        Self {
            access_token,
            id_token,
            expires_in,
        }
    }

    /// Returns the access token for user-info verification.
    #[must_use]
    pub const fn access_token(&self) -> &SecretValue {
        self.access_token
    }

    /// Returns the ID token for JWT and JWKS validation, if present.
    #[must_use]
    pub const fn id_token(&self) -> Option<&SecretValue> {
        self.id_token
    }

    /// Returns the upstream token lifetime.
    #[must_use]
    pub const fn expires_in(&self) -> Option<Duration> {
        self.expires_in
    }
}

impl fmt::Debug for TokenCandidate<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TokenCandidate")
            .field("access_token", &"[REDACTED]")
            .field("id_token", &self.id_token.map(|_| "[REDACTED]"))
            .field("expires_in", &self.expires_in)
            .finish()
    }
}

/// Future returned by the token verification port.
pub type VerificationFuture<'a> =
    Pin<Box<dyn Future<Output = Result<VerificationEvidence, VerificationFailure>> + Send + 'a>>;

/// Trust boundary for full ID token or authoritative user-info verification.
pub trait TokenVerifier: Send + Sync {
    /// Verifies the initial token set.
    /// Verify the signature and required claims before trusting an ID token.
    fn verify<'a>(
        &'a self,
        context: TokenVerificationContext<'a>,
        candidate: TokenCandidate<'a>,
    ) -> VerificationFuture<'a>;
}
