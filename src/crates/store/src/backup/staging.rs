//! 受控暂存目录：权限校验、磁盘空间检查与原子改名

use std::path::{Path, PathBuf};

use crate::{StoreError, StoreResult};

/// 单任务暂存归档上限（默认 64 GiB）
pub const DEFAULT_MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024 * 1024;
/// 暂存目录所需的最小剩余空间；与单归档上限解耦，避免小磁盘环境被 64 GiB 门槛误拒
const MIN_STAGING_FREE_BYTES: u64 = 1024 * 1024 * 1024;

/// 备份暂存区
/// 只负责文件系统；归档校验与上传由调用方负责
#[derive(Debug, Clone)]
pub struct StagingArea {
    base_dir: PathBuf,
    max_archive_bytes: u64,
}

impl StagingArea {
    /// 创建暂存区并确保目录存在、权限为仅运行用户可读写（0700）
    ///
    /// # Errors
    ///
    /// 目录创建或权限设置失败时返回 [`StoreError`]
    pub fn open(base_dir: PathBuf, max_archive_bytes: u64) -> StoreResult<Self> {
        std::fs::create_dir_all(&base_dir)
            .map_err(|source| unavailable("create staging directory", source))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&base_dir, std::fs::Permissions::from_mode(0o700))
                .map_err(|source| unavailable("set staging directory permissions", source))?;
        }
        let metadata = std::fs::metadata(&base_dir)
            .map_err(|source| unavailable("read staging directory metadata", source))?;
        if !metadata.is_dir() {
            return Err(invalid("staging path is not a directory"));
        }
        Ok(Self {
            base_dir,
            max_archive_bytes,
        })
    }

    /// 未完成归档的暂存路径
    #[must_use]
    pub fn partial_path(&self, backup_id: &str) -> PathBuf {
        self.base_dir.join(format!("{backup_id}.partial"))
    }

    /// 完成归档的暂存路径
    #[must_use]
    pub fn final_path(&self, backup_id: &str) -> PathBuf {
        self.base_dir.join(format!("{backup_id}.sql.gz"))
    }

    /// 根据本次导出前的可用空间限制归档大小，并为其他服务预留空间。
    ///
    /// # Errors
    ///
    /// 剩余空间不足或读取失败时返回 [`crate::StoreError`]
    pub fn archive_limit(&self) -> StoreResult<u64> {
        let free = fs2::available_space(&self.base_dir)
            .map_err(|source| unavailable("read staging free space", source))?;
        if free <= MIN_STAGING_FREE_BYTES {
            return Err(StoreError::InvalidData {
                source: None,
                entity: "backup staging",
                message: "staging disk space is below 1 GiB".to_owned(),
            });
        }
        Ok(self.max_archive_bytes.min(free - MIN_STAGING_FREE_BYTES))
    }

    /// 清理该备份在暂存区的全部文件；不存在视为成功
    ///
    /// # Errors
    ///
    /// 文件删除失败时返回错误，仍尝试清理另一条路径
    pub fn cleanup(&self, backup_id: &str) -> StoreResult<()> {
        let partial = remove_if_exists(&self.partial_path(backup_id));
        let complete = remove_if_exists(&self.final_path(backup_id));
        partial
            .and(complete)
            .map_err(|source| unavailable("remove staged archive", source))
    }

    /// 校验一个已完成归档的暂存路径归属本暂存区
    #[must_use]
    pub fn owns(&self, path: &Path) -> bool {
        path.parent() == Some(self.base_dir.as_path())
    }
}

fn unavailable(
    operation: &'static str,
    source: impl std::error::Error + Send + Sync + 'static,
) -> StoreError {
    crate::postgres_unavailable(operation, source)
}

fn invalid(message: &str) -> StoreError {
    StoreError::InvalidData {
        source: None,
        entity: "backup staging",
        message: message.to_owned(),
    }
}

pub(super) fn remove_if_exists(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
