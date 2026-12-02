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
        onboarding::{
            OnboardingError, extract_project_id, load_account_info, observed_plan,
            resolve_or_onboard_project, tier_label, transient_read_error,
        },
        quota::{GeminiQuotaSyncResult, fetch_available_models_and_credits},
    },
    provider::GeminiProvider,
    transport::catalog::GeminiCatalogSnapshot,
};

use super::{admin_err, bad_gateway, unavailable};

struct CatalogFetchError {
    error: ProviderAdminError,
    reason: &'static str,
    http_status: Option<u16>,
}

struct CatalogAttempt {
    deadline: tokio::time::Instant,
    project_reference: Option<String>,
    source: Option<String>,
    account_info: Option<Value>,
}

impl From<ProviderAdminError> for CatalogFetchError {
    fn from(error: ProviderAdminError) -> Self {
        let reason = match error.kind() {
            ProviderAdminErrorKind::CredentialRefreshRequired => "authorization_expired",
            _ => "upstream_failure",
        };
        Self {
            error,
            reason,
            http_status: None,
        }
    }
}

fn catalog_http_error(error: reqwest::Error) -> CatalogFetchError {
    let status = error.status().map(|value| value.as_u16());
    let reason = match status {
        Some(401) => "authorization_expired",
        Some(403) => "access_denied",
        _ if error.is_decode() => "invalid_response",
        _ if error.is_timeout() => "timeout",
        _ if error.is_connect() => "connection_failed",
        _ => "upstream_failure",
    };
    let error = match status {
        Some(401 | 403) => admin_err(ProviderAdminErrorKind::CredentialRefreshRequired),
        _ if error.is_connect() || error.is_timeout() => unavailable(),
        _ => bad_gateway(),
    };
    CatalogFetchError {
        error,
        reason,
        http_status: status,
    }
}

impl GeminiProvider {
    async fn fetch_project_catalog(
        &self,
        client: &reqwest::Client,
        env: &mut GeminiCredentialEnvelope,
        attempt: &mut CatalogAttempt,
    ) -> Result<GeminiQuotaSyncResult, CatalogFetchError> {
        attempt.project_reference = None;
        attempt.source = None;
        attempt.account_info = None;
        let channel = env.channel_kind;
        let token = env.access_secret();
        let existing = env
            .cloudaicompanion_project
            .as_deref()
            .filter(|p| !p.trim().is_empty());
        let project = match (channel, existing) {
            (_, Some(project)) => Ok(Some(project.to_owned())),
            (GeminiChannelKind::Antigravity, None) => {
                load_account_info(client, self.config(), channel, &token)
                    .await
                    .map(|doc| {
                        let project = extract_project_id(&doc);
                        attempt.account_info = Some(doc);
                        project
                    })
            }
            (GeminiChannelKind::GeminiCli, None) => {
                resolve_or_onboard_project(client, self.config(), channel, &token, None)
                    .await
                    .map(Some)
            }
        }
        .map_err(|error| {
            let status = match error {
                OnboardingError::HttpStatus(code) => Some(code),
                _ => None,
            };
            CatalogFetchError {
                error: if matches!(status, Some(401 | 403)) {
                    admin_err(ProviderAdminErrorKind::CredentialRefreshRequired)
                } else {
                    bad_gateway()
                },
                reason: match status {
                    Some(401) => "authorization_expired",
                    Some(403) => "access_denied",
                    _ => "project_unavailable",
                },
                http_status: status,
            }
        })?;
        attempt.project_reference = project.as_deref().and_then(|project| {
            self.ports()
                .gemini_metadata()
                .map(|store| store.project_reference(project))
        });
        env.cloudaicompanion_project = project;
        let origins: Vec<String> = std::iter::once(self.config().control_plane_origin(channel))
            .chain(self.config().catalog_fallback(channel))
            .map(str::to_owned)
            .collect();
        let count = origins.len();
        for (index, origin) in origins.into_iter().enumerate() {
            let has_alternate = index + 1 < count;
            attempt.source = Some(origin.clone());
            match fetch_available_models_and_credits(
                client,
                &origin,
                channel,
                &token,
                env.cloudaicompanion_project.as_deref(),
                has_alternate.then_some(Duration::from_secs(5)),
                attempt.deadline,
            )
            .await
            {
                Ok(sync) => return Ok(sync),
                Err(error) if has_alternate && transient_read_error(&error) => continue,
                Err(error) => return Err(catalog_http_error(error)),
            }
        }
        Err(unavailable().into())
    }

