//! `deskshade-cli`: control DeskShade from a terminal.
//!
//! Most commands work on their own, from the same config, credential store and RustDesk that the
//! app uses. The window commands (`open`, `close`, `toggle`, `settings`, `reload`) start
//! `deskshade.exe --<command>`. If DeskShade is already running, its single-instance hook passes
//! the arguments to the running copy (see `handle_instance_args` in lib.rs). If not, that starts it.

use crate::config::{self, Device, Settings};
use crate::{creds, launch, online, preview, rustdesk_get, signin};
use serde::Serialize;
use std::io::{IsTerminal, Write};
use std::time::Duration;

const HELP: &str = "\
deskshade-cli: control DeskShade from a terminal

USAGE
  deskshade-cli <command> [args]

DEVICES
  list [--json]               Devices with online status, open sessions and saved passwords
  sessions [--json]           Open RustDesk sessions
  connect <device>            Open a session (or switch to it if it's already open).
                              <device> is a name, RustDesk ID, or a unique part of a name
  add <rustdesk-id> [name] [--os windows|linux|macos] [--type desktop|laptop|server]
      [--tag <tag>]... [--password]
                              Add a device. Leave out the name, --os or --type and they're
                              filled in from the machine (after your first connection to it).
                              --password asks for its password (hidden)
  remove <device>             Remove a device and its saved password
  status [--json]             DeskShade, RustDesk and sign-in status

SHADE
  open | close | toggle       Show or hide the shade (starts DeskShade if it isn't running)
  settings                    Open the shade's settings
  reload                      Reload devices.json

SETUP
  set-password <device>       Save a device's password in Windows Credential Manager
                              (typed hidden, or piped on stdin)
  clear-password <device>     Remove a saved password
  get-rustdesk                Download and verify RustDesk for this PC
  add-to-path                 Add deskshade-cli's folder to your user PATH
  help | --version

EXAMPLES
  deskshade-cli add 123456789
  deskshade-cli add 123456789 \"Home Server\" --type server --password
  deskshade-cli connect \"Home Server\"
  deskshade-cli list --json | ConvertFrom-Json
";

pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    let rest = &args[args.len().min(1)..];
    let json = rest.iter().any(|a| a == "--json");
    let positional: Vec<&str> = rest.iter().map(String::as_str).filter(|a| !a.starts_with("--")).collect();
    let result = match cmd {
        "list" | "ls" => list(json),
        "sessions" => sessions(json),
        "connect" | "c" => need(&positional, "connect <device>").and_then(connect),
        "add" => add(rest),
        "remove" | "rm" => need(&positional, "remove <device>").and_then(remove),
        "status" => status(json),
        "open" | "show" => forward("--show"),
        "close" | "hide" => forward("--hide"),
        "toggle" => forward("--toggle"),
        "settings" => forward("--settings"),
        "reload" => forward("--reload"),
        "set-password" => need(&positional, "set-password <device>").and_then(set_password),
        "clear-password" => need(&positional, "clear-password <device>").and_then(clear_password),
        "get-rustdesk" => get_rustdesk(),
        "add-to-path" => add_to_path(),
        "help" | "-h" | "--help" | "/?" => {
            print!("{HELP}");
            Ok(())
        }
        "version" | "-V" | "--version" => {
            println!("deskshade-cli {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        other => Err(Usage(format!("unknown command '{other}'. Run `deskshade-cli help`"))),
    };
    match result {
        Ok(()) => 0,
        Err(Usage(msg)) => {
            eprintln!("error: {msg}");
            2
        }
    }
}

/// An error message for the user; usage errors and failures both exit non-zero.
struct Usage(String);
impl From<String> for Usage {
    fn from(s: String) -> Self {
        Usage(s)
    }
}
impl From<&str> for Usage {
    fn from(s: &str) -> Self {
        Usage(s.to_string())
    }
}
type R = Result<(), Usage>;

fn need<'a>(positional: &[&'a str], usage: &str) -> Result<&'a str, Usage> {
    positional.first().copied().ok_or_else(|| Usage(format!("usage: deskshade-cli {usage}")))
}

fn load() -> Result<(Settings, Vec<Device>), Usage> {
    let s = config::load_settings();
    let _ = config::refresh_auto(&s); // fill in names RustDesk learned since they were added
    let d = config::load_devices(&s)?;
    Ok((s, d))
}

