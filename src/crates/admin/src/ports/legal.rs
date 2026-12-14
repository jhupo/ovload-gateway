//! Transaction and rendering boundaries for the legal catalog.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::model::{
    identity_access::{IdentityManagementActor, IdentityResult},
    legal::*,
};

#[async_trait]
pub trait LegalStore: Send + Sync {
    async fn directory(&self, locale: LegalLocale) -> IdentityResult<LegalDirectory>;
    async fn history(
        &self,
        slug: &str,
        locale: LegalLocale,
        cursor: Option<Uuid>,
    ) -> IdentityResult<LegalHistory>;
    async fn release(
        &self,
        slug: &str,
        id: Uuid,
        locale: LegalLocale,
    ) -> IdentityResult<LegalRelease>;
    async fn pdf(&self, slug: &str, id: Uuid, locale: LegalLocale) -> IdentityResult<LegalPdf>;
    async fn search(&self, locale: LegalLocale) -> IdentityResult<LegalSearchIndex>;
    async fn catalog(&self, actor: IdentityManagementActor) -> IdentityResult<ManagedCatalog>;
    async fn save_draft(
        &self,
        actor: IdentityManagementActor,
        slug: String,
        revision: u64,
        content: DraftInput,
    ) -> IdentityResult<LegalDraft>;
    async fn discard_draft(
        &self,
        actor: IdentityManagementActor,
        slug: &str,
        revision: u64,
    ) -> IdentityResult<()>;
    async fn begin_publication(
        &self,
        actor: IdentityManagementActor,
        revision: u64,
        key: String,
        command: PublishLegal,
    ) -> IdentityResult<LegalPublication>;
    async fn publication(
        &self,
        actor: IdentityManagementActor,
        id: Uuid,
    ) -> IdentityResult<LegalPublication>;
    async fn acceptances(
        &self,
        actor: IdentityManagementActor,
        cursor: Option<Uuid>,
    ) -> IdentityResult<ConsentEvidencePage>;
    async fn claim(&self) -> IdentityResult<Option<LegalPublishJob>>;
    async fn publish(
        &self,
        job: &LegalPublishJob,
        artifacts: Vec<LegalArtifact>,
    ) -> IdentityResult<()>;
    async fn fail(&self, job: &LegalPublishJob, reason: &'static str) -> IdentityResult<()>;
}

pub struct RenderedLegal {
    pub pdf: Vec<u8>,
    pub search: Vec<String>,
}

#[async_trait]
pub trait LegalRenderer: Send + Sync {
    async fn render(
        &self,
        draft: &FrozenDraft,
        locale: LegalLocale,
        effective_at: DateTime<Utc>,
    ) -> Result<RenderedLegal, &'static str>;
}
