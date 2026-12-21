//! rlack's own preferences, in `settings.json` beside the workspaces.

use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The desktop's own window frame instead of rlack's top bar holding
    /// the window's buttons (Windows and Linux).
    pub system_title_bar: bool,
    /// The release "Skip this version" chose not to be offered again.
    pub skipped_version: Option<String>,
}

fn path() -> std::path::PathBuf {
    crate::auth::config_dir().join("settings.json")
}

/// The saved settings, or the defaults when there are none yet.
pub fn load() -> Settings {
    std::fs::read(path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save(settings: &Settings) -> anyhow::Result<()> {
    let path = path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_vec_pretty(settings)?)?;
    Ok(())
}