/// Find a device by exact ID, exact name, then a unique name prefix or substring
/// (case-insensitive).
fn resolve<'a>(devices: &'a [Device], q: &str) -> Result<&'a Device, Usage> {
    let ql = q.trim().to_lowercase();
    if let Some(d) = devices.iter().find(|d| d.rustdesk_id == q.trim()) {
        return Ok(d);
    }
    if let Some(d) = devices.iter().find(|d| d.name.to_lowercase() == ql) {
        return Ok(d);
    }
    for pick in [
        |n: &str, q: &str| n.starts_with(q),
        |n: &str, q: &str| n.contains(q),
    ] {
        let found: Vec<&Device> = devices.iter().filter(|d| pick(&d.name.to_lowercase(), &ql)).collect();
        match found.len() {
            1 => return Ok(found[0]),
            0 => {}
            _ => {
                let names: Vec<&str> = found.iter().map(|d| d.name.as_str()).collect();
                return Err(Usage(format!("'{q}' matches several devices: {}", names.join(", "))));
            }
        }
    }
    Err(Usage(format!("no device matches '{q}'. Run `deskshade-cli list`")))
}

fn show_id(s: &Settings, id: &str) -> String {
    if s.hide_ids { "(hidden)".into() } else { id.into() }
}

#[derive(Serialize)]
struct DeviceRow {
    name: String,
    rustdesk_id: String,
    os: String,
    tags: Vec<String>,
    status: &'static str,
    session: bool,
    has_password: bool,
}

fn list(json: bool) -> R {
    let (s, devices) = load()?;
    let ids: Vec<String> = devices.iter().map(|d| d.rustdesk_id.clone()).collect();
    let states = online::query(&s.id_server, &ids, Duration::from_secs(4));
    let open = preview::open_ids();
    let rows: Vec<DeviceRow> = devices
        .iter()
        .enumerate()
        .map(|(i, d)| DeviceRow {
            name: d.name.clone(),
            rustdesk_id: show_id(&s, &d.rustdesk_id),
            os: d.os.clone(),
            tags: d.tags.clone(),
            status: match &states {
                Ok(v) if v.get(i) == Some(&true) => "online",
                Ok(_) => "offline",
                Err(_) => "unknown",
            },
            session: open.contains(&d.rustdesk_id),
            has_password: creds::has(&d.rustdesk_id),
        })
        .collect();
    if json {
        println!("{}", serde_json::to_string_pretty(&rows).unwrap());
        return Ok(());
    }
    if rows.is_empty() {
        println!("No devices. Edit {}", config::devices_path(&s).display());
        return Ok(());
    }
    let w = rows.iter().map(|r| r.name.chars().count()).max().unwrap_or(4).max(4);
    let iw = rows.iter().map(|r| r.rustdesk_id.len()).max().unwrap_or(2).max(2);
    println!("{:<8} {:<w$}  {:<iw$}  {:<8} {:<8} {}", "STATUS", "NAME", "ID", "OS", "SESSION", "PASSWORD");
    for r in &rows {
        println!(
            "{:<8} {:<w$}  {:<iw$}  {:<8} {:<8} {}",
            r.status,
            r.name,
            r.rustdesk_id,
            r.os,
            if r.session { "open" } else { "-" },
            if r.has_password { "saved" } else { "-" }
        );
    }
    if let Err(e) = states {
        eprintln!("(online status unavailable: {e})");
    }
    Ok(())
}

fn sessions(json: bool) -> R {
    let (s, devices) = load()?;
    let open = preview::open_ids();
    let rows: Vec<serde_json::Value> = open
        .iter()
        .map(|id| {
            let name = devices.iter().find(|d| &d.rustdesk_id == id).map(|d| d.name.clone());
            serde_json::json!({ "rustdesk_id": show_id(&s, id), "name": name })
        })
        .collect();
    if json {
        println!("{}", serde_json::to_string_pretty(&rows).unwrap());
    } else if rows.is_empty() {
        println!("No open RustDesk sessions.");
    } else {
        for r in &rows {
            println!("{}  {}", r["rustdesk_id"].as_str().unwrap_or(""), r["name"].as_str().unwrap_or("(not in devices.json)"));
        }
    }
    Ok(())
}

