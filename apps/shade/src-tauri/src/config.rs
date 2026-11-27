//! Settings and the device list.
//!
//! Both live in `%APPDATA%\DeskShade\` (`~/.config/DeskShade/` elsewhere):
//! - `settings.json`: written by the settings panel.
//! - `devices.json`: edited by hand. It is created from the repo's `devices.example.json`
//!   on first run. `DESKSHADE_DEVICES` or `settings.devices_path` override its location.
//!
//! Passwords are never stored here. See `creds.rs`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const EXAMPLE_DEVICES: &str = include_str!("../../../../devices.example.json");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    pub rustdesk_id: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DevicesFile {
    devices: Vec<Device>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Global shortcut that toggles the shade, in tauri-plugin-global-shortcut syntax.
    pub hotkey: String,
    /// Index into the monitor list; 0 = primary.
    pub monitor: usize,
    /// ID/rendezvous server, `host` or `host:port`. Empty = RustDesk public server.
    pub id_server: String,
    /// Relay server. Empty = default. Stored for Phase 3/5; stock RustDesk takes it from its own config.
    pub relay_server: String,
    /// Server public key. Empty = public server key.
    pub key: String,
    /// Path to RustDesk.exe. Empty = default install location.
    pub rustdesk_path: String,
    /// Override for the devices file location.
    pub devices_path: String,
    /// Seconds between online-status polls.
    pub poll_secs: u64,
    /// Don't show RustDesk IDs in the UI, for screenshots and screen sharing.
    pub hide_ids: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "Ctrl+Alt+Space".into(),
            monitor: 0,
            id_server: String::new(),
            relay_server: String::new(),
            key: String::new(),
            rustdesk_path: String::new(),
            devices_path: String::new(),
            poll_secs: 20,
            hide_ids: false,
        }
    }
}

pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("DeskShade")
}

fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn load_settings() -> Settings {
    std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_settings(s: &Settings) -> Result<(), String> {
    std::fs::create_dir_all(config_dir()).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(settings_path(), json).map_err(|e| e.to_string())
}

pub fn devices_path(s: &Settings) -> PathBuf {
    if let Some(p) = std::env::var_os("DESKSHADE_DEVICES") {
        return PathBuf::from(p);
    }
    if !s.devices_path.trim().is_empty() {
        return PathBuf::from(s.devices_path.trim());
    }
    config_dir().join("devices.json")
}

/// Load devices, creating the file from the example on first run.
pub fn load_devices(s: &Settings) -> Result<Vec<Device>, String> {
    let path = devices_path(s);
    if !path.exists() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, EXAMPLE_DEVICES).map_err(|e| e.to_string())?;
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let parsed: DevicesFile =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(parsed
        .devices
        .into_iter()
        .map(|mut d| {
            d.rustdesk_id = d.rustdesk_id.chars().filter(|c| !c.is_whitespace()).collect();
            d
        })
        .filter(|d| !d.rustdesk_id.is_empty())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_devices_parse() {
        let f: DevicesFile = serde_json::from_str(EXAMPLE_DEVICES).unwrap();
        assert!(f.devices.len() >= 3);
    }

    #[test]
    fn settings_fill_defaults() {
        let s: Settings = serde_json::from_str(r#"{"monitor": 1}"#).unwrap();
        assert_eq!(s.monitor, 1);
        assert_eq!(s.hotkey, "Ctrl+Alt+Space");
        assert_eq!(s.poll_secs, 20);
    }
}
