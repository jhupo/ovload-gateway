//! Storage boundary for the legal catalog.

use async_trait::async_trait;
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
    async fn publish(&self, job: &LegalPublishJob) -> IdentityResult<()>;
    async fn fail(&self, job: &LegalPublishJob, reason: &'static str) -> IdentityResult<()>;
}
