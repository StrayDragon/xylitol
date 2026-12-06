use crate::bootstrap::EnvLookup;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(crate) fn isolated_env(root: &Path) -> EnvLookup {
    let pairs: Vec<(&str, PathBuf)> = vec![
        ("HOME", root.to_path_buf()),
        ("XYLITOL_CONFIG_DIR", root.join(".config").join("xylitol")),
        ("XYLITOL_PLUGINS_DIR", root.join("plugins").join("bin")),
        ("XYLITOL_PROJECT_DIR", root.to_path_buf()),
    ];
    let map: HashMap<String, String> = pairs
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string_lossy().into_owned()))
        .collect();
    std::sync::Arc::new(move |k: &str| map.get(k).cloned())
}
