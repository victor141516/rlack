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
    pub agents: Agents,
    /// The devices huddles use.
    pub huddles: crate::call::sound::Devices,
}

/// AI agents' access to the open workspaces (the MCP server).
#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Agents {
    pub enabled: bool,
    /// On this computer alone; clients are set up with it, so it stays.
    pub port: u16,
    /// What clients must carry; made when first enabled.
    pub token: String,
}

impl Default for Agents {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 47525,
            token: String::new(),
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_stay_out_until_enabled_and_keep_their_token() {
        let mut settings: Settings = serde_json::from_str(r#"{"system_title_bar": true}"#).unwrap();
        assert!(settings.system_title_bar && !settings.agents.enabled);
        settings.agents.enabled = true;
        settings.agents.token = "abc".to_owned();
        let saved: Settings = serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert!(saved.agents.enabled);
        assert_eq!((saved.agents.port, saved.agents.token.as_str()), (47525, "abc"));
    }
}
