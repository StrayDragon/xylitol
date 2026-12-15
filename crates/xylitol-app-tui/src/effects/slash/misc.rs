use xylitol_tui::Terminal;

use crate::bridge::UiEntry;
use crate::driver::{XyDriver, XyDriverError};
use crate::host::HostSession;

use super::super::helpers::note_driver_err;

pub(super) fn perf<T: Terminal>(session: &mut HostSession<T>) {
    let snap = session.last_render_perf();
    let text = if snap == xylitol_tui::RenderPerfSnap::default() {
        "perf: no render snapshot yet".to_string()
    } else {
        format!(
            "perf: render {:.1}ms · lines {} · paint {} · ao_reprojected {} · ao_shift {}",
            snap.do_render_us as f64 / 1000.0,
            snap.component_lines,
            snap.paint_lines,
            if snap.ao_reprojected { "yes" } else { "no" },
            if snap.ao_vertical_shifted {
                "yes"
            } else {
                "no"
            },
        )
    };
    session.push_scroll_notice(text);
    let _ = session.render_now();
}

pub(super) async fn plugin_command<T: Terminal>(
    session: &mut HostSession<T>,
    driver: &mut dyn XyDriver,
    plugin: String,
    args: String,
) {
    let name = format!("plugin:{plugin}");
    match crate::dispatch::dispatch(
        driver,
        xylitol_protocol::Command::PluginCommand {
            plugin: plugin.clone(),
            args,
        },
    )
    .await
    {
        Ok(crate::dispatch::DispatchOutcome::PluginCommandOutput { text, .. }) => {
            session.push_scroll_notice(text);
        }
        Ok(_) => session.push_scroll_notice(format!("{name} returned no output")),
        Err(e) => {
            e.log_failure("tui.plugin_command");
            session.push_scroll_notice(format!("{name} failed: {e}"));
        }
    }
    let _ = session.render_now();
}

pub(super) async fn exit<T: Terminal>(session: &mut HostSession<T>) {
    session.request_quit();
}

pub(super) async fn reload<T: Terminal>(session: &mut HostSession<T>) {
    if session.run_active() || session.bash_active() {
        session.push_scroll_notice("agent busy — /reload refused");
    } else if session.reload_active() {
        session.push_toast_notice(crate::commands::RELOADING_WAIT_NOTICE);
    } else {
        session.arm_reload();
    }
    let _ = session.render_now();
}

pub(super) async fn trust<T: Terminal>(
    session: &mut HostSession<T>,
    driver: &mut dyn XyDriver,
    mode: crate::driver::ProjectTrustMode,
) {
    if session.is_busy() {
        session.push_scroll_notice("agent busy — /trust refused");
    } else {
        match driver.persist_project_trust(mode).await {
            Ok(report) => session.push_scroll_notice(report.message),
            Err(e) => {
                e.log_failure("tui.persist_project_trust");
                session.push_scroll_notice(format!("/trust failed: {e}"));
            }
        }
    }
    let _ = session.render_now();
}

pub(super) async fn history_copy_last<T: Terminal>(
    session: &mut HostSession<T>,
    driver: &mut dyn XyDriver,
) {
    match last_assistant_text(&session.ui_model().entries) {
        None => session.push_scroll_notice("no assistant message to copy"),
        Some(text) => {
            let text = text.to_string();
            match driver.copy_text_to_clipboard(&text).await {
                Ok(outcome) => {
                    if let Some(seq) = outcome.pending_osc52.as_deref() {
                        session.emit_clipboard_osc52(seq);
                    }
                    session.arm_copy_last_msg_notice();
                }
                Err(e) => note_driver_err(
                    session,
                    "tui.copy_text_to_clipboard",
                    &e,
                    format!("/history-copy-last failed: {e}"),
                ),
            }
        }
    }
    let _ = session.render_now();
}

pub(super) async fn retry<T: Terminal>(session: &mut HostSession<T>) {
    match last_user_prompt(&session.ui_model().entries) {
        None => session.push_scroll_notice("no previous prompt to retry"),
        Some(prompt) => {
            let prompt = prompt.to_string();
            let attachments = session
                .last_submit_attachments_for(&prompt)
                .cloned()
                .unwrap_or_default();
            if session.set_submit_with_attachments(prompt, attachments) {
                session.push_scroll_notice("retrying last prompt");
            } else {
                session.push_scroll_notice("another prompt is already queued");
            }
        }
    }
    let _ = session.render_now();
}

