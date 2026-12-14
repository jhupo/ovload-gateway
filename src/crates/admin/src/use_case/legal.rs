//! Produces release artifacts before the storage transaction changes the catalog.

use std::sync::Arc;

use ovload_core::task::{ScheduledTask, WorkerCycleContext, WorkerTaskError};

use crate::{
    model::{
        identity_access::{IdentityError, IdentityResult},
        legal::{LegalArtifact, LegalLocale, LegalPublishJob, Localized},
    },
    ports::legal::{LegalRenderer, LegalStore},
};

pub(crate) struct PublicationTask {
    pub store: Arc<dyn LegalStore>,
    pub renderer: Arc<dyn LegalRenderer>,
}

impl PublicationTask {
    async fn artifacts(&self, job: &LegalPublishJob) -> Result<Vec<LegalArtifact>, &'static str> {
        let mut artifacts = Vec::with_capacity(job.drafts.len());
        for draft in &job.drafts {
            draft.content.validate().map_err(|_| "invalid_draft")?;
            let zh = self
                .renderer
                .render(draft, LegalLocale::Zh, job.effective_at)
                .await?;
            let en = self
                .renderer
                .render(draft, LegalLocale::En, job.effective_at)
                .await?;
            artifacts.push(LegalArtifact {
                slug: draft.slug.clone(),
                pdfs: Localized {
                    zh: zh.pdf,
                    en: en.pdf,
                },
                search: Localized {
                    zh: zh.search,
                    en: en.search,
                },
            });
        }
        Ok(artifacts)
    }

    async fn run(&self) -> IdentityResult<()> {
        let Some(job) = self.store.claim().await? else {
            return Ok(());
        };
        let artifacts = match self.artifacts(&job).await {
            Ok(artifacts) => artifacts,
            Err(reason) => return self.store.fail(&job, reason).await,
        };
        match self.store.publish(&job, artifacts).await {
            Ok(()) => Ok(()),
            Err(IdentityError::Conflict) => self.store.fail(&job, "publication_conflict").await,
            Err(IdentityError::Invalid) => self.store.fail(&job, "invalid_artifacts").await,
            Err(error) => Err(error),
        }
    }
}

impl ScheduledTask for PublicationTask {
    fn run_cycle(
        &self,
        _context: WorkerCycleContext,
    ) -> futures::future::BoxFuture<'_, Result<(), WorkerTaskError>> {
        Box::pin(async move {
            self.run()
                .await
                .map_err(|_| WorkerTaskError::safe("legal publication cycle failed"))
        })
    }
}
