//! Revision-fenced Gemini catalog observations shared by account refresh and background sync.

use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use ovload_admin::ports::provider::{ProviderAdminError, ProviderAdminErrorKind};
use ovload_core::{
    account::{
        CredentialRevision, OpaqueProviderData, ProviderAccount, QuotaObservation,
        QuotaWriteOutcome,
    },
    provider_ports::GeminiAccountMetadataRecord,
};
use serde_json::{Map, Value, json};

use crate::{
    credential::{
        model::{GeminiChannelKind, GeminiCredentialEnvelope},
        onboarding::{load_account_info, observed_plan, resolve_or_onboard_project, tier_label},
        quota::{GeminiQuotaSyncResult, fetch_available_models_and_credits},
        rpc::{RpcFailure, logical_source},
    },
    provider::GeminiProvider,
    transport::catalog::GeminiCatalogSnapshot,
};

use super::{admin_err, bad_gateway, unavailable};

struct CatalogFetchError {
    error: ProviderAdminError,
    reason: &'static str,
    http_status: Option<u16>,
    rpc_failure: Option<RpcFailure>,
}

struct CatalogAttempt {
    deadline: tokio::time::Instant,
    project_reference: Option<String>,
    source: Option<String>,
    account_info: Option<Value>,
}

impl From<ProviderAdminError> for Box<CatalogFetchError> {
    fn from(error: ProviderAdminError) -> Self {
        let reason = match error.kind() {
            ProviderAdminErrorKind::CredentialRefreshRequired => "authorization_expired",
            _ => "upstream_failure",
        };
        Box::new(CatalogFetchError {
            error,
            reason,
            http_status: None,
            rpc_failure: None,
        })
    }
}

fn catalog_http_error(failure: RpcFailure) -> Box<CatalogFetchError> {
    let status = failure.decision_status();
    let reason = match status {
        Some(401) => "authorization_expired",
        Some(403) => "access_denied",
        _ => failure.kind,
    };
    let error = match status {
        Some(401) => admin_err(ProviderAdminErrorKind::CredentialRefreshRequired),
        Some(403) => admin_err(ProviderAdminErrorKind::UpstreamPermissionDenied)
            .with_public_message("Google denied access to the Gemini account catalog."),
        _ if matches!(failure.kind, "connection_failed" | "timeout") => unavailable(),
        _ => bad_gateway(),
    };
    Box::new(CatalogFetchError {
        error,
        reason,
        http_status: failure.http_status,
        rpc_failure: Some(failure),
    })
}

impl GeminiProvider {
    async fn fetch_project_catalog(
        &self,
        client: &reqwest::Client,
        account: &ProviderAccount,
        env: &mut GeminiCredentialEnvelope,
        attempt: &mut CatalogAttempt,
    ) -> Result<GeminiQuotaSyncResult, Box<CatalogFetchError>> {
        attempt.project_reference = None;
        attempt.source = None;
        attempt.account_info = None;
        let token = env.access_secret();
        let user_agent = self.active_user_agent(account.os_persona().effective_os()).await;
        let (project, account_info) = resolve_or_onboard_project(
            client,
            self.config(),
            &token,
            env.cloudaicompanion_project.as_deref(),
            user_agent,
        )
        .await
        .map_err(|error| catalog_http_error(error.into()))?;
        attempt.account_info = account_info;
        attempt.project_reference = self
            .ports()
            .gemini_metadata()
            .map(|store| store.project_reference(&project));
        let origins: Vec<String> = std::iter::once(self.config().control_plane_origin())
            .chain(self.config().catalog_fallback())
            .map(str::to_owned)
            .collect();
        let count = origins.len();
        for (index, origin) in origins.into_iter().enumerate() {
            let has_alternate = index + 1 < count;
            attempt.source = Some(origin.clone());
            match fetch_available_models_and_credits(
                client,
                &origin,
                &token,
                &project,
                has_alternate.then_some(Duration::from_secs(5)),
                attempt.deadline,
                user_agent,
            )
            .await
            {
                Ok(sync) => {
                    if account.enabled() {
                        self.companion.spawn_sync_if_due(account.id(), client, &origin, &project, &token, user_agent);
                    }
                    env.cloudaicompanion_project = Some(project);
                    return Ok(sync);
                }
                Err(error) if has_alternate && error.transient_read() => continue,
                Err(error) => return Err(catalog_http_error(error)),
            }
        }
        Err(unavailable().into())
    }

