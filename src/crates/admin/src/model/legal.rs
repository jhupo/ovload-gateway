//! Published legal documents and customer consent contracts.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::identity_access::{IdentityError, IdentityResult};

pub const MAX_DOCUMENTS: usize = 10;
pub const MAX_PDF_BYTES: usize = 5 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LegalLocale {
    Zh,
    En,
}

impl LegalLocale {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConsentSubmission {
    pub set_id: Uuid,
    pub locale: LegalLocale,
}

#[derive(Debug, Clone, Copy)]
pub enum ConsentChannel {
    Password,
    Registration,
    OAuth,
}

impl ConsentChannel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Password => "login",
            Self::Registration => "registration",
            Self::OAuth => "oauth",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConsentPolicy {
    Disabled,
    PendingPublication,
    Required {
        set_id: Uuid,
        documents: Vec<ConsentDocument>,
    },
}

impl ConsentPolicy {
    pub fn require(&self, consent: Option<ConsentSubmission>) -> IdentityResult<()> {
        let expected = match self {
            Self::Disabled => None,
            Self::PendingPublication => return Err(IdentityError::Unavailable),
            Self::Required { set_id, .. } => Some(*set_id),
        };
        check_consent(expected, consent)
    }
}

pub fn check_consent(
    current: Option<Uuid>,
    consent: Option<ConsentSubmission>,
) -> IdentityResult<()> {
    if current != consent.map(|value| value.set_id) {
        return Err(IdentityError::AgreementChanged);
    }
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ConsentDocument {
    pub slug: String,
    pub release_id: Uuid,
    pub titles: Localized<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Localized<T> {
    pub zh: T,
    pub en: T,
}

impl<T> Localized<T> {
    pub fn get(&self, locale: LegalLocale) -> &T {
        match locale {
            LegalLocale::Zh => &self.zh,
            LegalLocale::En => &self.en,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftSection {
    pub id: String,
    pub level: u8,
    pub titles: Localized<String>,
    pub markdown: Localized<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftContent {
    pub version: String,
    pub titles: Localized<String>,
    pub sections: Vec<DraftSection>,
}

impl DraftContent {
    pub fn validate(&self) -> IdentityResult<()> {
        if !valid_key(&self.version, 40, true)
            || self.sections.is_empty()
            || self.sections.len() > 120
        {
            return Err(IdentityError::Invalid);
        }
        let mut ids = std::collections::HashSet::new();
        let mut has_parent = false;
        for section in &self.sections {
            if !valid_key(&section.id, 80, false)
                || !ids.insert(&section.id)
                || !matches!(section.level, 2 | 3)
                || (section.level == 3 && !has_parent)
            {
                return Err(IdentityError::Invalid);
            }
            has_parent |= section.level == 2;
        }
        for locale in [LegalLocale::Zh, LegalLocale::En] {
            super::identity_lifecycle::text(self.titles.get(locale), 240)?;
            let mut bytes = 0;
            for section in &self.sections {
                super::identity_lifecycle::text(section.titles.get(locale), 240)?;
                let markdown = section.markdown.get(locale);
                bytes += markdown.len();
                if bytes > 64_000
                    || markdown.trim().is_empty()
                    || markdown
                        .chars()
                        .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
                {
                    return Err(IdentityError::Invalid);
                }
            }
        }
        Ok(())
    }
}

pub fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 80
        && slug.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte.is_ascii_lowercase())
        })
}

fn valid_key(value: &str, max: usize, version: bool) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value.bytes().all(|byte| {
            byte.is_ascii_digit()
                || byte.is_ascii_lowercase()
                || matches!(byte, b'-' | b'_')
                || (version && (byte.is_ascii_uppercase() || matches!(byte, b'.' | b'+')))
        })
}

#[derive(Clone, Serialize)]
pub struct LegalSummary {
    pub slug: String,
    pub category: String,
    pub release_id: Uuid,
    pub version: String,
    pub title: String,
    pub published_at: DateTime<Utc>,
    pub effective_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct LegalDirectory {
    pub revision: u64,
    pub items: Vec<LegalSummary>,
}

#[derive(Serialize)]
pub struct LegalHistory {
    pub items: Vec<LegalSummary>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Serialize)]
pub struct LegalSection {
    pub id: String,
    pub level: u8,
    pub title: String,
    pub markdown: String,
}

#[derive(Serialize)]
pub struct LegalRelease {
    #[serde(flatten)]
    pub summary: LegalSummary,
    pub locale: LegalLocale,
    pub sections: Vec<LegalSection>,
}

#[derive(Serialize)]
pub struct LegalSearchEntry {
    pub slug: String,
    pub release_id: Uuid,
    pub title: String,
    pub section_id: String,
    pub section_title: String,
    pub text: String,
}

#[derive(Serialize)]
pub struct LegalSearchIndex {
    pub revision: u64,
    pub items: Vec<LegalSearchEntry>,
}

pub struct LegalPdf {
    pub bytes: Vec<u8>,
    pub sha256: String,
    pub version: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftInput {
    pub category: String,
    pub position: i32,
    pub version: String,
    pub titles: Localized<String>,
    pub sections: Vec<DraftSection>,
}

impl DraftInput {
    pub fn validate(&self) -> IdentityResult<()> {
        if !matches!(
            self.category.as_str(),
            "terms" | "usage-policy" | "supported-regions" | "service-specific"
        ) || !(0..=1000).contains(&self.position)
        {
            return Err(IdentityError::Invalid);
        }
        self.clone().into_content().validate()
    }

    pub fn into_content(self) -> DraftContent {
        DraftContent {
            version: self.version,
            titles: self.titles,
            sections: self.sections,
        }
    }
}

#[derive(Clone, Serialize)]
pub struct LegalDraft {
    pub revision: u64,
    #[serde(flatten)]
    pub draft: DraftInput,
}

#[derive(Serialize)]
pub struct ManagedDocument {
    pub slug: String,
    pub category: String,
    pub position: i32,
    pub current_release_id: Option<Uuid>,
    pub current_version: Option<String>,
    pub draft: Option<LegalDraft>,
}

#[derive(Serialize)]
pub struct ManagedCatalog {
    pub revision: u64,
    pub required_slugs: Vec<String>,
    pub items: Vec<ManagedDocument>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PublishLegal {
    pub drafts: Vec<PublishDraft>,
    pub required_slugs: Vec<String>,
}

impl PublishLegal {
    pub fn validate(&self) -> IdentityResult<()> {
        if self.drafts.len() > MAX_DOCUMENTS || self.required_slugs.len() > MAX_DOCUMENTS {
            return Err(IdentityError::Invalid);
        }
        let mut draft_slugs = std::collections::HashSet::new();
        for draft in &self.drafts {
            if !valid_slug(&draft.slug) || draft.revision == 0 || !draft_slugs.insert(&draft.slug) {
                return Err(IdentityError::Invalid);
            }
        }
        let mut required_slugs = std::collections::HashSet::new();
        for slug in &self.required_slugs {
            if !valid_slug(slug) || !required_slugs.insert(slug) {
                return Err(IdentityError::Invalid);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PublishDraft {
    pub slug: String,
    pub revision: u64,
}

#[derive(Serialize)]
pub struct LegalPublication {
    pub id: Uuid,
    pub status: String,
    pub error: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct FrozenDraft {
    pub slug: String,
    pub revision: u64,
    pub content: DraftInput,
}

pub struct LegalPublishJob {
    pub id: Uuid,
    pub lease: Uuid,
    pub effective_at: DateTime<Utc>,
    pub drafts: Vec<FrozenDraft>,
}

pub struct LegalArtifact {
    pub slug: String,
    pub pdfs: Localized<Vec<u8>>,
    pub search: Localized<Vec<String>>,
}

#[derive(Serialize)]
pub struct ConsentEvidence {
    pub id: Uuid,
    pub user_id: Uuid,
    pub set_id: Option<Uuid>,
    pub locale: Option<String>,
    pub event: String,
    pub accepted_at: DateTime<Utc>,
    pub legacy_revision: Option<u64>,
}

#[derive(Serialize)]
pub struct ConsentEvidencePage {
    pub items: Vec<ConsentEvidence>,
    pub next_cursor: Option<Uuid>,
}
