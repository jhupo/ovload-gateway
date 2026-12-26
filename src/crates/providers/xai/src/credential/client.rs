// Modified for Ovload on 2026-10-27: workspace integration.

//! xAI OAuth discovery, code exchange, credential import, and token refresh.

use std::sync::Arc;

use crate::credential::token::{parse_oauth_error, parse_refresh_success, parse_token_success};
use crate::{
    AllowedRedirectUri, AuthorizationCodeGrant, DiscoveryDocument, FormField, GrokOAuthConfig,
    HttpHeader, OAuthError, OAuthHttpRequest, OAuthHttpResponse, OAuthHttpTransport,
    OAuthOperation, OAuthPrincipal, PendingAuthorization, RefreshTokenGrant, RefreshedTokenSet,
    TokenCandidate, TokenVerificationContext, TokenVerifier, VerificationFailure, VerificationFlow,
    VerificationMethod, VerifiedTokenSet,
};

/// Transport-independent OAuth client for Grok Build.
#[derive(Clone)]
pub struct GrokOAuthClient {
    config: GrokOAuthConfig,
    wire_profile: crate::XaiWireProfileState,
    transport: Arc<dyn OAuthHttpTransport>,
    verifier: Arc<dyn TokenVerifier>,
    outbound_proxy: Option<ovload_core::account::OutboundProxy>,
}

impl GrokOAuthClient {
    /// Creates the client with explicit HTTP transport and token verification ports.
    #[must_use]
    pub fn new(
        config: GrokOAuthConfig,
        wire_profile: crate::XaiWireProfileState,
        transport: Arc<dyn OAuthHttpTransport>,
        verifier: Arc<dyn TokenVerifier>,
    ) -> Self {
        Self {
            config,
            wire_profile,
            transport,
            verifier,
            outbound_proxy: None,
        }
    }

    /// Returns the immutable official provider configuration.
    #[must_use]
    pub const fn config(&self) -> &GrokOAuthConfig {
        &self.config
    }

    #[must_use]
    pub fn with_outbound_proxy(&self, proxy: Option<ovload_core::account::OutboundProxy>) -> Self {
        let mut client = self.clone();
        client.outbound_proxy = proxy;
        client
    }

    /// Fetches and validates the official same-origin OIDC discovery document.
    ///
    /// # Errors
    ///
    /// Rejects transport failures, non-success status, invalid JSON, mismatched issuer,
    /// cross-origin endpoints, missing JWKS, or disallowed signing algorithms.
    pub async fn discover(&self) -> Result<DiscoveryDocument, OAuthError> {
        let request = OAuthHttpRequest::get(self.config.discovery_url());
        let response = self.execute(OAuthOperation::Discovery, request).await?;
        if !is_success(&response) {
            return Err(OAuthError::HttpStatus {
                operation: OAuthOperation::Discovery,
                status: response.status(),
            });
        }
        DiscoveryDocument::parse(&self.config, response.body())
    }

    /// Starts an Authorization Code and PKCE flow without network I/O.
    ///
    /// # Errors
    ///
    /// Fails if the state, nonce, or verifier cannot be generated securely.
    pub fn start_authorization_code(
        &self,
        discovery: &DiscoveryDocument,
        redirect_uri: AllowedRedirectUri,
        principal: Option<&OAuthPrincipal>,
    ) -> Result<PendingAuthorization, OAuthError> {
        PendingAuthorization::start(&self.config, discovery, redirect_uri, principal)
    }

    /// Exchanges a state-verified grant once and verifies the nonce-bound ID token
    /// before returning credentials.
    ///
    /// # Errors
    ///
    /// Rejects transport and protocol failures, missing ID tokens, failed verification,
    /// and non-success OAuth responses.
    /// Does not retry the exchange.
    pub async fn exchange_authorization_code(
        &self,
        discovery: &DiscoveryDocument,
        grant: AuthorizationCodeGrant,
    ) -> Result<VerifiedTokenSet, OAuthError> {
        let (code, redirect_uri, code_verifier, nonce) = grant.into_parts();
        let request = OAuthHttpRequest::post(
            discovery.token_endpoint().clone(),
            Vec::new(),
            vec![
                FormField::public("grant_type", "authorization_code"),
                FormField::secret("code", code),
                FormField::public("redirect_uri", redirect_uri.as_url().to_string()),
                FormField::public("client_id", self.config.client_id()),
                FormField::secret("code_verifier", code_verifier),
            ],
        );
        let response = self
            .execute(OAuthOperation::AuthorizationCodeToken, request)
            .await?;
        if !is_success(&response) {
            return Err(parse_oauth_error(
                &response,
                OAuthOperation::AuthorizationCodeToken,
            ));
        }

        let tokens = parse_token_success(&response, OAuthOperation::AuthorizationCodeToken)?;
        if tokens.id_token.is_none() {
            return Err(VerificationFailure::MissingIdToken.into());
        }
        let context = TokenVerificationContext::new(
            VerificationFlow::AuthorizationCode,
            discovery.issuer(),
            self.config.client_id(),
            discovery.jwks_uri(),
            discovery.userinfo_endpoint(),
            discovery.signing_algorithms(),
            Some(&nonce),
        );
        let candidate = TokenCandidate::new(
            &tokens.access_token,
            tokens.id_token.as_ref(),
            tokens.expires_in,
        );
        let evidence = self
            .verifier
            .verify(
                context.with_outbound_proxy(self.outbound_proxy.as_ref()),
                candidate,
            )
            .await?;
        if evidence.method() != VerificationMethod::IdToken {
            return Err(VerificationFailure::WrongEvidence.into());
        }

        Ok(VerifiedTokenSet::new(
            tokens,
            evidence,
            self.config.scope_string(),
        ))
    }

