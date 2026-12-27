//! Tenant-owned model credentials with encrypted secret persistence.
//! Secrets are redacted in debug output and not disclosed on issuance or rotation replay.

use chrono::{DateTime, Utc};
use ovload_core::{
    access::{TenantId, UserId},
    policy::{ClientApiKeyId, RateLimits},
    routing::AccountGroupId,
    time::DeploymentTimeZone,
};
use secrecy::SecretString;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelKeyOwner {
    pub tenant_id: TenantId,
    pub user_id: UserId,
}

#[derive(Debug, Clone)]
pub struct ModelKeyRecord {
    pub billing_source: String,
    pub subscription_id: Option<uuid::Uuid>,
    pub subscription_name: Option<String>,
    pub config_revision: super::Revision,
    pub id: ClientApiKeyId,
    pub owner: ModelKeyOwner,
    pub group_id: AccountGroupId,
    pub name: String,
    pub prefix: String,
    /// Recoverable only on customer-owner reads.
    pub secret: Option<SecretString>,
    pub enabled: bool,
    pub limits: RateLimits,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub revision: u64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub supersedes_key_id: Option<ClientApiKeyId>,
}

#[derive(Debug, Clone)]
pub struct ModelKeyPage {
    pub items: Vec<ModelKeyListItem>,
    pub total: u64,
    pub page: u32,
}

#[derive(Debug, Clone)]
pub struct ModelKeyListItem {
    pub record: ModelKeyRecord,
    pub label: Option<String>,
    pub group_name: Option<String>,
    pub group_platform: Option<String>,
    pub retail_multiplier_bps: Option<i32>,
    pub today_usd: String,
    pub lifetime_usd: String,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKeyBilling {
    Wallet,
    Subscription,
}

impl ModelKeyBilling {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Wallet => "wallet",
            Self::Subscription => "subscription",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKeySort {
    #[default]
    CreatedAt,
    Name,
    Concurrency,
    ExpiresAt,
    Status,
}

#[derive(Debug)]
pub struct ModelKeyListQuery {
    pub owner: ModelKeyOwner,
    pub page: u32,
    pub size: u16,
    pub search: String,
    pub statuses: Vec<String>,
    pub groups: Vec<AccountGroupId>,
    pub billing: Option<ModelKeyBilling>,
    pub sort: ModelKeySort,
    pub descending: bool,
    pub timezone: DeploymentTimeZone,
}

#[derive(Debug)]
pub struct CreateModelKey {
    pub billing_source: String,
    pub subscription_id: Option<uuid::Uuid>,
    pub group_id: AccountGroupId,
    pub name: String,
    pub limits: RateLimits,
    pub expires_at: Option<DateTime<Utc>>,
    pub idempotency_key: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct NewModelKey {
    pub billing_source: String,
    pub subscription_id: Option<uuid::Uuid>,
    pub secret: SecretString,
    pub id: ClientApiKeyId,
    pub group_id: AccountGroupId,
    pub name: String,
    pub limits: RateLimits,
    pub expires_at: Option<DateTime<Utc>>,
    pub digest: [u8; 32],
    pub prefix: String,
    pub idempotency_key: String,
    pub fingerprint: [u8; 32],
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct UpdateModelKey {
    pub billing_source: Option<String>,
    pub subscription_id: Option<uuid::Uuid>,
    pub id: ClientApiKeyId,
    pub expected_revision: u64,
    pub name: String,
    pub enabled: bool,
    pub limits: RateLimits,
    pub expires_at: Option<DateTime<Utc>>,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct RevokeModelKey {
    pub id: ClientApiKeyId,
    pub expected_revision: u64,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct RotateModelKey {
    pub secret: SecretString,
    pub id: ClientApiKeyId,
    pub expected_revision: u64,
    pub replacement_id: ClientApiKeyId,
    pub digest: [u8; 32],
    pub prefix: String,
    pub idempotency_key: String,
    pub fingerprint: [u8; 32],
    pub reason: String,
}

#[derive(Debug)]
pub struct ModelKeyWrite {
    pub record: ModelKeyRecord,
    pub replayed: bool,
}

#[derive(Debug)]
pub struct IssuedModelKey {
    pub record: ModelKeyRecord,
    pub secret: Option<SecretString>,
    pub replayed: bool,
}

#[derive(Debug, Clone)]
pub struct ModelKeyGroup {
    pub id: AccountGroupId,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct SetModelKeyGroupGrant {
    pub group_id: AccountGroupId,
    pub granted: bool,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct PendingModelKey {
    pub id: ClientApiKeyId,
    pub name: String,
    pub prefix: String,
    pub former_enabled: bool,
}

#[derive(Debug, Clone)]
pub struct PendingModelKeyPage {
    pub items: Vec<PendingModelKey>,
    pub next_cursor: Option<ClientApiKeyId>,
}

#[derive(Debug, Clone)]
pub struct AssignPendingModelKey {
    pub id: ClientApiKeyId,
    pub name: String,
    pub group_id: AccountGroupId,
    pub enabled: bool,
    pub limits: RateLimits,
    pub reason: String,
}
