//! `xylitol share create|list|revoke` 经 UDS 走通邀请生命周期的集成测试。

use tempfile::TempDir;
use xylitol_cli::client::{
    HostConfigInputs, build_host_config_injected, default_lock_path, default_socket_path,
};
use xylitol_cli::serve::RunningHostStack;
use xylitol_cli::share::{ShareAction, ShareOptions, run_async};
use xylitol_host::{HostConfig, PrincipalRole};

fn share_data_dir(dir: &TempDir) -> std::path::PathBuf {
    dir.path().join("data")
}

fn isolated_host_config(dir: &TempDir) -> HostConfig {
    let data_dir = share_data_dir(dir);
    let project = dir.path().join("project");
    let cwd = dir.path().join("cwd");
    build_host_config_injected(
        HostConfigInputs {
            data_dir: &data_dir,
            project_root: &project,
            explicit_config: None,
            env_config: None,
            model_override: None,
            cwd: &cwd,
            xdg_config_home: None,
            home: None,
        },
        |_| None,
    )
    .expect("isolated host config")
}

#[tokio::test]
async fn share_cli_create_list_revoke_roundtrip() {
    let dir = TempDir::new().unwrap();
    let data_dir = share_data_dir(&dir);
    let host_cfg = isolated_host_config(&dir);
    let sock = default_socket_path(&data_dir);
    let lock = default_lock_path(&data_dir);
    let stack = RunningHostStack::start(host_cfg, sock, lock, 0, None)
        .await
        .expect("start stack");

    let url = run_async(ShareOptions {
        data_dir: Some(data_dir.clone()),
        action: ShareAction::Create {
            label: "alice".into(),
            role: "viewer".into(),
            scope: "all".into(),
            ttl_secs: Some(120),
        },
    })
    .await
    .expect("create invite");
    let expected_prefix = format!("http://{}/#invite=xinv_", stack.lock_info.http_addr);
    assert!(
        url.starts_with(&expected_prefix),
        "expected invite url prefix {expected_prefix}, got {url}"
    );
    let token = url.rsplit("#invite=").next().unwrap();
    assert_eq!(token.len(), "xinv_".len() + 64);
    let principal = stack
        .runtime
        .invites()
        .authenticate(token)
        .expect("invite token authenticates");
    assert_eq!(principal.role, PrincipalRole::Viewer);

    let listed = run_async(ShareOptions {
        data_dir: Some(data_dir.clone()),
        action: ShareAction::List,
    })
    .await
    .expect("list invites");
    assert!(listed.contains("alice"));
    assert!(listed.contains("viewer"));
    assert!(!listed.contains("xinv_"));
    let invite_id = listed
        .lines()
        .next()
        .expect("one invite line")
        .split('\t')
        .next()
        .expect("invite id column")
        .to_owned();

    let revoked = run_async(ShareOptions {
        data_dir: Some(data_dir.clone()),
        action: ShareAction::Revoke {
            invite_id: invite_id.clone(),
        },
    })
    .await
    .expect("revoke invite");
    assert_eq!(revoked, format!("revoked {invite_id}"));
    assert!(
        stack.runtime.invites().authenticate(token).is_none(),
        "revoked token must be rejected"
    );
    let listed_after = run_async(ShareOptions {
        data_dir: Some(data_dir.clone()),
        action: ShareAction::List,
    })
    .await
    .expect("list invites after revoke");
    assert!(listed_after.contains("true"));

    stack.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn share_cli_rejects_admin_and_invalid_scope() {
    let dir = TempDir::new().unwrap();
    let data_dir = share_data_dir(&dir);
    let host_cfg = isolated_host_config(&dir);
    let sock = default_socket_path(&data_dir);
    let lock = default_lock_path(&data_dir);
    let stack = RunningHostStack::start(host_cfg, sock, lock, 0, None)
        .await
        .expect("start stack");

    let admin_err = run_async(ShareOptions {
        data_dir: Some(data_dir.clone()),
        action: ShareAction::Create {
            label: "root".into(),
            role: "admin".into(),
            scope: "all".into(),
            ttl_secs: None,
        },
    })
    .await
    .expect_err("admin invite must be rejected");
    assert!(admin_err.starts_with("forbidden:"), "{admin_err}");

    let scope_err = run_async(ShareOptions {
        data_dir: Some(data_dir.clone()),
        action: ShareAction::Create {
            label: "scoped".into(),
            role: "participant".into(),
            scope: "bogus".into(),
            ttl_secs: None,
        },
    })
    .await
    .expect_err("invalid scope must be rejected");
    assert!(scope_err.starts_with("invalid"), "{scope_err}");

    let scoped = run_async(ShareOptions {
        data_dir: Some(data_dir.clone()),
        action: ShareAction::Create {
            label: "scoped".into(),
            role: "participant".into(),
            scope: "thread:th_1".into(),
            ttl_secs: Some(60),
        },
    })
    .await
    .expect("thread scoped invite");
    assert!(scoped.contains("#invite=xinv_"));
    let token = scoped.rsplit("#invite=").next().unwrap();
    let principal = stack
        .runtime
        .invites()
        .authenticate(token)
        .expect("scoped token");
    assert!(
        matches!(principal.scope, xylitol_host::PrincipalScope::Thread { ref thread_id } if thread_id.as_str() == "th_1")
    );

    stack.shutdown().await.expect("shutdown");
}
