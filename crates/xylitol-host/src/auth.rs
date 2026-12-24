//! 邀请令牌存储：`blake3` 哈希落盘（`0600` 原子写）、可注入时钟过期与吊销即断活跃连接。

use crate::protocol::{
    CreatedInviteResponse, InviteSummary, Principal, PrincipalRole, PrincipalScope,
};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xylitol_core::Clock;
use xylitol_sdk::ThreadId;

const DEFAULT_TTL_SECS: u64 = 3_600;
const MAX_TTL_SECS: u64 = 7 * 86_400;
const INVITES_FILE: &str = "invites.json";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct StoredInvite {
    invite_id: String,
    label: String,
    role: PrincipalRole,
    scope: PrincipalScope,
    token_hash: String,
    created_at_ms: i64,
    expires_at_ms: i64,
    #[serde(default)]
    revoked: bool,
}

impl StoredInvite {
    fn summary(&self) -> InviteSummary {
        InviteSummary {
            invite_id: self.invite_id.clone(),
            label: self.label.clone(),
            role: self.role,
            scope: self.scope.clone(),
            created_at_ms: self.created_at_ms,
            expires_at_ms: self.expires_at_ms,
            revoked: self.revoked,
        }
    }
}

/// 邀请令牌仓库（宿主唯一真源）：按 `blake3(raw_token)` 索引，明文不落盘。
pub struct InviteStore {
    path: PathBuf,
    clock: Arc<dyn Clock>,
    invites: RwLock<HashMap<String, StoredInvite>>,
    active_connections: RwLock<HashMap<String, Vec<CancellationToken>>>,
}

impl InviteStore {
    /// 从 `<data_dir>/invites.json` 加载邀请仓库；文件不存在时从空仓库启动。
    pub fn open(data_dir: &Path, clock: Arc<dyn Clock>) -> Result<Self, String> {
        let path = data_dir.join(INVITES_FILE);
        let invites = if path.is_file() {
            let raw =
                fs::read(&path).map_err(|e| format!("read invites {}: {e}", path.display()))?;
            let list: Vec<StoredInvite> = serde_json::from_slice(&raw)
                .map_err(|e| format!("parse invites {}: {e}", path.display()))?;
            list.into_iter()
                .map(|record| (record.invite_id.clone(), record))
                .collect()
        } else {
            HashMap::new()
        };
        Ok(Self {
            path,
            clock,
            invites: RwLock::new(invites),
            active_connections: RwLock::new(HashMap::new()),
        })
    }

    /// 返回落盘文件路径（测试校验权限与明文不落地时使用）。
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 创建邀请；禁止签发 `Admin`，令牌为 `xinv_` + 两个 v4 UUID 拼接的 64 位十六进制。
    pub fn create_invite(
        &self,
        label: String,
        role: PrincipalRole,
        scope: PrincipalScope,
        ttl_secs: Option<u64>,
    ) -> Result<CreatedInviteResponse, String> {
        if matches!(role, PrincipalRole::Admin) {
            return Err("forbidden: cannot issue an admin invite".into());
        }
        let ttl = ttl_secs.unwrap_or(DEFAULT_TTL_SECS);
        if ttl == 0 || ttl > MAX_TTL_SECS {
            return Err(format!(
                "invalid: ttl_secs must be within 1..={MAX_TTL_SECS}"
            ));
        }
        let token = format!(
            "xinv_{}{}",
            Uuid::new_v4().simple(),
            Uuid::new_v4().simple()
        );
        let token_hash = hash_token(&token);
        let now_ms = self.clock.now_ms();
        let record = StoredInvite {
            invite_id: format!("inv_{}", Uuid::new_v4().simple()),
            label,
            role,
            scope,
            token_hash,
            created_at_ms: now_ms,
            expires_at_ms: now_ms + (ttl as i64) * 1_000,
            revoked: false,
        };
        let summary = record.summary();
        {
            let mut guard = self.invites.write().unwrap();
            guard.insert(record.invite_id.clone(), record);
            self.persist_locked(&guard)?;
        }
        Ok(CreatedInviteResponse {
            invite: summary,
            token,
        })
    }

    /// 列出全部邀请摘要（按创建时间与标识稳定排序）。
    pub fn list_invites(&self) -> Vec<InviteSummary> {
        let guard = self.invites.read().unwrap();
        let mut rows: Vec<InviteSummary> = guard.values().map(StoredInvite::summary).collect();
        rows.sort_by(|a, b| {
            a.created_at_ms
                .cmp(&b.created_at_ms)
                .then_with(|| a.invite_id.cmp(&b.invite_id))
        });
        rows
    }

    /// 吊销邀请、落盘并立即取消该邀请名下全部活跃连接令牌。
    pub fn revoke_invite(&self, invite_id: &str) -> Result<InviteSummary, String> {
        let (summary, tokens) = {
            let mut invites = self.invites.write().unwrap();
            let Some(record) = invites.get_mut(invite_id) else {
                return Err(format!("invite {invite_id} not found"));
            };
            record.revoked = true;
            let summary = record.summary();
            self.persist_locked(&invites)?;
            // ~keep 锁序固定为 invites -> active_connections，避免与注册路径互锁。
            let tokens = self
                .active_connections
                .write()
                .unwrap()
                .remove(invite_id)
                .unwrap_or_default();
            (summary, tokens)
        };
        for token in tokens {
            token.cancel();
        }
        Ok(summary)
    }

