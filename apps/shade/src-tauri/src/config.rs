//! Settings and the device list.
//!
//! Both live in `%APPDATA%\DeskShade\` (`~/.config/DeskShade/` elsewhere):
//! - `settings.json`: written by the settings panel.
//! - `devices.json`: managed from the shade's "+" / edit form or `deskshade-cli add` / `remove`,
//!   and still fine to edit by hand. It starts empty on first run. `DESKSHADE_DEVICES` or
//!   `settings.devices_path` override its location.
//!
//! Passwords are never stored here. See `creds.rs`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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
    /// Fields the user left blank ("name", "os", "icon"). DeskShade fills them in from what
    /// RustDesk learned about the machine, and keeps them updated. A field the user typed is
    /// never in this list, so it's never overwritten.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auto: Vec<String>,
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

/// Load devices, creating an empty list on first run.
pub fn load_devices(s: &Settings) -> Result<Vec<Device>, String> {
    let path = devices_path(s);
    if !path.exists() {
        save_devices(s, &[])?;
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

pub fn save_devices(s: &Settings, devices: &[Device]) -> Result<(), String> {
    let path = devices_path(s);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&DevicesFile { devices: devices.to_vec() }).map_err(|e| e.to_string())?;
    // Write to a temp file, then rename, so a crash can't leave a half-written list.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json + "\n").map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Clean up and check a device before saving it. `others` are the remaining devices
/// (excluding the one being edited), for the duplicate-ID check.
pub fn validate(mut d: Device, others: &[Device]) -> Result<Device, String> {
    d.name = d.name.trim().to_string();
    d.rustdesk_id = d.rustdesk_id.chars().filter(|c| !c.is_whitespace()).collect();
    d.os = d.os.trim().to_lowercase();
    d.icon = d.icon.trim().to_lowercase();
    d.tags = d
        .tags
        .iter()
        .map(|t| t.trim().trim_start_matches('#').to_string())
        .filter(|t| !t.is_empty())
        .collect();
    if d.name.is_empty() {
        return Err("Give the device a name".into());
    }
    if d.rustdesk_id.is_empty() {
        return Err("Enter the device's RustDesk ID".into());
    }
    if !d.rustdesk_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') || d.rustdesk_id.len() > 32 {
        return Err("A RustDesk ID is letters and digits only (usually 9–10 digits)".into());
    }
    if let Some(dup) = others.iter().find(|o| o.rustdesk_id == d.rustdesk_id) {
        return Err(format!("\"{}\" already uses that RustDesk ID", dup.name));
    }
    Ok(d)
}

/// What RustDesk recorded about a machine the first time it connected to it:
/// `%APPDATA%\RustDesk\config\peers\<ID>.toml`, `[info] hostname / platform`.
#[derive(Debug, Default, PartialEq)]
pub struct PeerFacts {
    pub hostname: Option<String>,
    pub platform: Option<String>,
}

pub fn peer_facts(id: &str) -> Option<PeerFacts> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from)?;
    let text = std::fs::read_to_string(appdata.join("RustDesk").join("config").join("peers").join(format!("{id}.toml"))).ok()?;
    parse_peer_facts(&text)
}

fn parse_peer_facts(text: &str) -> Option<PeerFacts> {
    let t: toml::Table = text.parse().ok()?;
    let info = t.get("info")?.as_table()?;
    let get = |k: &str| info.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
    let f = PeerFacts { hostname: get("hostname"), platform: get("platform") };
    (f.hostname.is_some() || f.platform.is_some()).then_some(f)
}

/// RustDesk's platform names → ours.
fn os_from_platform(p: &str) -> &'static str {
    let p = p.to_lowercase();
    if p.contains("windows") {
        "windows"
    } else if p.contains("mac") {
        "macos"
    } else if p.contains("linux") {
        "linux"
    } else {
        ""
    }
}

/// A best guess at the kind of machine from its name.
fn guess_icon(name: &str) -> &'static str {
    let n = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has(&["laptop", "notebook", "book", "thinkpad", "surface", "xps", "zenbook", "latitude"]) {
        "laptop"
    } else if has(&["server", "srv", "nas", "vps", "node", "host", "pi", "proxmox", "unraid"]) {
        "server"
    } else {
        "desktop"
    }
}

/// Fill in the device's auto fields from `facts`. Returns true if anything changed.
pub fn apply_auto(d: &mut Device, facts: Option<&PeerFacts>) -> bool {
    let before = (d.name.clone(), d.os.clone(), d.icon.clone());
    let auto = |f: &str| d.auto.iter().any(|a| a == f);
    let host = facts.and_then(|f| f.hostname.clone());
    if auto("name") {
        d.name = host.clone().unwrap_or_else(|| format!("Device {}", d.rustdesk_id));
    }
    if auto("os") {
        d.os = facts.and_then(|f| f.platform.as_deref()).map(os_from_platform).unwrap_or("").to_string();
    }
    if auto("icon") {
        d.icon = guess_icon(host.as_deref().unwrap_or(&d.name)).to_string();
    }
    (d.name.clone(), d.os.clone(), d.icon.clone()) != before
}

