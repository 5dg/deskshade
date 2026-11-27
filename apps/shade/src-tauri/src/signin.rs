//! Sign in to RustDesk from DeskShade, without opening RustDesk's own window.
//!
//! RustDesk's public server refuses connections from clients that aren't signed in. RustDesk's
//! client signs in with an OIDC device flow (vendor/rustdesk `src/hbbs_http/account.rs`), and we
//! run the same flow:
//!
//! 1. `POST {api}/api/oidc/auth` with `{op, id, uuid, deviceInfo}` returns `{code, url}`.
//!    `op` is the provider (`google`, `github`, `microsoft`), `id` is this PC's RustDesk ID, and
//!    `uuid` is base64(MachineGuid), the same as RustDesk's `get_uuid()`.
//! 2. We open `url` in the user's browser. They sign in with the provider there.
//! 3. We poll `GET {api}/api/oidc/auth-query?code&id&uuid` until it returns an `access_token`.
//!    Until then it answers "No authed oidc is found".
//! 4. We save the token as RustDesk itself would: `access_token` and `user_info` under
//!    `[options]` in `%APPDATA%\RustDesk\config\RustDesk_local.toml`.
//!
//! RustDesk reads that file only when it starts, and rewrites it from memory while running. So
//! RustDesk's own processes are stopped *before* the token is written, and only when no session
//! windows are open (otherwise the user is asked first). The next connect starts RustDesk fresh,
//! already signed in.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const UA: &str = concat!("DeskShade/", env!("CARGO_PKG_VERSION"));
const PUBLIC_API: &str = "https://admin.rustdesk.com";
const POLL_EVERY: Duration = Duration::from_secs(1);
const POLL_FOR: Duration = Duration::from_secs(180);

#[derive(Clone, Debug, Serialize)]
pub struct Account {
    pub signed_in: bool,
    pub name: Option<String>,
}

#[derive(Deserialize)]
struct CodeUrl {
    code: String,
    url: String,
}

#[derive(Deserialize)]
struct User {
    #[serde(default)]
    name: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    avatar: Option<String>,
    #[serde(default)]
    status: Option<i64>,
}

#[derive(Deserialize)]
struct AuthBody {
    access_token: String,
    #[serde(rename = "type")]
    kind: String,
    user: User,
}

/// RustDesk's API (account) server: the public one, or `http://<id-server host>:<port - 2>`,
/// which is 21114 by default, as in RustDesk's `get_api_server_` (`src/common.rs`).
pub fn api_server(id_server: &str) -> String {
    let s = id_server.trim();
    if s.is_empty() {
        return PUBLIC_API.into();
    }
    match s.rsplit_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => {
            format!("http://{host}:{}", port.parse::<u16>().unwrap().saturating_sub(2))
        }
        _ => format!("http://{s}:21114"),
    }
}

fn local_toml() -> PathBuf {
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    appdata.join("RustDesk").join("config").join("RustDesk_local.toml")
}

fn read_local() -> toml::Table {
    std::fs::read_to_string(local_toml())
        .ok()
        .and_then(|s| s.parse::<toml::Table>().ok())
        .unwrap_or_default()
}

fn option(t: &toml::Table, key: &str) -> Option<String> {
    t.get("options")?.as_table()?.get(key)?.as_str().map(str::to_owned).filter(|s| !s.is_empty())
}

/// Whether RustDesk on this PC is signed in, and as whom.
pub fn account() -> Account {
    let t = read_local();
    let signed_in = option(&t, "access_token").is_some();
    let name = option(&t, "user_info").and_then(|j| {
        let v: serde_json::Value = serde_json::from_str(&j).ok()?;
        v.get("display_name")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| v.get("name").and_then(|x| x.as_str()))
            .map(str::to_owned)
    });
    Account { signed_in, name: if signed_in { name } else { None } }
}

