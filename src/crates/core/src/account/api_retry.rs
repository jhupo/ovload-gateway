//! Per-account API key retry, pool mode, and custom error-code policy.

use std::num::NonZeroU32;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::ProviderError;
use crate::upstream::UpstreamSendState;

/// Default maximum same-account retries in pool mode.
pub const DEFAULT_POOL_SAME_ACCOUNT_MAX_RETRIES: u8 = 3;
/// Upper bound for same-account retries in pool mode.
pub const MAX_POOL_SAME_ACCOUNT_RETRIES: u8 = 10;
/// Default HTTP status codes retried on the same account in pool mode.
pub const DEFAULT_POOL_RETRY_STATUSES: [u16; 3] = [401, 403, 429];
/// Maximum HTTP status codes accepted in a status list.
pub const MAX_API_RETRY_STATUS_CODES: usize = 32;
/// Fallback cooldown duration when custom error codes stop scheduling a status without a retry hint.
pub const DEFAULT_CUSTOM_ERROR_COOLDOWN: Duration = Duration::from_secs(60);

/// Local account state action decided by [`AccountApiRetryPolicy::classify_failure`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiAccountFailureAction {
    /// Do not taint local account credential state or cooldown.
    Ignore,
    /// Mark the API key credential as invalid.
    MarkInvalid,
    /// Place the API key account into runtime cooldown.
    Cooldown(Duration),
}

/// Per-account retry and scheduling-stop policy for `api_key` accounts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccountApiRetryPolicy {
    pub pool_mode: bool,
    pub same_account_max_retries: u8,
    pub same_account_retry_statuses: Vec<u16>,
    pub custom_error_codes_enabled: bool,
    pub custom_error_codes: Vec<u16>,
}

impl AccountApiRetryPolicy {
    /// Default policy matching standard non-pool API key behavior.
    pub const DEFAULT: Self = Self {
        pool_mode: false,
        same_account_max_retries: DEFAULT_POOL_SAME_ACCOUNT_MAX_RETRIES,
        same_account_retry_statuses: Vec::new(),
        custom_error_codes_enabled: false,
        custom_error_codes: Vec::new(),
    };

