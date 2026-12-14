use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::Path,
    sync::Arc,
    time::Duration,
};

use chrono::{DateTime, Utc};
use ovload_admin::{
    model::system::{
        SystemOperationKind, SystemOperationState, SystemOperationStatus, SystemUpdateEvent,
        SystemUpdateEventLevel, SystemUpdateStatus,
    },
    ports::system::SystemUpdateEventStream,
};
use serde::{Deserialize, Serialize};

use super::{
    OperationError, SystemUpdateConfig, conflict, internal, invalid, release::validate_repository,
    state::operation_id,
};

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Action {
    Update,
    Rollback,
    Restart,
}

impl Action {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Update => "update",
            Self::Rollback => "rollback",
            Self::Restart => "restart",
        }
    }

    fn kind(self) -> SystemOperationKind {
        match self {
            Self::Update => SystemOperationKind::Update,
            Self::Rollback => SystemOperationKind::Rollback,
            Self::Restart => SystemOperationKind::Restart,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Command {
    pub(super) operation_id: String,
    pub(super) action: Action,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) target_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) image: Option<String>,
    pub(super) requested_at: DateTime<Utc>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Step {
    Queued,
    Pulling,
    Restarting,
    Checking,
    RollingBack,
    Completed,
    RolledBack,
    Failed,
}

impl Step {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Pulling => "pulling",
            Self::Restarting => "restarting",
            Self::Checking => "checking",
            Self::RollingBack => "rolling_back",
            Self::Completed => "completed",
            Self::RolledBack => "rolled_back",
            Self::Failed => "failed",
        }
    }

    fn status(self) -> SystemOperationStatus {
        match self {
            Self::Completed => SystemOperationStatus::Succeeded,
            Self::RolledBack | Self::Failed => SystemOperationStatus::Failed,
            _ => SystemOperationStatus::Running,
        }
    }

    pub(super) fn terminal(self) -> bool {
        self.status() != SystemOperationStatus::Running
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Progress {
    pub(super) step: Step,
    pub(super) message: String,
    pub(super) at: DateTime<Utc>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Operation {
    pub(super) operation_id: String,
    pub(super) action: Action,
    pub(super) target_version: Option<String>,
    pub(super) requested_at: DateTime<Utc>,
    pub(super) events: Vec<Progress>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Snapshot {
    pub(super) previous_version: Option<String>,
    pub(super) operation: Option<Operation>,
}

pub(super) fn canonical_tag(tag: &str) -> Option<&str> {
    let version = tag.strip_prefix('v')?;
    let parsed = semver::Version::parse(version).ok()?;
    (tag.len() <= 128 && parsed.build.is_empty() && parsed.to_string() == version)
        .then_some(version)
}

pub(super) fn validate_registry(registry: &str) -> Result<String, OperationError> {
    let trimmed = registry.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.len() > 253 {
        return Err(invalid("invalid Docker image registry"));
    }
    let (host, port) = match trimmed.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (trimmed.as_str(), None),
    };
    if let Some(port) = port
        && (port.is_empty()
            || !port.bytes().all(|b| b.is_ascii_digit())
            || port.parse::<u16>().is_err())
    {
        return Err(invalid("invalid Docker image registry port"));
    }
    if !host.contains('.')
        || host.split('.').any(|label| {
            label.is_empty()
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
    {
        return Err(invalid("invalid Docker image registry host"));
    }
    Ok(trimmed)
}

pub(super) fn image_reference(
    registry: &str,
    repository: &str,
    tag: &str,
) -> Result<String, OperationError> {
    let registry = validate_registry(registry)?;
    validate_repository(repository)?;
    if repository.split('/').any(|component| {
        component
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(str::is_empty)
    }) {
        return Err(invalid(
            "update repository is not a valid container image name",
        ));
    }
    canonical_tag(tag).ok_or_else(|| invalid("invalid Docker release tag"))?;
    Ok(format!(
        "{registry}/{}:{tag}",
        repository.to_ascii_lowercase()
    ))
}

pub(super) fn enqueue(
    directory: &Path,
    action: Action,
    release: Option<(String, String)>,
) -> Result<String, OperationError> {
    let operation_id = operation_id(action.name());
    let (target_version, image) = release.unzip();
    let command = Command {
        operation_id: operation_id.clone(),
        action,
        target_version,
        image,
        requested_at: Utc::now(),
    };
    let bytes = serde_json::to_vec(&command).map_err(ipc_error)?;
    let temp = directory.join(format!(".{operation_id}.json"));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                conflict("The Docker updater directory is missing")
            } else {
                ipc_error(error)
            }
        })?;
    let result = (|| {
        file.write_all(&bytes).map_err(ipc_error)?;
        file.sync_all().map_err(ipc_error)?;
        drop(file);
        // A simultaneous caller cannot overwrite a pending or active command.
        fs::hard_link(&temp, directory.join("command.json")).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                conflict("Docker system operation already running")
            } else {
                ipc_error(error)
            }
        })
    })();
    if let Err(error) = fs::remove_file(temp) {
        tracing::warn!(%operation_id, %error, "could not remove temporary updater command");
    }
    result.map(|()| operation_id)
}

