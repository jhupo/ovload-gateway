use super::identity_access::{IdentityError, IdentityResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MailAudience {
    All,
    Users { ids: Vec<Uuid> },
    Groups { ids: Vec<String> },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailContent {
    pub subject: String,
    pub body: String,
}

impl MailContent {
    pub fn validate(&self) -> IdentityResult<()> {
        if self.subject.trim().is_empty()
            || self.subject.chars().count() > 160
            || self.subject.chars().any(char::is_control)
            || self.body.trim().is_empty()
            || self.body.len() > 100_000
            || self.body.contains('\0')
        {
            return Err(IdentityError::Invalid);
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum MailCommand {
    Search {
        query: String,
    },
    Count {
        audience: MailAudience,
    },
    Create {
        id: Uuid,
        content: MailContent,
        audience: MailAudience,
        expected: i64,
        scheduled: Option<DateTime<Utc>>,
    },
    List {
        search: String,
        statuses: Vec<String>,
        offset: i64,
        limit: i64,
    },
    Detail {
        id: Uuid,
        offset: i64,
        limit: i64,
        failed_only: bool,
    },
    Cancel {
        id: Uuid,
    },
    Retry {
        id: Uuid,
    },
}
