mod compact;
mod misc;
mod model;
mod session;

use xylitol_tui::Terminal;

use crate::commands::PendingSlash;
use crate::driver::XyDriver;
use crate::host::HostSession;

pub(super) async fn handle_slash<T: Terminal>(
    session: &mut HostSession<T>,
    driver: &mut dyn XyDriver,
    slash: PendingSlash,
) {
    match slash {
        PendingSlash::Exit => misc::exit(session).await,
        PendingSlash::OpenModels => model::open(session, driver).await,
        PendingSlash::SetModel(model_id) => model::set(session, driver, model_id).await,
        PendingSlash::OpenTree => session::open_tree(session).await,
        PendingSlash::ForkAtLeaf => session::fork_at_leaf(session, driver).await,
        PendingSlash::Compact { instructions } => {
            compact::run(session, driver, instructions).await;
        }
        PendingSlash::Export { path } => session::export(session, driver, path).await,
        PendingSlash::Import { path } => session::import(session, path).await,
        PendingSlash::SessionDump
        | PendingSlash::OpenSessionResume
        | PendingSlash::SessionNew
        | PendingSlash::SessionClone => handle_plain_session_slash(session, driver, slash).await,
        PendingSlash::SessionName { name } => session::name(session, driver, name).await,
        PendingSlash::StageName { action } => session::stage_name(session, driver, action).await,
        PendingSlash::Fold { action } => session::fold(session, action),
        PendingSlash::Perf => misc::perf(session),
        PendingSlash::PluginCommand { plugin, args } => {
            misc::plugin_command(session, driver, plugin, args).await
        }
        slash @ (PendingSlash::Reload
        | PendingSlash::Trust { .. }
        | PendingSlash::HistoryCopyLast
        | PendingSlash::Retry
        | PendingSlash::Theme { .. }
        | PendingSlash::OpenMcp { .. }
        | PendingSlash::McpOAuthCancel { .. }
        | PendingSlash::OpenCapabilities
        | PendingSlash::OpenDesigningScenes
        | PendingSlash::Usage(_)) => handle_misc_slash(session, driver, slash).await,
    }
}

async fn handle_misc_slash<T: Terminal>(
    session: &mut HostSession<T>,
    driver: &mut dyn XyDriver,
    slash: PendingSlash,
) {
    match slash {
        PendingSlash::Reload => misc::reload(session).await,
        PendingSlash::Trust { mode } => misc::trust(session, driver, mode).await,
        PendingSlash::HistoryCopyLast => misc::history_copy_last(session, driver).await,
        PendingSlash::Retry => misc::retry(session).await,
        PendingSlash::Theme { arg } => misc::theme(session, arg).await,
        PendingSlash::OpenMcp { panel } => misc::open_mcp(session, driver, panel).await,
        PendingSlash::McpOAuthCancel { flow_id } => {
            misc::cancel_mcp_oauth(session, driver, flow_id).await
        }
        PendingSlash::OpenCapabilities => misc::open_capabilities(session, driver).await,
        PendingSlash::OpenDesigningScenes => misc::open_designing_scenes(session).await,
        PendingSlash::Usage(msg) => misc::usage(session, msg).await,
        _ => unreachable!("misc slash"),
    }
}

async fn handle_plain_session_slash<T: Terminal>(
    session: &mut HostSession<T>,
    driver: &mut dyn XyDriver,
    slash: PendingSlash,
) {
    match slash {
        PendingSlash::SessionDump => session::dump(session, driver).await,
        PendingSlash::OpenSessionResume => session::open_resume(session, driver).await,
        PendingSlash::SessionNew => session::new_session(session, driver).await,
        PendingSlash::SessionClone => session::clone_session(session, driver).await,
        _ => unreachable!("plain session slash"),
    }
}