    /// Validate fields and normalize status lists to sorted unique order.
    ///
    /// # Errors
    ///
    /// Returns the invalid field name if retry count or status codes are out of range.
    pub fn normalized(mut self) -> Result<Self, &'static str> {
        if self.same_account_max_retries > MAX_POOL_SAME_ACCOUNT_RETRIES {
            return Err("same_account_max_retries");
        }
        normalize_status_codes(
            &mut self.same_account_retry_statuses,
            "same_account_retry_statuses",
        )?;
        normalize_status_codes(&mut self.custom_error_codes, "custom_error_codes")?;
        Ok(self)
    }

    /// Validate an already-normalized policy.
    ///
    /// # Errors
    ///
    /// Returns the invalid field name if bounds, uniqueness, or ordering are violated.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.same_account_max_retries > MAX_POOL_SAME_ACCOUNT_RETRIES {
            return Err("same_account_max_retries");
        }
        validate_status_codes(
            &self.same_account_retry_statuses,
            "same_account_retry_statuses",
        )?;
        validate_status_codes(&self.custom_error_codes, "custom_error_codes")?;
        Ok(())
    }

    /// Returns whether this policy equals the default non-pool behavior.
    #[must_use]
    pub fn is_default(&self) -> bool {
        self == &Self::DEFAULT
    }

    /// Effective status codes triggering same-account retries in pool mode.
    #[must_use]
    pub fn effective_pool_retry_statuses(&self) -> &[u16] {
        if self.same_account_retry_statuses.is_empty() {
            &DEFAULT_POOL_RETRY_STATUSES
        } else {
            &self.same_account_retry_statuses
        }
    }

    #[must_use]
    pub fn matches_pool_retry_status(&self, status: u16) -> bool {
        self.effective_pool_retry_statuses()
            .binary_search(&status)
            .is_ok()
    }

    /// Decide whether a failed upstream response should mark the local API key account invalid or cooled down.
    #[must_use]
    pub fn classify_failure(
        &self,
        failure: &ProviderError,
        default_invalid: bool,
        default_cooldown: Option<Duration>,
    ) -> ApiAccountFailureAction {
        let status = failure.upstream_status();
        if self.pool_mode {
            if status.is_some_and(|code| self.matches_pool_retry_status(code)) {
                return ApiAccountFailureAction::Ignore;
            }
            if !self.custom_error_codes_enabled {
                return ApiAccountFailureAction::Ignore;
            }
        }
        if self.custom_error_codes_enabled {
            let matched = status.is_some_and(|code| self.custom_error_codes.binary_search(&code).is_ok());
            if !matched {
                return ApiAccountFailureAction::Ignore;
            }
            return if default_invalid {
                ApiAccountFailureAction::MarkInvalid
            } else {
                ApiAccountFailureAction::Cooldown(
                    default_cooldown.unwrap_or(DEFAULT_CUSTOM_ERROR_COOLDOWN),
                )
            };
        }
        if default_invalid {
            ApiAccountFailureAction::MarkInvalid
        } else if let Some(cooldown) = default_cooldown {
            ApiAccountFailureAction::Cooldown(cooldown)
        } else {
            ApiAccountFailureAction::Ignore
        }
    }

    /// Attach pool-mode pre-delivery retry intent to an upstream HTTP error when applicable.
    #[must_use]
    pub fn apply_retry_intent(&self, failure: ProviderError) -> ProviderError {
        if !self.pool_mode
            || failure.retry_is_prohibited()
            || failure.send_state() == UpstreamSendState::Ambiguous
        {
            return failure;
        }
        let Some(status) = failure.upstream_status() else {
            return failure;
        };
        if !self.matches_pool_retry_status(status) {
            return failure;
        }
        match NonZeroU32::new(u32::from(self.same_account_max_retries)) {
            Some(max_retries) => failure.with_pool_retry(max_retries),
            None => failure.with_pre_delivery_retry(),
        }
    }
}

impl Default for AccountApiRetryPolicy {
    fn default() -> Self {
        Self::DEFAULT
    }
}

