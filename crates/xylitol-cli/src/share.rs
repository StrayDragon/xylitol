//! `xylitol share`：经本机 UDS 调用 Host 邀请接口，生成零中继 `#invite=` 链接并管理生命周期。

use crate::client::{UdsClient, default_lock_path, default_socket_path, resolve_data_dir};
use clap::Subcommand;
use std::path::PathBuf;
use std::process::ExitCode;
use xylitol_host::{
    CreatedInviteResponse, HostFrame, HostLockInfo, HostRequest, InviteSummary, PrincipalRole,
    PrincipalScope,
};

/// `xylitol share` 子动作。
#[derive(Debug, Clone, Subcommand)]
pub enum ShareAction {
    /// 创建邀请并在 stdout 输出 `#invite=` 链接
    Create {
        /// 展示用标签（也会写入被邀请方的 `principal` 审计字段）
        #[arg(long, default_value = "guest")]
        label: String,
        /// 角色：`viewer` / `participant` / `editor`（禁止签发 `admin`）
        #[arg(long, default_value = "viewer")]
        role: String,
        /// 作用域：`all`、`thread:<id>` 或 `session:<id>`
        #[arg(long, default_value = "all")]
        scope: String,
        /// 有效期秒数（默认 3600，上限 7 天）
        #[arg(long)]
        ttl_secs: Option<u64>,
    },
    /// 列出邀请摘要（不含明文令牌）
    List,
    /// 吊销指定邀请并立即踢下线
    Revoke { invite_id: String },
}

/// `xylitol share` 运行选项。
#[derive(Debug, Clone)]
pub struct ShareOptions {
    pub data_dir: Option<PathBuf>,
    pub action: ShareAction,
}

/// 同步 CLI 入口。
pub fn run(opts: ShareOptions) -> ExitCode {
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("xylitol share: 创建运行时失败: {e}");
            return ExitCode::FAILURE;
        }
    };
    match rt.block_on(run_async(opts)) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("xylitol share: {e}");
            ExitCode::FAILURE
        }
    }
}

/// 可测试的异步执行入口：返回应打印到 stdout 的文本。
pub async fn run_async(opts: ShareOptions) -> Result<String, String> {
    let data_dir = resolve_data_dir(opts.data_dir.as_deref());
    let socket_path = default_socket_path(&data_dir);
    let mut client = UdsClient::connect(&socket_path).await?;
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Create,
        List,
        Revoke,
    }
    let kind = match &opts.action {
        ShareAction::Create { .. } => Kind::Create,
        ShareAction::List => Kind::List,
        ShareAction::Revoke { .. } => Kind::Revoke,
    };
    let request = match opts.action {
        ShareAction::Create {
            label,
            role,
            scope,
            ttl_secs,
        } => HostRequest::CreateInvite {
            label,
            role: parse_role(&role)?,
            scope: parse_scope(&scope)?,
            ttl_secs,
        },
        ShareAction::List => HostRequest::ListInvites,
        ShareAction::Revoke { invite_id } => HostRequest::RevokeInvite { invite_id },
    };
    let frame = client.rpc(request).await?;
    let value = match frame {
        HostFrame::Response {
            ok: true,
            result: Some(value),
            ..
        } => value,
        HostFrame::Response {
            ok: false, error, ..
        } => return Err(error.unwrap_or_else(|| "host rpc failed".into())),
        HostFrame::Response {
            ok: true,
            result: None,
            ..
        } => return Err("host rpc returned empty result".into()),
        other => return Err(format!("unexpected host frame: {other:?}")),
    };
    match kind {
        Kind::Create => {
            let created: CreatedInviteResponse =
                serde_json::from_value(value).map_err(|e| format!("解析创建邀请响应失败: {e}"))?;
            let lock_path = default_lock_path(&data_dir);
            let base = HostLockInfo::read(&lock_path)
                .ok()
                .flatten()
                .map(|info| format!("http://{}", info.http_addr))
                .unwrap_or_else(|| "http://127.0.0.1".into());
            Ok(format!("{base}/#invite={}", created.token))
        }
        Kind::List => {
            let invites: Vec<InviteSummary> =
                serde_json::from_value(value).map_err(|e| format!("解析邀请列表失败: {e}"))?;
            Ok(invites
                .iter()
                .map(format_summary)
                .collect::<Vec<_>>()
                .join("\n"))
        }
        Kind::Revoke => {
            let summary: InviteSummary =
                serde_json::from_value(value).map_err(|e| format!("解析吊销响应失败: {e}"))?;
            Ok(format!("revoked {}", summary.invite_id))
        }
    }
}

fn parse_role(raw: &str) -> Result<PrincipalRole, String> {
    match raw {
        "viewer" => Ok(PrincipalRole::Viewer),
        "participant" => Ok(PrincipalRole::Participant),
        "editor" => Ok(PrincipalRole::Editor),
        "admin" => Err("forbidden: cannot issue an admin invite".into()),
        other => Err(format!(
            "invalid role `{other}`: expected viewer, participant or editor"
        )),
    }
}

fn parse_scope(raw: &str) -> Result<PrincipalScope, String> {
    if raw == "all" {
        return Ok(PrincipalScope::All);
    }
    if let Some(id) = raw.strip_prefix("thread:").filter(|id| !id.is_empty()) {
        return Ok(PrincipalScope::Thread {
            thread_id: id.into(),
        });
    }
    if let Some(id) = raw.strip_prefix("session:").filter(|id| !id.is_empty()) {
        return Ok(PrincipalScope::Session {
            session_id: id.into(),
        });
    }
    Err(format!(
        "invalid scope `{raw}`: expected all, thread:<id> or session:<id>"
    ))
}

fn role_label(role: PrincipalRole) -> &'static str {
    match role {
        PrincipalRole::Viewer => "viewer",
        PrincipalRole::Participant => "participant",
        PrincipalRole::Editor => "editor",
        PrincipalRole::Admin => "admin",
    }
}

fn scope_label(scope: &PrincipalScope) -> String {
    match scope {
        PrincipalScope::All => "all".into(),
        PrincipalScope::Session { session_id } => format!("session:{session_id}"),
        PrincipalScope::Thread { thread_id } => format!("thread:{thread_id}"),
    }
}

fn format_summary(summary: &InviteSummary) -> String {
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}",
        summary.invite_id,
        summary.label,
        role_label(summary.role),
        scope_label(&summary.scope),
        summary.revoked,
        summary.expires_at_ms
    )
}
