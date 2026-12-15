use xylitol_tui::Terminal;

use crate::dispatch::{DispatchOutcome, dispatch};
use crate::driver::XyDriver;
use crate::host::HostSession;
use xylitol_protocol::Command;

use super::super::helpers::note_driver_err;

pub(super) async fn apply<T: Terminal>(
    session: &mut HostSession<T>,
    driver: &mut dyn XyDriver,
    id: String,
    enabled: bool,
) {
    log::info!(
        target: "xylitol::tui",
        "SetCapability from capabilities slot id={id} enabled={enabled}"
    );
    match dispatch(driver, Command::SetCapability { id, enabled }).await {
        Ok(DispatchOutcome::Capabilities(snap)) => {
            session.apply_capabilities_snapshot(&snap);
            session.sync_fixed_zone(driver);
        }
        Ok(other) => note_driver_err(
            session,
            "tui.set_capability",
            &super::super::helpers::outcome_error("tui.set_capability", &other),
            format!("/capabilities failed: unexpected outcome {other:?}"),
        ),
        Err(e) => note_driver_err(
            session,
            "tui.set_capability",
            &e,
            format!("/capabilities failed: {e}"),
        ),
    }
    let _ = session.render_now();
}

pub(super) async fn clear<T: Terminal>(session: &mut HostSession<T>, driver: &mut dyn XyDriver) {
    log::info!(
        target: "xylitol::tui",
        "ClearCapabilities from capabilities slot"
    );
    match dispatch(driver, Command::ClearCapabilities {}).await {
        Ok(DispatchOutcome::Capabilities(snap)) => {
            session.apply_capabilities_snapshot(&snap);
            session.sync_fixed_zone(driver);
        }
        Ok(other) => note_driver_err(
            session,
            "tui.clear_capabilities",
            &super::super::helpers::outcome_error("tui.clear_capabilities", &other),
            format!("/capabilities clear failed: unexpected outcome {other:?}"),
        ),
        Err(e) => note_driver_err(
            session,
            "tui.clear_capabilities",
            &e,
            format!("/capabilities clear failed: {e}"),
        ),
    }
    let _ = session.render_now();
}
