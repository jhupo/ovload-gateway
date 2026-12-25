//! Publishes frozen legal drafts and records publication failures.

use std::sync::Arc;

use ovload_core::task::{ScheduledTask, WorkerCycleContext, WorkerTaskError};

use crate::{
    model::identity_access::{IdentityError, IdentityResult},
    ports::legal::LegalStore,
};

pub(crate) struct PublicationTask {
    pub store: Arc<dyn LegalStore>,
}

impl PublicationTask {
    async fn run(&self) -> IdentityResult<()> {
        let Some(job) = self.store.claim().await? else {
            return Ok(());
        };
        match self.store.publish(&job).await {
            Ok(()) => Ok(()),
            Err(IdentityError::Conflict) => self.store.fail(&job, "publication_conflict").await,
            Err(IdentityError::Invalid) => self.store.fail(&job, "invalid_draft").await,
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