    async fn fetch_quota_sync_with_refresh(
        &self,
        account: ProviderAccount,
        allows_state_mutation: bool,
        attempted_revision: &mut CredentialRevision,
        channel: &mut Option<GeminiChannelKind>,
        attempt: &mut CatalogAttempt,
    ) -> Result<
        (
            ProviderAccount,
            GeminiCredentialEnvelope,
            GeminiQuotaSyncResult,
        ),
        Box<CatalogFetchError>,
    > {
        let (mut active_account, mut active_env) =
            match self.refresh_oauth(account.clone(), false, false, allows_state_mutation).await {
                Ok(pair) => pair,
                Err(err) if err.kind() == ovload_core::error::ProviderErrorKind::Unauthorized => {
                    return Err(admin_err(ProviderAdminErrorKind::CredentialRefreshRequired).into());
                }
                Err(err) => {
                    tracing::warn!(account_id = %account.id(), kind = ?err.kind(), "Gemini OAuth refresh failed during catalog sync");
                    if account.access_token_expires_at().is_some_and(|expiry| expiry <= std::time::SystemTime::now()) {
                        return Err(unavailable().into());
                    }
                    let env = self
                        .repository()
                        .load_envelope(account.id(), account.revision())
                        .await
                        .map_err(|_| unavailable())?;
                    (account, env)
                }
            };

        *attempted_revision = active_account.revision();
        *channel = Some(active_env.channel_kind);
        let client = self
            .transport()
            .build_account_reqwest_client(active_account.outbound_proxy())
            .map_err(|_| unavailable())?;

        match self
            .fetch_project_catalog(&client, &active_account, &mut active_env, attempt)
            .await
        {
            Ok(sync) => Ok((active_account, active_env, sync)),
            Err(err)
                if err.rpc_failure.and_then(RpcFailure::decision_status) == Some(401)
                    && active_account.authentication_kind() == "oauth" =>
            {
                if let Some(failure) = err.rpc_failure {
                    failure.warn(Some(active_account.id().as_str()));
                }
                let (refreshed_account, refreshed_env) = self
                    .refresh_oauth(active_account, true, false, allows_state_mutation)
                    .await
                    .map_err(|e| {
                        if e.kind() == ovload_core::error::ProviderErrorKind::Unauthorized {
                            admin_err(ProviderAdminErrorKind::CredentialRefreshRequired)
                        } else {
                            bad_gateway()
                        }
                    })?;
                *attempted_revision = refreshed_account.revision();
                active_account = refreshed_account;
                active_env = refreshed_env;
                let sync = self
                    .fetch_project_catalog(&client, &active_account, &mut active_env, attempt)
                    .await?;
                Ok((active_account, active_env, sync))
            }
            Err(error) => Err(error),
        }
    }
}

impl GeminiProvider {
    pub(super) async fn catalog_document(
        &self,
        account: &ProviderAccount,
    ) -> Result<Map<String, Value>, ProviderAdminError> {
        let prior = self
            .ports()
            .accounts()
            .get_quotas(std::slice::from_ref(account.id()))
            .await
            .map_err(|_| unavailable())?
            .into_iter()
            .find(|row| {
                row.account_id == *account.id() && row.expected_revision == account.revision()
            });
        Ok(match prior {
            Some(row)
                if row
                    .quota
                    .expose_to_provider()
                    .get("catalog_credential_revision")
                    .and_then(Value::as_u64)
                    == Some(account.revision().get()) =>
            {
                row.quota.into_inner()
            }
            _ => Map::new(),
        })
    }

