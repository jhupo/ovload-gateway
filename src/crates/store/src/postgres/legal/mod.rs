//! PostgreSQL ownership of the legal catalog and publication lifecycle.

pub(crate) mod consent;
mod management;
mod publications;
mod reader;

use async_trait::async_trait;
use ovload_admin::{
    model::{
        identity_access::{IdentityError, IdentityManagementActor, IdentityResult},
        legal::*,
    },
    ports::legal::LegalStore,
};
use ovload_core::access::Permission;
use sqlx::{PgPool, Postgres, Row, Transaction, postgres::PgRow, types::Json};
use uuid::Uuid;

use super::identity::{access, db_error};

pub struct PgLegalStore {
    pool: PgPool,
}

impl PgLegalStore {
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl LegalStore for PgLegalStore {
    async fn directory(&self, locale: LegalLocale) -> IdentityResult<LegalDirectory> {
        reader::directory(&self.pool, locale).await
    }

    async fn history(
        &self,
        slug: &str,
        locale: LegalLocale,
        cursor: Option<Uuid>,
    ) -> IdentityResult<LegalHistory> {
        reader::history(&self.pool, slug, locale, cursor).await
    }

    async fn release(
        &self,
        slug: &str,
        id: Uuid,
        locale: LegalLocale,
    ) -> IdentityResult<LegalRelease> {
        reader::release(&self.pool, slug, id, locale).await
    }

    async fn pdf(&self, slug: &str, id: Uuid, locale: LegalLocale) -> IdentityResult<LegalPdf> {
        reader::pdf(&self.pool, slug, id, locale).await
    }

    async fn search(&self, locale: LegalLocale) -> IdentityResult<LegalSearchIndex> {
        reader::search(&self.pool, locale).await
    }

    async fn catalog(&self, actor: IdentityManagementActor) -> IdentityResult<ManagedCatalog> {
        management::catalog(&self.pool, actor).await
    }

    async fn save_draft(
        &self,
        actor: IdentityManagementActor,
        slug: String,
        revision: u64,
        content: DraftInput,
    ) -> IdentityResult<LegalDraft> {
        management::save_draft(&self.pool, actor, slug, revision, content).await
    }

    async fn discard_draft(
        &self,
        actor: IdentityManagementActor,
        slug: &str,
        revision: u64,
    ) -> IdentityResult<()> {
        management::discard_draft(&self.pool, actor, slug, revision).await
    }

    async fn begin_publication(
        &self,
        actor: IdentityManagementActor,
        revision: u64,
        key: String,
        command: PublishLegal,
    ) -> IdentityResult<LegalPublication> {
        publications::begin(&self.pool, actor, revision, key, command).await
    }

    async fn publication(
        &self,
        actor: IdentityManagementActor,
        id: Uuid,
    ) -> IdentityResult<LegalPublication> {
        publications::status(&self.pool, actor, id).await
    }

    async fn acceptances(
        &self,
        actor: IdentityManagementActor,
        cursor: Option<Uuid>,
    ) -> IdentityResult<ConsentEvidencePage> {
        management::acceptances(&self.pool, actor, cursor).await
    }

    async fn claim(&self) -> IdentityResult<Option<LegalPublishJob>> {
        publications::claim(&self.pool).await
    }

    async fn publish(
        &self,
        job: &LegalPublishJob,
        artifacts: Vec<LegalArtifact>,
    ) -> IdentityResult<()> {
        publications::publish(&self.pool, job, artifacts).await
    }

    async fn fail(&self, job: &LegalPublishJob, reason: &'static str) -> IdentityResult<()> {
        publications::fail(&self.pool, job, reason).await
    }
}

async fn management_tx(
    pool: &PgPool,
    actor: IdentityManagementActor,
) -> IdentityResult<Transaction<'_, Postgres>> {
    let mut tx = pool.begin().await.map_err(db_error)?;
    sqlx::query("set local statement_timeout='5s'")
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    access::authorize(&mut tx, actor, Permission::SecuritySettingsManage, None).await?;
    Ok(tx)
}
