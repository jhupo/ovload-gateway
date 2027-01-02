//! Provider 账号领域、持久化端口与同一 target 内的账号选择

mod api_retry;
pub use api_retry::{
    AccountApiRetryPolicy, ApiAccountFailureAction, DEFAULT_CUSTOM_ERROR_COOLDOWN,
    DEFAULT_POOL_RETRY_STATUSES, DEFAULT_POOL_SAME_ACCOUNT_MAX_RETRIES, MAX_API_RETRY_STATUS_CODES,
    MAX_POOL_SAME_ACCOUNT_RETRIES,
};
mod error;
mod fast_mode;
pub use fast_mode::FastMode;
mod location;
pub use location::{InvalidRequestLocation, RequestLocation};
mod model;
mod persona;
pub use persona::*;
mod quality;
pub use quality::*;
mod model_access;
pub use model_access::{
    AccountModelAccess, AccountModelAccessMode, InvalidAccountModelAccess,
    MAX_ACCOUNT_ACCESS_MODELS,
};
mod proxy;
pub use proxy::{InvalidOutboundProxy, OutboundProxy, ProxyIpFamily};
pub mod scope;
mod selection;
mod smart_scheduling;
mod store;

pub use error::CredentialError;
pub use model::*;
pub use selection::*;
pub(crate) use selection::{cache_affinity_account, smart_score};
pub use smart_scheduling::{SmartSchedulingConfig, SmartSchedulingConfigError};
pub use store::ProviderAccountStore;