    async fn write_catalog_document(
        &self,
        account: &ProviderAccount,
        mut doc: Map<String, Value>,
        plan_type: Option<String>,
        attempted_at: SystemTime,
    ) -> Result<(), ProviderAdminError> {
        doc.insert(
            "catalog_credential_revision".to_owned(),
            json!(account.revision().get()),
        );
        let outcome = self
            .ports()
            .accounts()
            .compare_and_swap_quota(QuotaObservation {
                account_id: account.id().clone(),
                expected_revision: account.revision(),
                quota: OpaqueProviderData::new(doc),
                plan_type,
                observed_at: attempted_at,
                state: account.quota(),
            })
            .await
            .map_err(|_| unavailable())?;
        match outcome {
            QuotaWriteOutcome::Updated => Ok(()),
            QuotaWriteOutcome::Conflict => Err(admin_err(ProviderAdminErrorKind::Conflict)),
        }
    }

    pub(super) async fn rest_catalog(
        &self,
        envelope: &GeminiCredentialEnvelope,
        proxy: Option<&ovload_core::account::OutboundProxy>,
    ) -> Result<GeminiCatalogSnapshot, ProviderAdminError> {
        let client = crate::transport::rest::account_client(self.transport(), envelope, proxy)
            .await
            .map_err(|error| match error.kind() {
                ovload_core::error::ProviderErrorKind::InvalidRequest
                | ovload_core::error::ProviderErrorKind::RequestPolicyDenied => super::invalid(),
                _ => unavailable(),
            })?;
        tokio::time::timeout(
            Duration::from_secs(20),
            crate::transport::rest::fetch_catalog(&client, envelope),
        )
        .await
        .map_err(|_| unavailable())?
        .map_err(|failure| {
            failure.warn(None);
            match failure.decision_status() {
                Some(401 | 403) => admin_err(ProviderAdminErrorKind::UpstreamPermissionDenied)
                    .with_public_message("Google denied access to the Gemini API model catalog."),
                _ => bad_gateway(),
            }
        })
    }