/// Fill in blank fields of every device from what RustDesk knows now (e.g. after a first
/// connection). Saves and returns true if anything changed.
pub fn refresh_auto(s: &Settings) -> Result<bool, String> {
    let mut devices = load_devices(s)?;
    let mut changed = false;
    for d in devices.iter_mut().filter(|d| !d.auto.is_empty()) {
        changed |= apply_auto(d, peer_facts(&d.rustdesk_id).as_ref());
    }
    if changed {
        save_devices(s, &devices)?;
    }
    Ok(changed)
}

/// Add a device, or replace the one whose ID was `original_id`. Returns the saved device.
/// Blank name, system ("os") or type ("icon") are filled in automatically (see `apply_auto`).
pub fn upsert_device(s: &Settings, original_id: Option<&str>, mut d: Device) -> Result<Device, String> {
    d.auto.clear();
    for (field, value) in [("name", &d.name), ("os", &d.os), ("icon", &d.icon)] {
        if value.trim().is_empty() {
            d.auto.push(field.to_string());
        }
    }
    d.rustdesk_id = d.rustdesk_id.chars().filter(|c| !c.is_whitespace()).collect();
    let facts = peer_facts(&d.rustdesk_id);
    apply_auto(&mut d, facts.as_ref());
    let mut devices = load_devices(s)?;
    let pos = original_id.and_then(|id| devices.iter().position(|x| x.rustdesk_id == id));
    if original_id.is_some() && pos.is_none() {
        return Err("That device isn't in the list anymore. Reload and try again".into());
    }
    let others: Vec<Device> =
        devices.iter().enumerate().filter(|(i, _)| Some(*i) != pos).map(|(_, x)| x.clone()).collect();
    let d = validate(d, &others)?;
    match pos {
        Some(i) => devices[i] = d.clone(),
        None => devices.push(d.clone()),
    }
    save_devices(s, &devices)?;
    Ok(d)
}

/// Remove a device by ID. Returns it.
pub fn remove_device(s: &Settings, id: &str) -> Result<Device, String> {
    let mut devices = load_devices(s)?;
    let pos = devices.iter().position(|x| x.rustdesk_id == id).ok_or("That device isn't in the list")?;
    let d = devices.remove(pos);
    save_devices(s, &devices)?;
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_devices_parse() {
        let example = include_str!("../../../../devices.example.json");
        let f: DevicesFile = serde_json::from_str(example).unwrap();
        assert!(f.devices.len() >= 3);
    }

    fn blank(id: &str) -> Device {
        Device { name: String::new(), rustdesk_id: id.into(), os: String::new(), icon: String::new(), tags: vec![], auto: vec![] }
    }

    #[test]
    fn parses_rustdesk_peer_info() {
        let text = "password = []\n\n[options]\nx = 'y'\n\n[info]\nusername = 'me'\nhostname = 'office-laptop'\nplatform = 'Windows'\n";
        let f = parse_peer_facts(text).unwrap();
        assert_eq!(f, PeerFacts { hostname: Some("office-laptop".into()), platform: Some("Windows".into()) });
        assert!(parse_peer_facts("[options]\n").is_none());
    }

    #[test]
    fn auto_fields_fill_from_facts_and_leave_typed_ones_alone() {
        let facts = PeerFacts { hostname: Some("media-server".into()), platform: Some("Linux".into()) };
        let mut d = blank("123");
        d.auto = vec!["name".into(), "os".into(), "icon".into()];
        assert!(apply_auto(&mut d, None));
        assert_eq!((d.name.as_str(), d.os.as_str(), d.icon.as_str()), ("Device 123", "", "desktop"));
        assert!(apply_auto(&mut d, Some(&facts)));
        assert_eq!((d.name.as_str(), d.os.as_str(), d.icon.as_str()), ("media-server", "linux", "server"));
        assert!(!apply_auto(&mut d, Some(&facts))); // stable

        let mut typed = blank("456");
        typed.name = "My PC".into();
        typed.auto = vec!["os".into()];
        apply_auto(&mut typed, Some(&PeerFacts { hostname: Some("x".into()), platform: Some("Mac OS".into()) }));
        assert_eq!((typed.name.as_str(), typed.os.as_str()), ("My PC", "macos"));
    }

    #[test]
    fn validate_cleans_and_rejects() {
        let d = Device {
            name: "  Office PC ".into(),
            rustdesk_id: "123 456 789".into(),
            os: "Windows".into(),
            icon: "Desktop".into(),
            tags: vec![" #work".into(), "".into()],
            auto: vec![],
        };
        let ok = validate(d.clone(), &[]).unwrap();
        assert_eq!((ok.name.as_str(), ok.rustdesk_id.as_str(), ok.os.as_str()), ("Office PC", "123456789", "windows"));
        assert_eq!(ok.tags, vec!["work"]);
        assert!(validate(Device { name: " ".into(), ..d.clone() }, &[]).is_err());
        assert!(validate(Device { rustdesk_id: "12;34".into(), ..d.clone() }, &[]).is_err());
        assert!(validate(d.clone(), &[ok]).is_err()); // duplicate ID
    }

    #[test]
    fn settings_fill_defaults() {
        let s: Settings = serde_json::from_str(r#"{"monitor": 1}"#).unwrap();
        assert_eq!(s.monitor, 1);
        assert_eq!(s.hotkey, "Ctrl+Alt+Space");
        assert_eq!(s.poll_secs, 20);
    }
}