    async fn fetch_quota_sync_with_refresh(
        &self,
        account: ProviderAccount,
        attempted_revision: &mut CredentialRevision,
        channel: &mut Option<GeminiChannelKind>,
        attempt: &mut CatalogAttempt,
    ) -> Result<
        (
            ProviderAccount,
            GeminiCredentialEnvelope,
            GeminiQuotaSyncResult,
        ),
        CatalogFetchError,
    > {
        let (mut active_account, mut active_env) =
            match self.refresh_oauth_if_needed(account.clone(), false).await {
                Ok(pair) => pair,
                Err(err) if err.kind() == ovload_core::error::ProviderErrorKind::Unauthorized => {
                    return Err(admin_err(ProviderAdminErrorKind::CredentialRefreshRequired).into());
                }
                Err(_) => {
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
        let proxy_url = active_account
            .outbound_proxy()
            .map(|p| p.expose_url().to_owned());
        let client = self
            .transport()
            .build_account_reqwest_client(proxy_url.as_deref())
            .map_err(|_| unavailable())?;

        match self
            .fetch_project_catalog(&client, &mut active_env, attempt)
            .await
        {
            Ok(sync) => Ok((active_account, active_env, sync)),
            Err(err)
                if err.http_status == Some(401)
                    && active_account.authentication_kind() == "oauth" =>
            {
                let (refreshed_account, refreshed_env) = self
                    .refresh_oauth_if_needed(active_account, true)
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
                    .fetch_project_catalog(&client, &mut active_env, attempt)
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

    pub(crate) async fn refresh_catalog_document(
        &self,
        account: ProviderAccount,
    ) -> Result<(CredentialRevision, GeminiCatalogSnapshot), ProviderAdminError> {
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
                &mut revision,
                &mut channel,
                &mut attempt,
            ),
        )
        .await
        .unwrap_or_else(|_| {
            Err(CatalogFetchError {
                error: unavailable(),
                reason: "timeout",
                http_status: None,
            })
        });
        let (account, env, sync) = match result {
            Ok(result) => result,
            Err(error) => {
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
                    }),
                );
                self.write_catalog_document(&current, doc, None, attempted_at)
                    .await?;
                return Err(error.error);
            }
        };
        let prior = self.catalog_document(&account).await?;
        let mut plan_facts = prior.get("plan_observation").cloned();
        let mut plan = None;
        let mut plan_refresh_failed = true;
        let info = match attempt.account_info {
            Some(info) => Some(info),
            None => {
                if let Ok(client) = self
                    .transport()
                    .build_account_reqwest_client(account.outbound_proxy().map(|p| p.expose_url()))
                {
                    tokio::time::timeout(
                        Duration::from_secs(10),
                        load_account_info(
                            &client,
                            self.config(),
                            env.channel_kind,
                            &env.access_secret(),
                        ),
                    )
                    .await
                    .ok()
                    .and_then(Result::ok)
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
        {
            let _ = meta_port
                .upsert_fenced(
                    GeminiAccountMetadataRecord {
                        account_id: account.id().clone(),
                        channel_kind: env.channel_kind.as_str().to_owned(),
                        cloudaicompanion_project: Some(project),
                        onboarding_state: "active".to_owned(),
                        google_one_ai_credits_available: sync.google_one_ai_credits_available,
                        google_one_ai_credit_balance: None,
                        action_required_verify_url: None,
                    },
                    account.revision(),
                )
                .await;
        }
        Ok((account.revision(), snapshot))
    }
}
