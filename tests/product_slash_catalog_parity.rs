use std::collections::BTreeMap;

use xylitol_app_tui::product_commands as tui;
use xylitol_kernel::product_commands as kernel;

const TUI_ONLY: &[&str] = &["stage-name", "fold", "perf", "capabilities", "retry"];

#[test]
fn kernel_catalog_is_tui_catalog_without_tui_only_commands() {
    let tui = tui::product_slash_commands();
    let kernel = kernel::product_slash_commands();
    let tui_map: BTreeMap<_, _> = tui.iter().map(|command| (command.name, command)).collect();
    let kernel_map: BTreeMap<_, _> = kernel
        .iter()
        .map(|command| (command.name, command))
        .collect();

    assert_eq!(tui_map.len(), tui.len(), "TUI catalog has duplicate names");
    assert_eq!(
        kernel_map.len(),
        kernel.len(),
        "kernel catalog has duplicate names"
    );
    assert_eq!(
        kernel.len(),
        tui.len() - TUI_ONLY.len(),
        "kernel catalog must be the TUI catalog minus TUI-only commands"
    );

    for name in TUI_ONLY {
        assert!(
            tui_map.contains_key(name),
            "TUI-only command {name} missing"
        );
        assert!(
            !kernel_map.contains_key(name),
            "kernel must not advertise TUI-only command {name}"
        );
    }

    for (name, kernel_command) in &kernel_map {
        let tui_command = tui_map
            .get(name)
            .unwrap_or_else(|| panic!("kernel command {name} missing from TUI catalog"));
        assert_eq!(
            kernel_command.description, tui_command.description,
            "{name} description drift"
        );
        assert_eq!(
            kernel_command.argument_hint, tui_command.argument_hint,
            "{name} hint drift"
        );
    }
}
