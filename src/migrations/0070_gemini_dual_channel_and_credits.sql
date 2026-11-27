-- 0070_gemini_dual_channel_and_credits.sql
-- Non-secret routing & lifecycle projection for native Gemini accounts (ADR 0032 / ADR 0027).

CREATE TABLE IF NOT EXISTS gemini_account_metadata (
    account_id                      TEXT PRIMARY KEY
        REFERENCES provider_accounts(id) ON DELETE CASCADE,
    channel_kind                    TEXT NOT NULL
        CHECK (channel_kind IN ('antigravity', 'geminicli')),
    cloudaicompanion_project        TEXT NULL,
    onboarding_state                TEXT NOT NULL DEFAULT 'pending'
        CHECK (onboarding_state IN ('pending', 'active', 'failed')),
    google_one_ai_credits_available BOOLEAN NOT NULL DEFAULT FALSE,
    google_one_ai_credit_balance    BIGINT NULL CHECK (google_one_ai_credit_balance IS NULL OR google_one_ai_credit_balance >= 0),
    action_required_verify_url      TEXT NULL,
    last_quota_synced_at            TIMESTAMPTZ NULL,
    updated_at                      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_gemini_account_metadata_channel_ready
    ON gemini_account_metadata (channel_kind, onboarding_state, google_one_ai_credits_available);