pub(super) async fn theme<T: Terminal>(session: &mut HostSession<T>, arg: Option<String>) {
    match arg.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => session.mount_themes_picker(),
        Some(name) => {
            let resolved = resolve_theme_arg(session, name);
            match resolved {
                Ok(theme_name) => match session.reload_themes(&theme_name) {
                    Ok(()) => {}
                    Err(e) => note_driver_err(
                        session,
                        "tui.reload_themes.slash",
                        &e,
                        format!("/theme failed: {e}"),
                    ),
                },
                Err(e) => note_driver_err(session, "tui.resolve_theme_arg", &e, e.to_string()),
            }
        }
    }
    let _ = session.render_now();
}

pub(super) async fn cancel_mcp_oauth<T: Terminal>(
    session: &mut HostSession<T>,
    driver: &mut dyn XyDriver,
    flow_id: String,
) {
    match driver.mcp_oauth_cancel(&flow_id).await {
        Ok(()) => session.push_scroll_notice(format!("MCP OAuth flow {flow_id} cancelled")),
        Err(e) => {
            e.log_failure("tui.mcp_oauth_cancel");
            session.push_scroll_notice(format!("mcp oauth cancel failed: {flow_id}: {e}"));
        }
    }
    let _ = session.render_now();
}

pub(super) async fn open_mcp<T: Terminal>(
    session: &mut HostSession<T>,
    driver: &mut dyn XyDriver,
    panel: crate::commands::McpPanel,
) {
    use crate::commands::McpPanel;
    match panel {
        McpPanel::Servers => {
            if session.mcp_cache_usable_for_open() {
                session.mount_mcp_from_cache();
            } else {
                let snap = driver.loaded_resources_snapshot().await;
                session.refresh_loaded_resources_from_snap(snap.clone());
                session.mount_mcp_panel(&snap);
            }
        }
        McpPanel::Prompts | McpPanel::Resources => {
            driver.request_mcp_catalog();
            session.apply_ready_mcp_catalog(driver.mcp_catalog_state());
            match driver.mcp_catalog_state() {
                crate::driver::McpCatalogState::Ready(catalog) => match panel {
                    McpPanel::Prompts => session.mount_mcp_prompt_picker(catalog.prompts),
                    McpPanel::Resources => session.mount_mcp_resource_picker(catalog.resources),
                    McpPanel::Servers => {}
                },
                crate::driver::McpCatalogState::Failed(reason) => {
                    session.push_scroll_notice(format!("/mcp failed: {reason}"));
                }
                _ => {
                    session.push_scroll_notice("mcp catalog loading… reopen /mcp once it settles");
                }
            }
        }
    }
    let _ = session.render_now();
}

pub(super) async fn open_capabilities<T: Terminal>(
    session: &mut HostSession<T>,
    driver: &mut dyn XyDriver,
) {
    let snap = driver.capability_snapshot();
    session.mount_capabilities_panel(&snap);
    session.sync_fixed_zone(driver);
    let _ = session.render_now();
}

pub(super) async fn usage<T: Terminal>(session: &mut HostSession<T>, msg: &'static str) {
    session.push_scroll_notice(msg.to_string());
    let _ = session.render_now();
}

pub(super) async fn open_designing_scenes<T: Terminal>(session: &mut HostSession<T>) {
    session.open_designing_scene_slot();
    let _ = session.render_now();
}

fn last_assistant_text(entries: &[UiEntry]) -> Option<&str> {
    entries.iter().rev().find_map(|e| match e {
        UiEntry::Assistant { text } | UiEntry::TruncatedAssistant { text }
            if !text.trim().is_empty() =>
        {
            Some(text.as_str())
        }
        _ => None,
    })
}

fn last_user_prompt(entries: &[UiEntry]) -> Option<&str> {
    entries.iter().rev().find_map(|e| match e {
        UiEntry::User { text } if !text.trim().is_empty() => Some(text.as_str()),
        _ => None,
    })
}

fn resolve_theme_arg<T: Terminal>(
    session: &HostSession<T>,
    arg: &str,
) -> Result<String, XyDriverError> {
    match arg.to_ascii_lowercase().as_str() {
        "dark" | "light" => Ok(arg.to_ascii_lowercase()),
        "toggle" | "cycle" => {
            let current = session.theme_preference().unwrap_or("dark");
            let next = if current.eq_ignore_ascii_case("light") {
                "dark"
            } else {
                "light"
            };
            Ok(next.to_string())
        }
        _ => Err(XyDriverError::invalid_input(format!(
            "unknown theme `{arg}` (usage: /theme [dark|light|toggle])"
        ))),
    }
}
