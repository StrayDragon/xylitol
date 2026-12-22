//! 同仓串行写保护与显式 Opt-in Worktree 并行写协调器。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

/// 按规范化 `effective_local_dir` 索引的项目写协调器。
///
/// - 共享同一 `project_root` 且未绑定独立 worktree 的多条 `[[Thread]]` 自动串行保护；
/// - 显式绑定独立 `worktree_path` 的 `[[Thread]]` 映射到不同规范路径键，天然支持安全并行写入。
#[derive(Default, Clone)]
pub struct ProjectWriteCoordinator {
    locks: Arc<Mutex<HashMap<PathBuf, Arc<AsyncMutex<()>>>>>,
}

/// 持有期间保证同一有效目录只有一个写操作在推进。
pub struct ProjectWritePermit {
    canonical_dir: PathBuf,
    _guard: OwnedMutexGuard<()>,
}

impl ProjectWritePermit {
    /// 返回本次加锁的规范化目录键。
    pub fn canonical_dir(&self) -> &Path {
        &self.canonical_dir
    }
}

impl ProjectWriteCoordinator {
    /// 创建协调器实例。
    pub fn new() -> Self {
        Self::default()
    }

    /// 获取目标有效目录的排他写许可（相同目录排队，不同 worktree 立即并行）。
    pub async fn acquire_write_permit(&self, effective_dir: &Path) -> ProjectWritePermit {
        let key = canonical_lock_key(effective_dir);
        let mutex = {
            let mut guard = self.locks.lock().expect("write coordinator lock poisoned");
            Arc::clone(
                guard
                    .entry(key.clone())
                    .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
            )
        };
        let permit_guard = mutex.lock_owned().await;
        ProjectWritePermit {
            canonical_dir: key,
            _guard: permit_guard,
        }
    }

    /// 尝试非阻塞获取写许可（供测试或快速探测使用）。
    pub fn try_acquire_write_permit(&self, effective_dir: &Path) -> Option<ProjectWritePermit> {
        let key = canonical_lock_key(effective_dir);
        let mutex = {
            let mut guard = self.locks.lock().expect("write coordinator lock poisoned");
            Arc::clone(
                guard
                    .entry(key.clone())
                    .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
            )
        };
        mutex.try_lock_owned().ok().map(|guard| ProjectWritePermit {
            canonical_dir: key,
            _guard: guard,
        })
    }
}

fn canonical_lock_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