/// Set (or with `None`, remove) the sign-in in RustDesk_local.toml, keeping everything else.
fn write_token(token: Option<(&str, &str)>) -> Result<(), String> {
    let path = local_toml();
    let mut t = read_local();
    let opts = t
        .entry("options")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .ok_or("RustDesk_local.toml has an unexpected [options] entry")?;
    match token {
        Some((access, user_info)) => {
            opts.insert("access_token".into(), toml::Value::String(access.into()));
            opts.insert("user_info".into(), toml::Value::String(user_info.into()));
        }
        None => {
            opts.remove("access_token");
            opts.remove("user_info");
        }
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = toml::to_string(&t).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("couldn't save the sign-in: {e}"))
}

/// This PC's RustDesk ID, read from RustDesk itself (`--get-id` prints it).
fn rustdesk_id(exe: &std::path::Path) -> Result<String, String> {
    // DeskShade's portable copy is a self-extracting packer that drops stdout, so ask the
    // unpacked exe directly when it's there.
    let mut candidates = vec![exe.to_path_buf()];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.insert(0, PathBuf::from(local).join("rustdesk").join("rustdesk.exe"));
    }
    for c in candidates.into_iter().filter(|c| c.exists()) {
        let mut cmd = std::process::Command::new(&c);
        cmd.arg("--get-id");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        if let Ok(out) = cmd.output() {
            let id: String = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !id.is_empty() && id.chars().all(|ch| ch.is_ascii_alphanumeric()) {
                return Ok(id);
            }
        }
    }
    Err("couldn't read this PC's RustDesk ID. Open RustDesk once, then try again".into())
}

/// base64(MachineGuid): RustDesk's `get_uuid()` on Windows (`machine_uid` reads the same value).
#[cfg(windows)]
fn machine_uuid() -> Result<String, String> {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY};
    let mut buf = [0u16; 128];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Cryptography"),
            w!("MachineGuid"),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        )
    };
    if r.is_err() {
        return Err(format!("couldn't read MachineGuid ({r:?})"));
    }
    let chars = (len as usize / 2).saturating_sub(1);
    let guid = String::from_utf16_lossy(&buf[..chars]);
    Ok(b64(guid.as_bytes()))
}

#[cfg(not(windows))]
fn machine_uuid() -> Result<String, String> {
    Err("sign-in from DeskShade is Windows-only for now".into())
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

fn pct(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_default()
}

pub fn open_in_browser(url: &str) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("refusing to open a non-web sign-in URL".into());
    }
    #[cfg(windows)]
    let r = std::process::Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(not(windows))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    r.map(|_| ()).map_err(|e| format!("couldn't open the browser: {e}"))
}

/// A sign-in that's waiting for the browser step.
pub struct Pending {
    api: String,
    code: String,
    id: String,
    uuid: String,
    pub url: String,
}

/// Step 1: ask RustDesk's server for a sign-in URL for this provider.
pub fn start(id_server: &str, exe: &std::path::Path, op: &str) -> Result<Pending, String> {
    let api = api_server(id_server);
    let id = rustdesk_id(exe)?;
    let uuid = machine_uuid()?;
    let body = serde_json::json!({
        "op": op,
        "id": id,
        "uuid": uuid,
        "deviceInfo": { "os": "windows", "type": "client", "name": hostname() },
    });
    let resp: serde_json::Value = ureq::post(&format!("{api}/api/oidc/auth"))
        .set("User-Agent", UA)
        .send_json(body)
        .map_err(|e| format!("couldn't reach RustDesk's sign-in server: {e}"))?
        .into_json()
        .map_err(|e| format!("unexpected reply from RustDesk's sign-in server: {e}"))?;
    if let Some(err) = resp.get("error").and_then(|e| e.as_str()) {
        return Err(err.to_string());
    }
    let cu: CodeUrl = serde_json::from_value(resp).map_err(|e| format!("unexpected sign-in reply: {e}"))?;
    Ok(Pending { api, code: cu.code, id, uuid, url: cu.url })
}

