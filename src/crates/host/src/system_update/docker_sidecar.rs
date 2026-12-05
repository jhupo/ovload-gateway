//! Docker Compose update worker. Only the updater service opens the Engine socket.

#[cfg(unix)]
mod engine;
#[cfg(unix)]
mod state;

type Error = Box<dyn std::error::Error + Send + Sync>;

/// Run the Docker updater without initializing the gateway or any storage clients.
pub async fn run_docker_updater() -> Result<(), Error> {
    #[cfg(unix)]
    {
        worker::run().await
    }

    #[cfg(not(unix))]
    {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "docker-updater requires a Unix Docker Engine socket",
        )
        .into())
    }
}

#[cfg(unix)]
mod worker {
    use std::{env, path::PathBuf, time::Duration};

    use chrono::{TimeDelta, Utc};
    use tokio::{
        signal::unix::{SignalKind, signal},
        time::{Instant, sleep, timeout},
    };

    use super::{
        Error,
        engine::{Engine, image_hash, valid_name, valid_prefix},
        state::{State, Transaction},
    };
    use crate::system_update::docker::{Action, Command, Operation, Step, canonical_tag};

    pub(super) struct Worker {
        pub(super) engine: Engine,
        pub(super) state: State,
        pub(super) repository: String,
        pub(super) health_url: String,
        pub(super) health_timeout: Duration,
        pub(super) client: reqwest::Client,
    }

    pub(super) fn env_or(key: &str, default: &str) -> String {
        env::var(key).unwrap_or_else(|_| default.to_owned())
    }

    pub(super) async fn run() -> Result<(), Error> {
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        let socket = PathBuf::from(env_or("DOCKER_SOCKET", "/var/run/docker.sock"));
        let project = Engine::discover(&socket, env::var("HOSTNAME").ok().as_deref())
            .await
            .unwrap_or_else(|| env_or("COMPOSE_PROJECT", "ovload-gateway"));
        let service = env_or("GATEWAY_SERVICE", "gateway");
        if !valid_name(&project) || !valid_name(&service) {
            return Err("Invalid Docker Compose project or service name".into());
        }
        let prefix = env_or("ALLOWED_IMAGE_PREFIX", "ghcr.io/jhupo/ovload-gateway:v");
        let repository = valid_prefix(&prefix).ok_or("Invalid ALLOWED_IMAGE_PREFIX")?;
        let mut worker = Worker {
            engine: Engine {
                socket,
                project,
                service,
            },
            state: State::open(
                PathBuf::from(env_or("UPDATER_DIR", "/app/.runtime/updater")),
                env_or("GATEWAY_UID", "10001").parse()?,
                env_or("GATEWAY_GID", "10001").parse()?,
                0,
            )?,
            repository: repository.to_owned(),
            health_url: env_or("HEALTHZ_URL", "http://gateway:8080/healthz"),
            health_timeout: Duration::from_secs(30),
            client: health_client()?,
        };
        // Cancelling the worker leaves its durable journal for the next start.
        let result = tokio::select! {
            result = worker.serve() => result,
            _ = terminate.recv() => Ok(()),
            _ = interrupt.recv() => Ok(()),
        };
        worker.state.not_ready()?;
        result
    }

