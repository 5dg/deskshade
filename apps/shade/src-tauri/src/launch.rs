//! Open a session with stock RustDesk, using the command tested by hand with RustDesk 1.5.3:
//!
//! ```text
//! RustDesk.exe --connect <ID> [--password <PW>]
//! ```
//!
//! If RustDesk is already running, the new process hands off to it (WM_COPYDATA) and exits.
//!
//! When a custom ID server is set, we pass a `rustdesk://connect/<ID>@<host>?key=..&password=..` URI
//! instead. That form is in the source (`common.dart` urlLinkToCmdArgs, `client.rs:2921-2948`) but
//! has not been tested by hand yet. We build the URI ourselves because the `--connect` path breaks
//! when an `ID@host?key=` ID is combined with `--password` (`core_main.rs` joins them with a second `?`).
//!
//! Known limitation: the password appears on the RustDesk process command line. The Phase 3
//! control interface removes it.

use crate::config::Settings;
use std::path::PathBuf;
use std::process::Command;

/// The RustDesk to use, in order of preference:
/// 1. the path set in Settings;
/// 2. an installed RustDesk (`%ProgramFiles%\RustDesk\RustDesk.exe`);
/// 3. DeskShade's own portable copy (see rustdesk_get.rs).
pub fn find_rustdesk(s: &Settings) -> Option<PathBuf> {
    if !s.rustdesk_path.trim().is_empty() {
        let p = PathBuf::from(s.rustdesk_path.trim());
        return p.exists().then_some(p);
    }
    #[cfg(windows)]
    {
        let pf = std::env::var_os("ProgramFiles").unwrap_or_else(|| "C:\\Program Files".into());
        let installed = PathBuf::from(pf).join("RustDesk").join("RustDesk.exe");
        // DESKSHADE_IGNORE_INSTALLED=1 behaves like a PC without RustDesk (for testing).
        if installed.exists() && std::env::var_os("DESKSHADE_IGNORE_INSTALLED").is_none() {
            return Some(installed);
        }
        let managed = crate::rustdesk_get::managed_exe();
        managed.exists().then_some(managed)
    }
    #[cfg(not(windows))]
    {
        Some(PathBuf::from("rustdesk"))
    }
}

/// Open RustDesk's own window, e.g. to sign in (RustDesk's public server requires it).
pub fn open_rustdesk(s: &Settings) -> Result<(), String> {
    let exe = find_rustdesk(s).ok_or("RustDesk isn't set up yet")?;
    Command::new(&exe).spawn().map(|_| ()).map_err(|e| format!("failed to start {}: {e}", exe.display()))
}

fn pct(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The argument vector for RustDesk (without the exe).
pub fn connect_args(s: &Settings, id: &str, password: Option<&str>) -> Vec<String> {
    let server = s.id_server.trim();
    if server.is_empty() {
        let mut a = vec!["--connect".to_string(), id.to_string()];
        if let Some(pw) = password {
            a.push("--password".into());
            a.push(pw.to_string());
        }
        return a;
    }
    let mut q = Vec::new();
    if !s.key.trim().is_empty() {
        q.push(format!("key={}", pct(s.key.trim())));
    }
    if let Some(pw) = password {
        q.push(format!("password={}", pct(pw)));
    }
    let query = if q.is_empty() { String::new() } else { format!("?{}", q.join("&")) };
    vec![format!("rustdesk://connect/{id}@{server}{query}")]
}

pub fn connect(s: &Settings, id: &str, password: Option<&str>) -> Result<(), String> {
    let exe = find_rustdesk(s).ok_or("RustDesk isn't set up yet: click \"Get RustDesk\"")?;
    Command::new(&exe)
        .args(connect_args(s, id, password))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to start {}: {e}", exe.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_server_uses_connect_flag() {
        let s = Settings::default();
        assert_eq!(connect_args(&s, "123", Some("p w")), ["--connect", "123", "--password", "p w"]);
        assert_eq!(connect_args(&s, "123", None), ["--connect", "123"]);
    }

    #[test]
    fn custom_server_uses_uri() {
        let s = Settings { id_server: "rd.example.org".into(), key: "AbC+/=".into(), ..Default::default() };
        assert_eq!(
            connect_args(&s, "123", Some("a&b")),
            ["rustdesk://connect/123@rd.example.org?key=AbC%2B%2F%3D&password=a%26b"]
        );
    }
}