    pub(crate) async fn refresh_catalog_document(
        &self,
        account: ProviderAccount,
        allows_state_mutation: bool,
    ) -> Result<(CredentialRevision, GeminiCatalogSnapshot), ProviderAdminError> {
        if account.authentication_kind() == "api_key" {
            let revision = account.revision();
            let envelope = self
                .repository()
                .load_envelope(account.id(), revision)
                .await
                .map_err(|_| unavailable())?;
            if envelope.channel_kind != GeminiChannelKind::ApiKey {
                return Err(unavailable());
            }
            let catalog = self
                .rest_catalog(&envelope, account.outbound_proxy())
                .await?;
            let current = self
                .repository()
                .get_account(account.id())
                .await
                .map_err(|_| unavailable())?;
            if current.revision() != revision {
                return Err(admin_err(ProviderAdminErrorKind::Conflict));
            }
            return Ok((revision, catalog));
        }
        let attempted_at = SystemTime::now();
        let mut revision = account.revision();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        let mut attempt = CatalogAttempt {
            deadline,
            project_reference: None,
            source: None,
            account_info: None,
        };
        let mut channel = None;
        let observation_id = uuid::Uuid::now_v7();
        let result = tokio::time::timeout_at(
            deadline,
            self.fetch_quota_sync_with_refresh(
                account.clone(),
                allows_state_mutation,
                &mut revision,
                &mut channel,
                &mut attempt,
            ),
        )
        .await
        .unwrap_or_else(|_| {
            Err(Box::new(CatalogFetchError {
                error: unavailable(),
                reason: "timeout",
                http_status: None,
                rpc_failure: None,
            }))
        });
        let (account, env, sync) = match result {
            Ok(result) => result,
            Err(error) => {
                let failure = error.rpc_failure;
                let source = failure
                    .and_then(|failure| failure.source)
                    .or_else(|| attempt.source.as_deref().map(logical_source));
                tracing::warn!(
                    provider = "gemini",
                    account_id = %account.id(),
                    credential_revision = revision.get(),
                    observation_id = %observation_id,
                    stage = "catalog_refresh",
                    channel = channel.map(GeminiChannelKind::as_str),
                    source,
                    project_reference = attempt.project_reference.as_deref(),
                    rpc = failure.map(|f| f.rpc),
                    upstream_status = error.http_status,
                    upstream_error_status = failure.and_then(|f| f.upstream_error_status),
                    upstream_reason = failure.and_then(|f| f.upstream_reason),
                    upstream_message = failure.and_then(|f| f.upstream_message),
                    reason = error.reason,
                    "Gemini catalog refresh failed"
                );
                if !allows_state_mutation {
                    return Err(error.error);
                }
                let current = self
                    .repository()
                    .get_account(account.id())
                    .await
                    .map_err(|_| unavailable())?;
                if current.revision() != revision {
                    return Err(admin_err(ProviderAdminErrorKind::Conflict));
                }
                let mut doc = self.catalog_document(&current).await?;
                doc.insert(
                    "model_catalog_failure".to_owned(),
                    json!({
                        "observation_id": observation_id.to_string(),
                        "credential_revision": revision.get(),
                        "channel": channel.map(GeminiChannelKind::as_str),
                        "source": attempt.source,
                        "project_reference": attempt.project_reference,
                        "attempted_at": DateTime::<Utc>::from(attempted_at),
                        "reason": error.reason,
                        "http_status": error.http_status,
                        "rpc": failure.map(|f| f.rpc),
                        "rpc_source": source,
                        "upstream_code": failure.and_then(|f| f.code),
                        "upstream_error_status": failure.and_then(|f| f.upstream_error_status),
                        "upstream_reason": failure.and_then(|f| f.upstream_reason),
                        "upstream_message": failure.and_then(|f| f.upstream_message),
                    }),
                );
                if let Err(write_error) = self
                    .write_catalog_document(&current, doc, None, attempted_at)
                    .await
                {
                    tracing::warn!(provider = "gemini", account_id = %current.id(),
                        observation_id = %observation_id, operation = "write_catalog_failure",
                        error_kind = ?write_error.kind(), "Gemini catalog failure observation could not be saved");
                    if write_error.kind() == ProviderAdminErrorKind::Conflict
                        || !matches!(
                            error.error.kind(),
                            ProviderAdminErrorKind::CredentialRefreshRequired
                                | ProviderAdminErrorKind::UpstreamPermissionDenied
                        )
                    {
                        return Err(write_error);
                    }
                }
                return Err(error.error);
            }
        };
        if !allows_state_mutation {
            return Ok((account.revision(), sync.catalog));
        }
        let prior = self.catalog_document(&account).await?;
        let mut plan_facts = prior.get("plan_observation").cloned();
        let mut plan = None;
        let mut plan_refresh_failed = true;
        let info = match attempt.account_info {
            Some(info) => Some(info),
            None => {
                if let Ok(client) = self
                    .transport()
                    .build_account_reqwest_client(account.outbound_proxy())
                {
                    match tokio::time::timeout(
                        Duration::from_secs(10),
                        load_account_info(
                            &client,
                            self.config(),
                            &env.access_secret(),
                            self.active_user_agent(account.os_persona().effective_os()).await,
                        ),
                    )
                    .await
                    {
                        Ok(Ok(doc)) => Some(doc),
                        Ok(Err(error)) => {
                            RpcFailure::from(error).warn(Some(account.id().as_str()));
                            None
                        }
                        Err(_) => {
                            RpcFailure::new("loadCodeAssist", None, "timeout")
                                .warn(Some(account.id().as_str()));
                            None
                        }
                    }
                } else {
                    None
                }
            }
        };
        if let Some(info) = info
            && let Some(observed) = observed_plan(&info)
        {
            plan = Some(observed);
            plan_refresh_failed = false;
            plan_facts = Some(json!({
                "paid_tier": tier_label(&info, "paidTier"),
                "current_tier": tier_label(&info, "currentTier"),
                "observed_at": Utc::now(),
            }));
        }

        let snapshot = sync.catalog;
        let fresh_catalog_facts = json!({
            "project_reference": attempt.project_reference,
            "observation_id": observation_id.to_string(),
            "observed_at": Utc::now(),
            "channel": env.channel_kind.as_str(),
            "source": attempt.source,
            "credential_revision": account.revision().get(),
            "http_status": sync.http_status,
            "discovered_count": sync.discovered_models.len(),
            "selectable_count": snapshot.models().len(),
            "discovered_model_ids": sync.discovered_models,
            "selectable_model_ids": snapshot.models().iter().map(|m| &m.id).collect::<Vec<_>>(),
            "decisions": sync.decisions,
            "unrecognized_fields": sync.unrecognized_fields,
        });
        let persisted_windows: Vec<Value> = sync
            .quota_windows
            .iter()
            .map(|w| {
                json!({
                    "key": w.key,
                    "label": w.label,
                    "limitId": w.limit_id,
                    "windowSeconds": w.window_seconds,
                    "usedPercent": w.used_percent,
                    "resetAt": w.reset_at.map(|dt| dt.to_rfc3339()),
                    "limitReached": w.limit_reached,
                })
            })
            .collect();
        let mut quota_doc = Map::new();
        quota_doc.insert("model_catalog_observation".into(), fresh_catalog_facts);
        if let Some(facts) = &plan_facts {
            quota_doc.insert("plan_observation".into(), facts.clone());
        }
        quota_doc.insert(
            "plan_refresh_failed".into(),
            Value::Bool(plan_refresh_failed),
        );
        quota_doc.insert(
            "channel_kind".to_owned(),
            Value::String(env.channel_kind.as_str().to_owned()),
        );
        quota_doc.insert(
            "google_one_ai_credits_available".to_owned(),
            Value::Bool(sync.google_one_ai_credits_available),
        );
        quota_doc.insert("windows".to_owned(), Value::Array(persisted_windows));
        self.write_catalog_document(&account, quota_doc, plan, attempted_at)
            .await?;
        if let Some(project) = env.cloudaicompanion_project
            && let Some(meta_port) = self.ports().gemini_metadata()
            && let Err(error) = meta_port
                .upsert_fenced(
                    GeminiAccountMetadataRecord {
                        account_id: account.id().clone(),
                        channel_kind: env.channel_kind.as_str().to_owned(),
                        cloudaicompanion_project: Some(project),
                        onboarding_state: "active".to_owned(),
                        google_one_ai_credits_available: sync.google_one_ai_credits_available,
                        action_required_verify_url: None,
                    },
                    account.revision(),
                )
                .await
        {
            tracing::warn!(provider = "gemini", account_id = %account.id(),
                operation = "write_catalog_project_metadata", error_kind = ?error.kind(),
                "Gemini project metadata write failed");
        }
        Ok((account.revision(), snapshot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_distinguishes_expired_credentials_from_upstream_permission_denial() {
        let failure = |status| {
            catalog_http_error(RpcFailure::new(
                "fetchAvailableModels",
                Some(status),
                "http_error",
            ))
        };
        let expired = failure(401);
        assert_eq!(
            expired.error.kind(),
            ProviderAdminErrorKind::CredentialRefreshRequired
        );
        assert_eq!(expired.reason, "authorization_expired");
        let denied = failure(403);
        assert_eq!(
            denied.error.kind(),
            ProviderAdminErrorKind::UpstreamPermissionDenied
        );
        assert_eq!(denied.reason, "access_denied");
    }
}
