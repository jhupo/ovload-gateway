use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, chown},
    path::{Path, PathBuf},
};

use chrono::Utc;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::Error;
use crate::system_update::docker::{Command, Operation, Progress, Snapshot, Step};

const STATE_LIMIT: u64 = 64 * 1024;
const MAX_EVENTS: usize = 32;

pub(super) struct State {
    directory: PathBuf,
    private: PathBuf,
    gateway_uid: u32,
    owner: u32,
    _lock: File,
}

#[derive(Deserialize, Serialize)]
pub(super) struct SavedImage {
    pub(super) id: String,
    pub(super) version: String,
}

impl SavedImage {
    pub(super) fn reference(&self) -> String {
        format!(
            "ovload-gateway-rollback:{}",
            self.id.trim_start_matches("sha256:")
        )
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct Transaction {
    pub(super) old_id: String,
    pub(super) name: String,
    pub(super) original: SavedImage,
    pub(super) target_id: String,
    pub(super) committed: bool,
    pub(super) operation: Operation,
}

impl State {
    pub(super) fn open(
        directory: PathBuf,
        gateway_uid: u32,
        gateway_gid: u32,
        owner: u32,
    ) -> Result<Self, Error> {
        let mount = directory
            .parent()
            .filter(|parent| parent.is_absolute() && parent.parent().is_some())
            .ok_or("UPDATER_DIR must be an absolute directory below the runtime volume root")?;

        // The gateway can create its own runtime files under the volume root but
        // cannot rename the root-owned IPC directory or its journal.
        ensure_directory(mount, owner, gateway_gid, 0o1770, Some(gateway_uid))?;
        ensure_directory(&directory, owner, gateway_gid, 0o1770, None)?;
        let private = directory.join(".sidecar");
        ensure_directory(
            &private,
            owner,
            if owner == 0 { 0 } else { gateway_gid },
            0o700,
            None,
        )?;

        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(private.join("lock"))?;
        lock.try_lock()?;
        Ok(Self {
            directory,
            private,
            gateway_uid,
            owner,
            _lock: lock,
        })
    }

    pub(super) fn command(&self) -> Result<Option<Command>, Error> {
        let source = self.directory.join("command.json");
        let claimed = self.private.join("command");
        remove_if_exists(&claimed)?;
        // A hard link into the private directory pins the command's inode
        // before any checks. A regular-file check there cannot race a rename.
        match fs::hard_link(source, &claimed) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        let result = read_json(&claimed, self.gateway_uid);
        remove_if_exists(&claimed)?;
        result
    }

    pub(super) fn clear_command(&self) -> Result<(), Error> {
        remove_if_exists(&self.directory.join("command.json"))?;
        Ok(())
    }

    pub(super) fn initialize_status(&self) -> Result<(), Error> {
        let mut snapshot = self.snapshot()?.unwrap_or_default();
        snapshot.previous_version = self.rollback()?.map(|image| image.version);
        write_json(
            &self.private,
            &self.directory.join("status.json"),
            &snapshot,
            0o644,
        )
    }

    pub(super) fn ready(&self) -> Result<(), Error> {
        write_json(&self.private, &self.private.join("ready"), &true, 0o600)
    }

    pub(super) fn not_ready(&self) -> Result<(), Error> {
        remove_if_exists(&self.private.join("ready"))?;
        Ok(())
    }

    fn snapshot(&self) -> Result<Option<Snapshot>, Error> {
        read_json(&self.directory.join("status.json"), self.owner)
    }

    pub(super) fn terminal_operation(&self, id: &str) -> Result<bool, Error> {
        Ok(self
            .snapshot()?
            .and_then(|snapshot| snapshot.operation)
            .is_some_and(|op| {
                op.operation_id == id && op.events.last().is_some_and(|entry| entry.step.terminal())
            }))
    }

    pub(super) fn resume_events(&self, operation: &mut Operation) -> Result<(), Error> {
        if let Some(previous) = self.snapshot()?.and_then(|snapshot| snapshot.operation)
            && previous.operation_id == operation.operation_id
        {
            operation.events = previous.events;
        }
        Ok(())
    }

    pub(super) fn step(
        &self,
        operation: &mut Operation,
        step: Step,
        message: &str,
    ) -> Result<(), Error> {
        if operation.events.len() < MAX_EVENTS || step.terminal() {
            operation.events.push(Progress {
                step,
                message: message.to_owned(),
                at: Utc::now(),
            });
        }
        write_json(
            &self.private,
            &self.directory.join("status.json"),
            &Snapshot {
                previous_version: self.rollback()?.map(|image| image.version),
                operation: Some(operation.clone()),
            },
            0o644,
        )?;
        println!("{} {}: {message}", operation.operation_id, step.name());
        Ok(())
    }

    pub(super) fn rollback(&self) -> Result<Option<SavedImage>, Error> {
        read_json(&self.private.join("rollback.json"), self.owner)
    }

    pub(super) fn save_rollback(&self, image: &SavedImage) -> Result<(), Error> {
        write_json(
            &self.private,
            &self.private.join("rollback.json"),
            image,
            0o600,
        )
    }

    pub(super) fn transaction(&self) -> Result<Option<Transaction>, Error> {
        read_json(&self.private.join("transaction.json"), self.owner)
    }

    pub(super) fn save_transaction(&self, transaction: &Transaction) -> Result<(), Error> {
        write_json(
            &self.private,
            &self.private.join("transaction.json"),
            transaction,
            0o600,
        )
    }

    pub(super) fn clear_transaction(&self) -> Result<(), Error> {
        remove_if_exists(&self.private.join("transaction.json"))?;
        File::open(&self.private)?.sync_all()?;
        Ok(())
    }
}

fn ensure_directory(
    path: &Path,
    uid: u32,
    gid: u32,
    mode: u32,
    prior_owner: Option<u32>,
) -> Result<(), Error> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || (metadata.uid() != uid && prior_owner != Some(metadata.uid())) {
        return Err("Unexpected owner or file type for the Docker updater directory".into());
    }
    if metadata.uid() != uid || metadata.gid() != gid {
        chown(path, Some(uid), Some(gid))?;
    }
    if metadata.mode() & 0o7777 != mode {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

fn read_json<T: DeserializeOwned>(path: &Path, uid: u32) -> Result<Option<T>, Error> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() || metadata.uid() != uid || metadata.len() > STATE_LIMIT {
        return Err("Invalid Docker updater state file".into());
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(STATE_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > STATE_LIMIT {
        return Err("Docker updater state file exceeds the size limit".into());
    }
    Ok(Some(serde_json::from_slice(&bytes)?))
}

fn write_json<T: Serialize>(private: &Path, path: &Path, data: &T, mode: u32) -> Result<(), Error> {
    let temporary = private.join("write.tmp");
    remove_if_exists(&temporary)?;
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(mode)
        .open(&temporary)?;
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    file.write_all(&serde_json::to_vec(data)?)?;
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    File::open(path.parent().ok_or("Updater state path has no parent")?)?.sync_all()?;
    Ok(())
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