fn normalize_status_codes(codes: &mut Vec<u16>, field: &'static str) -> Result<(), &'static str> {
    if codes.iter().any(|code| !(100..=599).contains(code)) {
        return Err(field);
    }
    codes.sort_unstable();
    codes.dedup();
    if codes.len() > MAX_API_RETRY_STATUS_CODES {
        return Err(field);
    }
    Ok(())
}

fn validate_status_codes(codes: &[u16], field: &'static str) -> Result<(), &'static str> {
    (codes.len() <= MAX_API_RETRY_STATUS_CODES
        && codes.iter().all(|code| (100..=599).contains(code))
        && codes.windows(2).all(|pair| pair[0] < pair[1]))
    .then_some(())
    .ok_or(field)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::PreDeliveryRetry;

    #[test]
    fn normalization_sorts_dedups_and_enforces_bounds() {
        let policy = AccountApiRetryPolicy {
            pool_mode: true,
            same_account_max_retries: 10,
            same_account_retry_statuses: vec![429, 401, 429, 403],
            custom_error_codes_enabled: true,
            custom_error_codes: vec![503, 429, 503],
        }
        .normalized()
        .unwrap();
        assert_eq!(policy.same_account_retry_statuses, vec![401, 403, 429]);
        assert_eq!(policy.custom_error_codes, vec![429, 503]);
        assert!(policy.validate().is_ok());

        let mut invalid = policy.clone();
        invalid.same_account_max_retries = 11;
        assert_eq!(invalid.normalized(), Err("same_account_max_retries"));

        let mut invalid_status = policy.clone();
        invalid_status.same_account_retry_statuses = vec![99];
        assert_eq!(
            invalid_status.normalized(),
            Err("same_account_retry_statuses")
        );

        let mut too_many = policy;
        too_many.custom_error_codes = (400..433).collect();
        assert_eq!(too_many.normalized(), Err("custom_error_codes"));
    }

    #[test]
    fn classify_failure_covers_standard_pool_and_custom_codes() {
        let err_401 = ProviderError::from_relay_status(401);
        let err_429 = ProviderError::from_relay_status(429);
        let err_503 = ProviderError::from_relay_status(503);

        // Standard default
        let standard = AccountApiRetryPolicy::default();
        assert_eq!(
            standard.classify_failure(&err_401, true, None),
            ApiAccountFailureAction::MarkInvalid
        );
        assert_eq!(
            standard.classify_failure(&err_429, false, Some(Duration::from_secs(15))),
            ApiAccountFailureAction::Cooldown(Duration::from_secs(15))
        );
        assert_eq!(
            standard.classify_failure(&err_503, false, None),
            ApiAccountFailureAction::Ignore
        );

        // Pool mode without custom error codes never taints account state
        let pool = AccountApiRetryPolicy {
            pool_mode: true,
            ..Default::default()
        };
        assert_eq!(
            pool.classify_failure(&err_401, true, None),
            ApiAccountFailureAction::Ignore
        );
        assert_eq!(
            pool.classify_failure(&err_429, false, Some(Duration::from_secs(15))),
            ApiAccountFailureAction::Ignore
        );
        assert_eq!(
            pool.classify_failure(&err_503, false, Some(Duration::from_secs(15))),
            ApiAccountFailureAction::Ignore
        );

        // Standard mode with custom error codes only stops scheduling on selected codes
        let custom = AccountApiRetryPolicy {
            custom_error_codes_enabled: true,
            custom_error_codes: vec![429, 503],
            ..Default::default()
        };
        assert_eq!(
            custom.classify_failure(&err_401, true, None),
            ApiAccountFailureAction::Ignore
        );
        assert_eq!(
            custom.classify_failure(&err_429, false, Some(Duration::from_secs(15))),
            ApiAccountFailureAction::Cooldown(Duration::from_secs(15))
        );
        assert_eq!(
            custom.classify_failure(&err_503, false, None),
            ApiAccountFailureAction::Cooldown(DEFAULT_CUSTOM_ERROR_COOLDOWN)
        );

        // Pool mode + custom error codes: pool retry statuses never taint, other custom statuses stop scheduling
        let pool_custom = AccountApiRetryPolicy {
            pool_mode: true,
            same_account_retry_statuses: vec![401, 429],
            custom_error_codes_enabled: true,
            custom_error_codes: vec![429, 503],
            ..Default::default()
        };
        assert_eq!(
            pool_custom.classify_failure(&err_429, false, Some(Duration::from_secs(15))),
            ApiAccountFailureAction::Ignore
        );
        assert_eq!(
            pool_custom.classify_failure(&err_503, false, None),
            ApiAccountFailureAction::Cooldown(DEFAULT_CUSTOM_ERROR_COOLDOWN)
        );
    }

    #[test]
    fn apply_retry_intent_respects_pool_mode_and_zero_retries() {
        let err_429 = ProviderError::from_relay_status(429);
        let standard = AccountApiRetryPolicy::default();
        assert_eq!(standard.apply_retry_intent(err_429).pre_delivery_retry(), None);

        let pool = AccountApiRetryPolicy {
            pool_mode: true,
            same_account_max_retries: 4,
            ..Default::default()
        };
        assert_eq!(
            pool.apply_retry_intent(ProviderError::from_relay_status(429))
                .pre_delivery_retry(),
            Some(PreDeliveryRetry::SameAccountPoolRetry {
                max_retries: NonZeroU32::new(4).unwrap(),
            })
        );
        assert_eq!(
            pool.apply_retry_intent(ProviderError::from_relay_status(500))
                .pre_delivery_retry(),
            None
        );

        let zero_retry_pool = AccountApiRetryPolicy {
            pool_mode: true,
            same_account_max_retries: 0,
            same_account_retry_statuses: vec![502],
            ..Default::default()
        };
        assert_eq!(
            zero_retry_pool
                .apply_retry_intent(ProviderError::from_relay_status(502))
                .pre_delivery_retry(),
            Some(PreDeliveryRetry::AccountRotation)
        );
    }
}