    /// Verifies a normalized existing OAuth credential.
    /// Confirms an active access token through the official user-info endpoint.
    /// An expired token is refreshed first, then verified by the same endpoint.
    ///
    /// # Errors
    ///
    /// Rejects invalid metadata, token responses, refresh results, claims, or user-info.
    pub async fn verify_imported_credential(
        &self,
        discovery: &DiscoveryDocument,
        candidate: crate::GrokOAuthImportCandidate,
    ) -> Result<VerifiedTokenSet, crate::GrokOAuthImportError> {
        let validated = candidate.validate(&self.config, chrono::Utc::now())?;
        let scope = validated.scope;
        let mut tokens = validated.tokens;
        let flow = if validated.requires_refresh {
            let refresh_token = tokens
                .refresh_token
                .take()
                .ok_or(crate::GrokOAuthImportError::InvalidField("refresh_token"))?;
            let refreshed = self
                .refresh(discovery, &RefreshTokenGrant::new(refresh_token.clone()))
                .await?;
            tokens = crate::credential::token::UnverifiedTokenSet {
                access_token: refreshed.access_token().clone(),
                refresh_token: Some(
                    refreshed
                        .rotated_refresh_token()
                        .cloned()
                        .unwrap_or(refresh_token),
                ),
                id_token: None,
                expires_in: refreshed.expires_in(),
            };
            VerificationFlow::CredentialImportRefreshed
        } else {
            VerificationFlow::CredentialImport
        };
        let context = TokenVerificationContext::new(
            flow,
            discovery.issuer(),
            self.config.client_id(),
            discovery.jwks_uri(),
            discovery.userinfo_endpoint(),
            discovery.signing_algorithms(),
            None,
        );
        let verification_candidate = TokenCandidate::new(
            &tokens.access_token,
            tokens.id_token.as_ref(),
            tokens.expires_in,
        );
        let evidence = self
            .verifier
            .verify(
                context.with_outbound_proxy(self.outbound_proxy.as_ref()),
                verification_candidate,
            )
            .await
            .map_err(OAuthError::from)?;
        let expected_method = match flow {
            VerificationFlow::CredentialImport | VerificationFlow::CredentialImportRefreshed => {
                VerificationMethod::UserInfo
            }
            VerificationFlow::AuthorizationCode => {
                return Err(crate::GrokOAuthImportError::OAuth(
                    VerificationFailure::WrongEvidence.into(),
                ));
            }
        };
        if evidence.method() != expected_method {
            return Err(crate::GrokOAuthImportError::OAuth(
                VerificationFailure::WrongEvidence.into(),
            ));
        }
        Ok(VerifiedTokenSet::new(tokens, evidence, scope))
    }

    /// Exchanges a refresh token once.
    /// Callers must serialize refreshes and persist rotated tokens
    /// using a credential revision CAS.
    ///
    /// # Errors
    ///
    /// Returns a classified OAuth error.
    /// An ambiguous transport failure may have consumed the refresh token.
    /// The refresh scheduler owns backoff; this exchange does not retry it.
    pub async fn refresh(
        &self,
        discovery: &DiscoveryDocument,
        grant: &RefreshTokenGrant,
    ) -> Result<RefreshedTokenSet, OAuthError> {
        let form = vec![
            FormField::public("grant_type", "refresh_token"),
            FormField::secret("refresh_token", grant.refresh_token().clone()),
            FormField::public("client_id", self.config.client_id()),
        ];
        let response = self
            .execute(
                OAuthOperation::RefreshToken,
                OAuthHttpRequest::post(
                    discovery.token_endpoint().clone(),
                    Vec::new(),
                    form,
                ),
            )
            .await?;
        if !is_success(&response) {
            return Err(parse_oauth_error(&response, OAuthOperation::RefreshToken));
        }
        parse_refresh_success(&response)
    }

    async fn execute(
        &self,
        operation: OAuthOperation,
        mut request: OAuthHttpRequest,
    ) -> Result<OAuthHttpResponse, OAuthError> {
        let profile = self.wire_profile.load_active().await.map_err(|_| {
            OAuthError::transport(operation, crate::TransportFailure::new(crate::TransportFailureKind::NotSent))
        })?;
        if operation != OAuthOperation::Discovery {
            request.add_header(HttpHeader::new("x-grok-client-version", profile.client_version.clone()));
        }
        request.add_header(HttpHeader::new("user-agent", profile.user_agent()));
        request.add_header(HttpHeader::new("accept", "application/json"));
        request.outbound_proxy = self.outbound_proxy.clone();
        self.transport
            .execute(request)
            .await
            .map_err(|failure| OAuthError::transport(operation, failure))
    }


}

impl std::fmt::Debug for GrokOAuthClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GrokOAuthClient")
            .field("config", &self.config)
            .field("transport", &"dyn OAuthHttpTransport")
            .field("verifier", &"dyn TokenVerifier")
            .finish()
    }
}

const fn is_success(response: &OAuthHttpResponse) -> bool {
    matches!(response.status(), 200..=299)
}