fn connect(q: &str) -> R {
    let (s, devices) = load()?;
    // A RustDesk ID that isn't in devices.json is fine too.
    let (id, name) = match resolve(&devices, q) {
        Ok(d) => (d.rustdesk_id.clone(), d.name.clone()),
        Err(e) if q.chars().all(|c| c.is_ascii_digit()) && q.len() >= 6 => {
            let _ = e;
            (q.to_string(), q.to_string())
        }
        Err(e) => return Err(e),
    };
    if preview::focus(&id) {
        println!("Switched to the open session: {name}");
        return Ok(());
    }
    launch::connect(&s, &id, creds::get(&id).as_deref())?;
    println!("Connecting to {name}…");
    Ok(())
}

fn add(args: &[String]) -> R {
    const USAGE: &str = "usage: deskshade-cli add <rustdesk-id> [name] [--os windows|linux|macos] [--type desktop|laptop|server] [--tag <tag>]... [--password]";
    let (mut os, mut icon, mut tags, mut ask_pw, mut pos) = (String::new(), String::new(), Vec::new(), false, Vec::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().ok_or_else(|| Usage(format!("{a} needs a value\n{USAGE}")));
        match a.as_str() {
            "--os" => os = value()?,
            "--type" | "--icon" => icon = value()?,
            "--tag" => tags.push(value()?),
            "--password" => ask_pw = true,
            f if f.starts_with("--") => return Err(Usage(format!("unknown option {f}\n{USAGE}"))),
            p => pos.push(p.to_string()),
        }
    }
    let (id, name) = match pos.as_slice() {
        [id] => (id.clone(), String::new()),
        [id, name] => (id.clone(), name.clone()),
        _ => return Err(Usage(USAGE.into())),
    };
    if !icon.is_empty() && !matches!(icon.as_str(), "desktop" | "laptop" | "server") {
        return Err("--type must be desktop, laptop or server".into());
    }
    if !os.is_empty() && !matches!(os.as_str(), "windows" | "linux" | "macos" | "other") {
        return Err("--os must be windows, linux, macos or other".into());
    }
    let password = if ask_pw {
        let who = if name.is_empty() { id.clone() } else { name.clone() };
        Some(rpassword::prompt_password(format!("Password for {who} (stored in Windows Credential Manager): ")).map_err(|e| e.to_string())?)
    } else {
        None
    };
    let s = config::load_settings();
    let d = crate::save_device(&s, None, Device { name, rustdesk_id: id, os, icon, tags, auto: vec![] }, password.as_deref())?;
    let pending = d.auto.iter().any(|a| a == "name") && d.name.starts_with("Device ");
    println!(
        "Added {} ({}).{}",
        d.name,
        show_id(&s, &d.rustdesk_id),
        if pending { " Its name and system fill in after you first connect to it." } else { "" }
    );
    if app_running() {
        let _ = forward("--reload");
    }
    Ok(())
}

fn remove(q: &str) -> R {
    let (s, devices) = load()?;
    let d = resolve(&devices, q)?.clone();
    crate::delete_device(&s, &d.rustdesk_id)?;
    println!("Removed {} and its saved password.", d.name);
    if app_running() {
        let _ = forward("--reload");
    }
    Ok(())
}

fn app_running() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("tasklist.exe")
            .args(["/FI", "IMAGENAME eq deskshade.exe", "/NH"])
            .creation_flags(0x0800_0000)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains("deskshade.exe"))
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn status(json: bool) -> R {
    let s = config::load_settings();
    let rd = launch::find_rustdesk(&s);
    let acct = signin::account();
    let v = serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "running": app_running(),
        "hotkey": s.hotkey,
        "devices_file": config::devices_path(&s).display().to_string(),
        "rustdesk": rd.as_ref().map(|p| p.display().to_string()),
        "rustdesk_signed_in": acct.signed_in,
        "server": if s.id_server.trim().is_empty() { "public".to_string() } else { s.id_server.clone() },
        "open_sessions": preview::open_ids().len(),
    });
    if json {
        println!("{}", serde_json::to_string_pretty(&v).unwrap());
        return Ok(());
    }
    println!("DeskShade {}  ({})", v["version"].as_str().unwrap(), if v["running"].as_bool().unwrap() { "running" } else { "not running" });
    println!("  hotkey         {}", s.hotkey);
    println!("  devices file   {}", v["devices_file"].as_str().unwrap());
    println!("  RustDesk       {}", rd.map(|p| p.display().to_string()).unwrap_or_else(|| "not found: run `deskshade-cli get-rustdesk`".into()));
    println!(
        "  signed in      {}",
        if acct.signed_in { format!("yes{}", acct.name.map(|n| format!(" ({n})")).unwrap_or_default()) } else { "no".into() }
    );
    println!("  server         {}", v["server"].as_str().unwrap());
    println!("  open sessions  {}", v["open_sessions"]);
    Ok(())
}