    pub(super) fn health_client() -> Result<reqwest::Client, reqwest::Error> {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(2))
            .build()
    }

    impl Worker {
        async fn serve(&mut self) -> Result<(), Error> {
            self.state.not_ready()?;
            self.recover().await?;
            self.state.initialize_status()?;
            self.state.ready()?;
            loop {
                self.poll().await?;
                sleep(Duration::from_secs(1)).await;
            }
        }

        pub(super) async fn poll(&mut self) -> Result<(), Error> {
            let command = match self.state.command() {
                Ok(Some(command)) => command,
                Ok(None) => return Ok(()),
                Err(error) => {
                    eprintln!("Docker updater rejected command: {error}");
                    return self.state.clear_command();
                }
            };
            if self.state.terminal_operation(&command.operation_id)? {
                return self.state.clear_command();
            }
            if !valid_operation_id(&command) {
                eprintln!("Docker updater rejected invalid operation ID");
                return self.state.clear_command();
            }
            let mut operation = Operation {
                operation_id: command.operation_id.clone(),
                action: command.action,
                target_version: command
                    .target_version
                    .as_deref()
                    .filter(|version| canonical_tag(&format!("v{version}")).is_some())
                    .map(str::to_owned),
                requested_at: command.requested_at,
                events: Vec::new(),
            };
            self.state.step(
                &mut operation,
                Step::Queued,
                "Docker updater accepted the request",
            )?;
            let result = self.execute(&command, &mut operation).await;
            if let Err(error) = result {
                eprintln!("Docker operation failed: {error}");
                if self.state.transaction()?.is_some() {
                    // Leave the command and journal intact if reconciliation also fails.
                    self.recover().await?;
                } else {
                    self.state.step(
                        &mut operation,
                        Step::Failed,
                        "Docker operation failed. Check the updater logs",
                    )?;
                }
            }
            self.state.clear_command()
        }

        async fn execute(&self, command: &Command, operation: &mut Operation) -> Result<(), Error> {
            let elapsed = Utc::now().signed_duration_since(command.requested_at);
            if !(TimeDelta::seconds(-60)..=TimeDelta::seconds(900)).contains(&elapsed) {
                return Err("Docker operation request has expired".into());
            }
            let tag = update_tag(command, &self.repository)?;
            let current = self.engine.gateway().await?;
            if command.action == Action::Restart {
                self.state.step(
                    operation,
                    Step::Restarting,
                    "Restarting the gateway container",
                )?;
                self.engine.restart(&current.id).await?;
                self.check(operation).await?;
                return self
                    .state
                    .step(operation, Step::Completed, "Gateway is healthy");
            }

            let original = self.engine.pin(&current.image).await?;
            let (target, expected_id) = if let Some(tag) = tag {
                self.state
                    .step(operation, Step::Pulling, "Pulling the GHCR release image")?;
                self.engine.pull(&self.repository, &tag).await?;
                (format!("{}:{tag}", self.repository), None)
            } else {
                let previous = self
                    .state
                    .rollback()?
                    .ok_or("No previous Docker image is available")?;
                image_hash(&previous.id)?;
                (previous.reference(), Some(previous.id))
            };
            let image_id = self.engine.image(&target).await?.id;
            image_hash(&image_id)?;
            if expected_id.is_some_and(|expected| expected != image_id) {
                return Err("The saved rollback image ID does not match".into());
            }
            let mut transaction = Transaction {
                old_id: current.id.clone(),
                name: current.name()?.to_owned(),
                original,
                target_id: image_id,
                committed: false,
                operation: operation.clone(),
            };
            // Validate the create payload before taking the gateway offline.
            let replacement = current.replacement(&target, &operation.operation_id)?;
            self.state.save_transaction(&transaction)?;
            self.state.step(
                operation,
                Step::Restarting,
                "Replacing the gateway container",
            )?;
            self.engine.replace(&transaction, replacement).await?;
            self.check(operation).await?;

            // A durable commit makes cleanup safe to retry even after deleting the old container.
            transaction.committed = true;
            transaction.operation = operation.clone();
            self.state.save_transaction(&transaction)?;
            self.commit(&mut transaction).await
        }

        async fn check(&self, operation: &mut Operation) -> Result<(), Error> {
            self.state.step(
                operation,
                Step::Checking,
                "Waiting for the gateway health check",
            )?;
            self.healthy().await
        }

        async fn healthy(&self) -> Result<(), Error> {
            let deadline = Instant::now() + self.health_timeout;
            loop {
                if let Ok(Ok(response)) = timeout(
                    deadline.saturating_duration_since(Instant::now()),
                    self.client.get(&self.health_url).send(),
                )
                .await
                    && response.status() == http::StatusCode::NO_CONTENT
                {
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err("Gateway health check timed out".into());
                }
                sleep(
                    Duration::from_secs(1).min(deadline.saturating_duration_since(Instant::now())),
                )
                .await;
            }
        }

        async fn commit(&self, transaction: &mut Transaction) -> Result<(), Error> {
            if transaction.original.id != transaction.target_id {
                self.state.save_rollback(&transaction.original)?;
            }
            self.engine.remove(&transaction.old_id).await?;
            self.state.step(
                &mut transaction.operation,
                Step::Completed,
                "Gateway is healthy",
            )?;
            self.state.clear_transaction()
        }

        pub(super) async fn recover(&self) -> Result<(), Error> {
            let Some(mut transaction) = self.state.transaction()? else {
                return Ok(());
            };
            if self
                .state
                .terminal_operation(&transaction.operation.operation_id)?
            {
                return self.state.clear_transaction();
            }
            self.state.resume_events(&mut transaction.operation)?;
            if transaction.committed {
                return self.commit(&mut transaction).await;
            }
            self.state.step(
                &mut transaction.operation,
                Step::RollingBack,
                "Restoring the previous gateway container",
            )?;
            let restored = async {
                self.engine.restore(&transaction).await?;
                self.healthy().await
            }
            .await;
            if let Err(error) = restored {
                eprintln!("Docker rollback failed: {error}");
                self.state.step(
                    &mut transaction.operation,
                    Step::Failed,
                    "The previous gateway could not be restored to a healthy state",
                )?;
            } else {
                self.state.step(
                    &mut transaction.operation,
                    Step::RolledBack,
                    "The requested change failed and the previous gateway is healthy",
                )?;
            }
            self.state.clear_transaction()
        }
    }

    fn update_tag(command: &Command, repo: &str) -> Result<Option<String>, Error> {
        match (&command.action, &command.target_version, &command.image) {
            (Action::Update, Some(version), Some(image)) => {
                let tag = format!("v{version}");
                if canonical_tag(&tag).is_none() || *image != format!("{repo}:{tag}") {
                    return Err(
                        "Image does not match the configured GHCR release repository".into(),
                    );
                }
                Ok(Some(tag))
            }
            (Action::Rollback | Action::Restart, None, None) => Ok(None),
            _ => Err("Invalid Docker operation fields".into()),
        }
    }

    fn valid_operation_id(command: &Command) -> bool {
        let prefix = format!("sysop-{}-", command.action.name());
        command
            .operation_id
            .strip_prefix(&prefix)
            .and_then(|id| id.split_once('-'))
            .is_some_and(|(time, sequence)| {
                time.parse::<u64>().is_ok()
                    && sequence.parse::<u64>().is_ok()
                    && [time, sequence]
                        .iter()
                        .all(|part| part.bytes().all(|byte| byte.is_ascii_digit()))
            })
    }
}

#[cfg(all(test, unix))]
#[path = "../../tests/system_update/docker_sidecar.rs"]
mod tests;
