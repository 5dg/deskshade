//! Get RustDesk for this PC, so users don't have to install it separately.
//!
//! DeskShade downloads RustDesk's official portable Windows build (`rustdesk-<ver>-x86_64.exe`) from
//! the latest GitHub release into `%LOCALAPPDATA%\DeskShade\rustdesk\rustdesk.exe`. That exe is
//! RustDesk's self-extracting "portable packer": on first run it unpacks itself into
//! `%LOCALAPPDATA%\rustdesk\`, then runs RustDesk with the same arguments
//! (vendor/rustdesk `libs/portable/src/main.rs`, `execute(exe, args)`). No installer, no admin
//! rights, and no Windows service.
//!
//! Before the file is used, two checks must pass:
//! 1. **Digest:** its SHA-256 must match the `digest` GitHub publishes for the release asset.
//! 2. **Signature:** its Authenticode signature must be valid and from RustDesk's publisher
//!    (subject contains `PURSLANE`, as on the 1.5.3 release; see docs/BUILD_NOTES.md).
//!
//! The portable client can make outgoing connections, which is all a controller needs. The
//! machines being controlled still need RustDesk installed: it serves their screen.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::PathBuf;

const LATEST: &str = "https://api.github.com/repos/rustdesk/rustdesk/releases/latest";
const UA: &str = concat!("DeskShade/", env!("CARGO_PKG_VERSION"));
/// Subject of the code-signing certificate on RustDesk's official Windows builds.
const SIGNER: &str = "PURSLANE";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

/// Where DeskShade keeps its own copy of RustDesk.
pub fn managed_exe() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::config::config_dir());
    base.join("DeskShade").join("rustdesk").join("rustdesk.exe")
}

fn is_portable_asset(name: &str) -> bool {
    // e.g. rustdesk-1.5.3-x86_64.exe. Not the .msi, not other architectures.
    let Some(ver) = name.strip_prefix("rustdesk-").and_then(|r| r.strip_suffix("-x86_64.exe")) else {
        return false;
    };
    !ver.is_empty() && ver.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// Download, verify and install the portable RustDesk. `progress(done, total)` is called as
/// bytes arrive. Returns the RustDesk version installed.
pub fn download(mut progress: impl FnMut(u64, u64)) -> Result<String, String> {
    let release: Release = ureq::get(LATEST)
        .set("User-Agent", UA)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("couldn't reach GitHub: {e}"))?
        .into_json()
        .map_err(|e| format!("unexpected reply from GitHub: {e}"))?;
    let asset = release
        .assets
        .iter()
        .find(|a| is_portable_asset(&a.name))
        .ok_or_else(|| format!("RustDesk {} has no x86_64 Windows build", release.tag_name))?;
    let want = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .map(str::to_ascii_lowercase)
        .ok_or("GitHub didn't publish a SHA-256 digest for the download; refusing to use it")?;

    let dest = managed_exe();
    let dir = dest.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let part = dir.join("rustdesk.exe.part");

    let resp = ureq::get(&asset.browser_download_url)
        .set("User-Agent", UA)
        .call()
        .map_err(|e| format!("download failed: {e}"))?;
    let mut reader = resp.into_reader();
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("download failed: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress(done, asset.size);
    }
    file.flush().map_err(|e| e.to_string())?;
    drop(file);

    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != want {
        let _ = std::fs::remove_file(&part);
        return Err(format!("download corrupted or tampered with (sha256 {got}, expected {want})"));
    }
    if let Err(e) = verify_signature(&part) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, &dest).map_err(|e| format!("couldn't save RustDesk: {e}"))?;
    let _ = std::fs::write(dir.join("VERSION"), &release.tag_name);
    Ok(release.tag_name)
}

/// Authenticode check via Windows' own `Get-AuthenticodeSignature`. The path goes in through an
/// environment variable, never into the script text.
#[cfg(windows)]
fn verify_signature(path: &std::path::Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$s = Get-AuthenticodeSignature -LiteralPath $env:DESKSHADE_VERIFY; \
             Write-Output (\"{0}|{1}\" -f $s.Status, $s.SignerCertificate.Subject)",
        ])
        .env("DESKSHADE_VERIFY", path)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("couldn't check the download's signature: {e}"))?;
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let (status, subject) = line.split_once('|').unwrap_or((line.as_str(), ""));
    if status == "Valid" && subject.to_ascii_uppercase().contains(SIGNER) {
        Ok(())
    } else {
        Err(format!("the download isn't validly signed by RustDesk's publisher (status {status}, signer '{subject}')"))
    }
}

#[cfg(not(windows))]
fn verify_signature(_path: &std::path::Path) -> Result<(), String> {
    Err("automatic RustDesk download is Windows-only for now".into())
}

#[cfg(test)]
mod tests {
    use super::is_portable_asset;

    #[test]
    fn picks_only_the_x64_portable_exe() {
        assert!(is_portable_asset("rustdesk-1.5.3-x86_64.exe"));
        assert!(!is_portable_asset("rustdesk-1.5.3-x86_64.msi"));
        assert!(!is_portable_asset("rustdesk-1.5.3-aarch64.exe"));
        assert!(!is_portable_asset("rustdesk-1.5.3-x86-sciter.exe"));
        assert!(!is_portable_asset("rustdesk--x86_64.exe"));
    }
}