    /// 验证令牌哈希、吊销位与过期时间；通过时返回对应 `Principal`。
    pub fn authenticate(&self, token: &str) -> Option<Principal> {
        let token_hash = hash_token(token);
        let now_ms = self.clock.now_ms();
        let guard = self.invites.read().unwrap();
        let record = guard
            .values()
            .find(|record| record.token_hash == token_hash)?;
        if record.revoked || now_ms >= record.expires_at_ms {
            return None;
        }
        Some(Principal {
            actor_id: format!("invite:{}", record.invite_id),
            role: record.role,
            scope: record.scope.clone(),
            invite_id: Some(record.invite_id.clone()),
        })
    }

    /// 登记活跃 WS 连接令牌；若邀请已吊销或不存在则立即取消该令牌。
    pub fn register_connection(&self, invite_id: &str, token: CancellationToken) {
        let now_ms = self.clock.now_ms();
        let mut registered = false;
        {
            // ~keep 全程持有 invites 读锁再取 active_connections 写锁，封死吊销/注册竞态。
            let invites = self.invites.read().unwrap();
            if let Some(record) = invites.get(invite_id)
                && !record.revoked
                && now_ms < record.expires_at_ms
            {
                let mut active = self.active_connections.write().unwrap();
                active.retain(|_, tokens| {
                    tokens.retain(|entry| !entry.is_cancelled());
                    !tokens.is_empty()
                });
                active
                    .entry(invite_id.to_owned())
                    .or_default()
                    .push(token.clone());
                registered = true;
            }
        }
        if !registered {
            token.cancel();
        }
    }

    fn persist_locked(&self, invites: &HashMap<String, StoredInvite>) -> Result<(), String> {
        let mut rows: Vec<&StoredInvite> = invites.values().collect();
        rows.sort_by(|a, b| {
            a.created_at_ms
                .cmp(&b.created_at_ms)
                .then_with(|| a.invite_id.cmp(&b.invite_id))
        });
        let body =
            serde_json::to_vec_pretty(&rows).map_err(|e| format!("serialize invites: {e}"))?;
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("create invites dir {}: {e}", parent.display()))?;
        }
        let tmp = self
            .path
            .with_extension(format!("json.{}.tmp", Uuid::new_v4().simple()));
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)
                .map_err(|e| format!("open invites tmp: {e}"))?;
            file.write_all(&body)
                .map_err(|e| format!("write invites tmp: {e}"))?;
            file.sync_all()
                .map_err(|e| format!("sync invites tmp: {e}"))?;
        }
        #[cfg(not(unix))]
        {
            fs::write(&tmp, &body).map_err(|e| format!("write invites tmp: {e}"))?;
        }
        fs::rename(&tmp, &self.path).map_err(|e| format!("rename invites: {e}"))?;
        Ok(())
    }
}

fn hash_token(token: &str) -> String {
    blake3::hash(token.as_bytes()).to_hex().to_string()
}

const FRAME_TICKET_TTL_MS: i64 = 30_000;
const MAX_FRAME_TICKETS: usize = 256;

#[derive(Debug, Clone)]
struct FrameTicketEntry {
    ticket: String,
    thread_id: ThreadId,
    surface_id: String,
    expires_at_ms: i64,
}

/// HTML Overlay 帧票证仓库：纯内存、30 秒单次有效、容量上限淘汰最旧条目。
pub struct FrameTicketStore {
    clock: Arc<dyn Clock>,
    entries: Mutex<VecDeque<FrameTicketEntry>>,
}

impl FrameTicketStore {
    /// 使用宿主统一注入时钟构造空票证仓库。
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            entries: Mutex::new(VecDeque::new()),
        }
    }

    /// 签发 128-bit 不透明票证；过期条目先清理，满载时淘汰最旧条目。
    pub fn issue(&self, thread_id: &ThreadId, surface_id: &str) -> String {
        let now_ms = self.clock.now_ms();
        let ticket = Uuid::new_v4().simple().to_string();
        let mut guard = self.entries.lock().expect("frame ticket store poisoned");
        guard.retain(|entry| entry.expires_at_ms > now_ms);
        while guard.len() >= MAX_FRAME_TICKETS {
            guard.pop_front();
        }
        guard.push_back(FrameTicketEntry {
            ticket: ticket.clone(),
            thread_id: thread_id.clone(),
            surface_id: surface_id.to_owned(),
            expires_at_ms: now_ms + FRAME_TICKET_TTL_MS,
        });
        ticket
    }

    /// 仅当票证、`[[Thread]]` 与 Surface 全部匹配且未过期时消费成功；消费即删。
    pub fn consume_once(&self, ticket: &str, thread_id: &ThreadId, surface_id: &str) -> bool {
        let now_ms = self.clock.now_ms();
        let mut guard = self.entries.lock().expect("frame ticket store poisoned");
        let Some(index) = guard.iter().position(|entry| entry.ticket == ticket) else {
            return false;
        };
        let entry = &guard[index];
        if &entry.thread_id != thread_id || entry.surface_id != surface_id {
            return false;
        }
        let expired = now_ms >= entry.expires_at_ms;
        guard.remove(index);
        !expired
    }
}