pub(super) fn status(config: &SystemUpdateConfig) -> Result<SystemUpdateStatus, OperationError> {
    let snapshot = snapshot(&config.docker_updater_dir)?;
    let operation = snapshot.operation;
    let last = operation.as_ref().and_then(|item| item.events.last());
    let status = last.map_or(SystemOperationStatus::Idle, |event| event.step.status());
    let error = last.filter(|_| status == SystemOperationStatus::Failed);
    Ok(SystemUpdateStatus {
        current_version: Some(config.version.clone()),
        previous_version: snapshot.previous_version,
        need_restart: false,
        operation: SystemOperationState {
            operation_id: operation.as_ref().map(|item| item.operation_id.clone()),
            kind: operation.as_ref().map(|item| item.action.kind()),
            status,
            target_version: operation
                .as_ref()
                .and_then(|item| item.target_version.clone()),
            message: last.map(|item| item.message.clone()),
            error: error.map(|item| item.message.clone()),
            started_at: operation.as_ref().map(|item| item.requested_at),
            finished_at: last.filter(|item| item.step.terminal()).map(|item| item.at),
        },
    })
}

pub(super) fn events(config: Arc<SystemUpdateConfig>) -> SystemUpdateEventStream {
    let mut interval = tokio::time::interval(Duration::from_millis(500));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    Box::pin(futures::stream::unfold(
        (
            config,
            interval,
            String::new(),
            0usize,
            Vec::new().into_iter(),
        ),
        |(config, mut interval, mut id, mut seen, mut pending)| async move {
            loop {
                if let Some(event) = pending.next() {
                    return Some((event, (config, interval, id, seen, pending)));
                }
                interval.tick().await;
                let Ok(Snapshot {
                    operation: Some(operation),
                    ..
                }) = snapshot(&config.docker_updater_dir)
                else {
                    continue;
                };
                if id != operation.operation_id {
                    id = operation.operation_id.clone();
                    seen = 0;
                }
                pending = operation
                    .events
                    .iter()
                    .enumerate()
                    .skip(seen)
                    .map(|(index, event)| SystemUpdateEvent {
                        id: format!("{id}-{index}"),
                        operation_id: Some(id.clone()),
                        level: match event.step {
                            Step::Completed => SystemUpdateEventLevel::Success,
                            Step::RolledBack => SystemUpdateEventLevel::Warning,
                            Step::Failed => SystemUpdateEventLevel::Error,
                            _ => SystemUpdateEventLevel::Info,
                        },
                        step: Some(event.step.name().to_owned()),
                        message: event.message.clone(),
                        terminal: event.step.terminal(),
                        progress_percent: match event.step {
                            Step::Completed => Some(100),
                            _ => None,
                        },
                        occurred_at: event.at,
                    })
                    .collect::<Vec<_>>()
                    .into_iter();
                seen = operation.events.len();
            }
        },
    ))
}

fn snapshot(directory: &Path) -> Result<Snapshot, OperationError> {
    // Read command first so removal after a terminal write cannot expose stale status.
    let command = read_json::<Command>(directory, "command.json")?;
    let mut status = read_json::<Snapshot>(directory, "status.json")?.unwrap_or_default();
    if let Some(command) = command
        && status
            .operation
            .as_ref()
            .is_none_or(|item| item.operation_id != command.operation_id)
    {
        status.operation = Some(Operation {
            operation_id: command.operation_id,
            action: command.action,
            target_version: command.target_version,
            requested_at: command.requested_at,
            events: vec![Progress {
                step: Step::Queued,
                message: "Waiting for the Docker updater".to_owned(),
                at: command.requested_at,
            }],
        });
    }
    Ok(status)
}

fn read_json<T: serde::de::DeserializeOwned>(
    directory: &Path,
    name: &str,
) -> Result<Option<T>, OperationError> {
    let path = directory.join(name);
    match fs::symlink_metadata(&path) {
        Ok(value) if !value.is_file() => return Err(internal("invalid Docker updater state file")),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(ipc_error(error)),
    }
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(ipc_error(error)),
    };
    let mut bytes = Vec::new();
    file.take(64 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(ipc_error)?;
    if bytes.len() > 64 * 1024 {
        return Err(internal("Docker updater state exceeds size limit"));
    }
    serde_json::from_slice(&bytes).map(Some).map_err(ipc_error)
}

fn ipc_error(error: impl std::fmt::Display) -> OperationError {
    tracing::warn!(%error, "Docker updater IPC failed");
    internal("Docker updater state is unavailable")
}
