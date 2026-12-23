//! `xylitol serve` 守护进程：装配 `HostRuntime`，绑定 UDS + 回环 HTTP/WS 并写 `0600` 锁文件。

use crate::client::{build_host_config, default_lock_path, default_socket_path, resolve_data_dir};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
#[cfg(unix)]
use xylitol_host::UdsServer;
use xylitol_host::{HostConfig, HostDispatcher, HostLockInfo, HostRuntime, LoopbackHttpServer};

/// `xylitol serve` 启动选项。
#[derive(Debug, Clone)]
pub struct ServeOptions {
    pub data_dir: Option<PathBuf>,
    pub socket_path: Option<PathBuf>,
    pub port: u16,
    pub config_path: Option<PathBuf>,
    pub model: Option<String>,
    pub web_dir: Option<PathBuf>,
}

/// 运行中的守护进程服务栈句柄（测试与 CLI 共用）。
pub struct RunningHostStack {
    pub runtime: Arc<HostRuntime>,
    pub dispatcher: HostDispatcher,
    #[cfg(unix)]
    pub uds: UdsServer,
    pub http: LoopbackHttpServer,
    pub lock_path: PathBuf,
    pub lock_info: HostLockInfo,
}

impl RunningHostStack {
    /// 启动完整守护进程服务栈并原子写入 `0600` 锁文件。
    pub async fn start(
        host_config: HostConfig,
        socket_path: PathBuf,
        lock_path: PathBuf,
        port: u16,
        web_dir: Option<PathBuf>,
    ) -> Result<Self, String> {
        let runtime = Arc::new(
            HostRuntime::boot(host_config)
                .await
                .map_err(|e| format!("启动 HostRuntime 失败: {e}"))?,
        );
        let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
        let token = format!("xtok_{}", Uuid::now_v7());

        #[cfg(unix)]
        let uds = UdsServer::bind(&socket_path, dispatcher.clone())
            .await
            .map_err(|e| format!("绑定 UDS 失败: {e}"))?;

        let http =
            LoopbackHttpServer::bind_with_web_dir(port, token.clone(), dispatcher.clone(), web_dir)
                .await
                .map_err(|e| format!("绑定回环 HTTP/WS 失败: {e}"))?;

        let lock_info = HostLockInfo {
            pid: std::process::id(),
            uds_path: socket_path,
            http_addr: http.addr(),
            token,
        };
        lock_info
            .write_atomic(&lock_path)
            .map_err(|e| format!("写入锁文件失败: {e}"))?;

        Ok(Self {
            runtime,
            dispatcher,
            #[cfg(unix)]
            uds,
            http,
            lock_path,
            lock_info,
        })
    }

    /// 优雅关闭传输层、清理锁文件并释放 `rutis` 纤维树。
    pub async fn shutdown(self) -> Result<(), String> {
        self.http.shutdown();
        #[cfg(unix)]
        self.uds.shutdown();
        HostLockInfo::remove_if_owned(&self.lock_path, self.lock_info.pid);
        self.runtime
            .shutdown()
            .await
            .map_err(|e| format!("关闭 HostRuntime 失败: {e}"))
    }
}

/// CLI `xylitol serve` 同步入口。
pub fn run(opts: ServeOptions) -> ExitCode {
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("xylitol serve: 创建运行时失败: {e}");
            return ExitCode::FAILURE;
        }
    };

    rt.block_on(async move {
        let cancel = CancellationToken::new();
        let sig_cancel = cancel.clone();
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            sig_cancel.cancel();
        });
        match run_with_cancel(opts, cancel).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("xylitol serve: {e}");
                ExitCode::FAILURE
            }
        }
    })
}

/// 可注入取消令牌的守护进程运行循环。
pub async fn run_with_cancel(opts: ServeOptions, cancel: CancellationToken) -> Result<(), String> {
    let data_dir = resolve_data_dir(opts.data_dir.as_deref());
    let socket_path = opts
        .socket_path
        .unwrap_or_else(|| default_socket_path(&data_dir));
    let lock_path = default_lock_path(&data_dir);
    let host_cfg = build_host_config(
        &data_dir,
        opts.config_path.as_deref(),
        opts.model.as_deref(),
    )?;

    let stack =
        RunningHostStack::start(host_cfg, socket_path, lock_path, opts.port, opts.web_dir).await?;
    eprintln!(
        "xylitol serve 就绪: uds={} http=http://{}",
        stack.lock_info.uds_path.display(),
        stack.lock_info.http_addr
    );

    cancel.cancelled().await;
    stack.shutdown().await
}