/// Step 3: wait for the browser sign-in. `cancelled()` is checked between polls.
/// Returns (access_token, user_info JSON, display name).
pub fn wait(p: &Pending, cancelled: impl Fn() -> bool) -> Result<(String, String, String), String> {
    let url = format!(
        "{}/api/oidc/auth-query?code={}&id={}&uuid={}",
        p.api,
        pct(&p.code),
        pct(&p.id),
        pct(&p.uuid)
    );
    let begin = Instant::now();
    while begin.elapsed() < POLL_FOR {
        if cancelled() {
            return Err("cancelled".into());
        }
        if let Ok(resp) = ureq::get(&url).set("User-Agent", UA).call() {
            if let Ok(v) = resp.into_json::<serde_json::Value>() {
                if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
                    if !err.contains("No authed oidc is found") {
                        return Err(err.to_string());
                    }
                } else if let Ok(body) = serde_json::from_value::<AuthBody>(v) {
                    if body.kind != "access_token" {
                        return Err(format!(
                            "RustDesk asked for an extra sign-in step ({}). Use \"Open RustDesk\" to sign in there",
                            body.kind
                        ));
                    }
                    let shown = body.user.display_name.clone().filter(|s| !s.is_empty()).unwrap_or(body.user.name.clone());
                    let user_info = serde_json::json!({
                        "name": body.user.name,
                        "display_name": body.user.display_name,
                        "avatar": body.user.avatar,
                        "status": body.user.status,
                    })
                    .to_string();
                    return Ok((body.access_token, user_info, shown));
                }
            }
        }
        std::thread::sleep(POLL_EVERY);
    }
    Err("timed out waiting for the browser sign-in".into())
}

/// Stop RustDesk's processes in this user session, so none of them overwrites
/// RustDesk_local.toml from memory. Its system service, if installed, isn't ours to stop and
/// keeps running; it doesn't use this file.
pub fn stop_rustdesk_client() {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill.exe")
            .args(["/F", "/IM", "rustdesk.exe", "/FI", &format!("USERNAME eq {}", std::env::var("USERNAME").unwrap_or_default())])
            .creation_flags(0x0800_0000)
            .output();
        std::thread::sleep(Duration::from_millis(600));
    }
}

/// Step 4: save the sign-in for RustDesk. Stops RustDesk's client first (see the module docs).
pub fn finish(token: &str, user_info: &str) -> Result<(), String> {
    stop_rustdesk_client();
    write_token(Some((token, user_info)))
}

/// Sign out: tell the server (best effort), then forget the token locally.
pub fn sign_out(id_server: &str, exe: Option<&std::path::Path>) -> Result<(), String> {
    let t = read_local();
    if let Some(token) = option(&t, "access_token") {
        // Same request as RustDesk's own sign-out (flutter/lib/models/user_model.dart).
        let id = exe.and_then(|e| rustdesk_id(e).ok()).unwrap_or_default();
        let uuid = machine_uuid().unwrap_or_default();
        let _ = ureq::post(&format!("{}/api/logout", api_server(id_server)))
            .set("User-Agent", UA)
            .set("Authorization", &format!("Bearer {token}"))
            .timeout(Duration::from_secs(3))
            .send_json(serde_json::json!({ "id": id, "uuid": uuid }));
    }
    stop_rustdesk_client();
    write_token(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_server_follows_rustdesk_rules() {
        assert_eq!(api_server(""), "https://admin.rustdesk.com");
        assert_eq!(api_server("rd.example.org"), "http://rd.example.org:21114");
        assert_eq!(api_server("rd.example.org:31116"), "http://rd.example.org:31114");
    }

    #[test]
    fn base64_matches_standard() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foo"), "Zm9v");
        assert_eq!(b64(b"7f0c5d2e-1111-2222-3333-444455556666"), "N2YwYzVkMmUtMTExMS0yMjIyLTMzMzMtNDQ0NDU1NTU2NjY2");
    }
}
