//! Host 守护进程锁文件（`host.lock.json`，强制 `0600` 权限与原子替换）。

use crate::assembly::HostError;
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

/// 写入 `~/.xylitol/host.lock.json` 的本机守护进程发现信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostLockInfo {
    pub pid: u32,
    pub uds_path: PathBuf,
    pub http_addr: SocketAddr,
    pub token: String,
}

impl HostLockInfo {
    /// 原子写入锁文件并施加 `0600` 权限（同挂载点临时文件 + `rename`）。
    pub fn write_atomic(&self, path: &Path) -> Result<(), HostError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| HostError::Transport(e.to_string()))?;
        }
        let body = serde_json::to_vec_pretty(self)
            .map_err(|e| HostError::Transport(format!("serialize host lock: {e}")))?;
        let tmp = path.with_extension(format!("lock.{}.tmp", std::process::id()));
        fs::write(&tmp, &body).map_err(|e| HostError::Transport(e.to_string()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))
                .map_err(|e| HostError::Transport(e.to_string()))?;
        }
        fs::rename(&tmp, path).map_err(|e| HostError::Transport(e.to_string()))?;
        Ok(())
    }

    /// 读取锁文件；不存在时返回 `Ok(None)`。
    pub fn read(path: &Path) -> Result<Option<Self>, HostError> {
        if !path.is_file() {
            return Ok(None);
        }
        let raw = fs::read(path).map_err(|e| HostError::Transport(e.to_string()))?;
        let info = serde_json::from_slice(&raw)
            .map_err(|e| HostError::Transport(format!("parse host lock: {e}")))?;
        Ok(Some(info))
    }

    /// 仅当锁文件仍归属当前进程 PID 时清理，避免误删新拉起的守护进程锁。
    pub fn remove_if_owned(path: &Path, expected_pid: u32) {
        if let Ok(Some(info)) = Self::read(path)
            && info.pid == expected_pid
        {
            let _ = fs::remove_file(path);
        }
    }
}