/// Pass a window command to DeskShade (starting it if needed).
fn forward(flag: &str) -> R {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("can't find DeskShade's folder")?;
    let app = ["deskshade.exe", "DeskShade.exe"].iter().map(|n| dir.join(n)).find(|p| p.exists());
    let app = app.ok_or("DeskShade.exe isn't next to deskshade-cli.exe")?;
    std::process::Command::new(app).arg(flag).spawn().map_err(|e| format!("couldn't start DeskShade: {e}"))?;
    Ok(())
}

fn set_password(q: &str) -> R {
    let (_, devices) = load()?;
    let d = resolve(&devices, q)?;
    let pw = if std::io::stdin().is_terminal() {
        rpassword::prompt_password(format!("Password for {}: ", d.name)).map_err(|e| e.to_string())?
    } else {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).map_err(|e| e.to_string())?;
        line.trim_end_matches(['\r', '\n']).to_string()
    };
    if pw.is_empty() {
        return Err("empty password; nothing saved (use clear-password to remove one)".into());
    }
    creds::set(&d.rustdesk_id, &pw)?;
    println!("Saved the password for {} in Windows Credential Manager.", d.name);
    Ok(())
}

fn clear_password(q: &str) -> R {
    let (_, devices) = load()?;
    let d = resolve(&devices, q)?;
    creds::clear(&d.rustdesk_id)?;
    println!("Removed the saved password for {}.", d.name);
    Ok(())
}

fn get_rustdesk() -> R {
    let mut shown = 0u64;
    let ver = rustdesk_get::download(|done, total| {
        let pct = if total > 0 { done * 100 / total } else { 0 };
        if pct >= shown + 10 {
            shown = pct;
            print!("\r  downloading… {pct}%");
            let _ = std::io::stdout().flush();
        }
    })?;
    println!("\rRustDesk {ver} downloaded and verified (SHA-256 + signature): {}", rustdesk_get::managed_exe().display());
    Ok(())
}

/// Add this exe's folder to the *user* PATH (no admin needed). New terminals pick it up.
fn add_to_path() -> R {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("can't find deskshade-cli's folder")?.display().to_string();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // .NET's SetEnvironmentVariable also tells running programs that PATH changed.
        let script = "$d = $env:DESKSHADE_DIR; $p = [Environment]::GetEnvironmentVariable('Path','User'); \
                      if ((\"$p\" -split ';') -contains $d) { 'already' } else { \
                      [Environment]::SetEnvironmentVariable('Path', ((\"$p\".TrimEnd(';') + ';' + $d).TrimStart(';')), 'User'); 'added' }";
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("DESKSHADE_DIR", &dir)
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| e.to_string())?;
        match String::from_utf8_lossy(&out.stdout).trim() {
            "added" => println!("Added {dir} to your PATH. Open a new terminal, then run `deskshade-cli help`."),
            "already" => println!("{dir} is already on your PATH."),
            other => return Err(Usage(format!("couldn't update PATH: {other} {}", String::from_utf8_lossy(&out.stderr).trim()))),
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err(Usage(format!("add {dir} to your PATH in your shell profile")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(name: &str, id: &str) -> Device {
        Device { name: name.into(), rustdesk_id: id.into(), os: String::new(), icon: String::new(), tags: vec![], auto: vec![] }
    }

    #[test]
    fn resolves_by_id_name_prefix_and_substring() {
        let d = vec![dev("Home Server", "111"), dev("Office PC", "222"), dev("Office Laptop", "333")];
        assert_eq!(resolve(&d, "222").ok().unwrap().name, "Office PC");
        assert_eq!(resolve(&d, "home server").ok().unwrap().rustdesk_id, "111");
        assert_eq!(resolve(&d, "home").ok().unwrap().rustdesk_id, "111");
        assert_eq!(resolve(&d, "laptop").ok().unwrap().rustdesk_id, "333");
        assert!(resolve(&d, "office").is_err()); // ambiguous
        assert!(resolve(&d, "nope").is_err());
    }
}
