//! In-app updates, without an Apple Developer account or a Windows certificate.
//!
//! The release workflow attaches to each GitHub Release `latest.json` (version, and per platform a file URL +
//! SHA-256) and `latest.json.sig`, an Ed25519 signature over its exact bytes made with
//! the key in the UPDATE_SIGNING_KEY repo secret (`tools/update-sign`). The app trusts
//! only that key: a manifest that doesn't verify, a file whose hash differs, or a
//! version that isn't newer is ignored. HTTPS alone isn't relied on.
//!
//! Installing swaps the app in place and relaunches it:
//! - macOS: unzip next to the running TidyDeps.app, rename old → `.TidyDeps-old.app`,
//!   new → TidyDeps.app. A file the app downloads itself isn't quarantined, so
//!   Gatekeeper doesn't stop the relaunch.
//! - Windows: a running exe can be renamed but not overwritten, so tidydeps.exe →
//!   tidydeps.exe.old, the new exe takes its name, and the .old is removed on next start.
//! - Linux: the binary is replaced by a rename (allowed while it runs; the running
//!   process keeps the old file), then started again.
//! - `cargo run` / debug builds: checks only.

use ring::digest::{SHA256, digest};
use ring::signature::{ED25519, UnparsedPublicKey};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Public half of the update signing key (`tools/update-sign keygen`).
const PUBLIC_KEY: &str = "ba700d3d9e0b1dc69036bedc8325a8077e923cca983918c60e6527924440aec4";
/// Releases come from the repository named in Cargo.toml, so a fork points at its own.
const MANIFEST_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest/download/latest.json");
/// Where to get a build by hand.
pub const RELEASES_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest");
const MAX_DOWNLOAD: u64 = 300 * 1024 * 1024;

#[cfg(target_os = "macos")]
const PLATFORM: &str = "macos";
#[cfg(windows)]
const PLATFORM: &str = "windows";
#[cfg(not(any(target_os = "macos", windows)))]
const PLATFORM: &str = "linux";

#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub version: String,
    url: String,
    sha256: String,
}

/// `TIDYDEPS_UPDATE_URL` points at another manifest (for testing). It still has to be
/// signed with the real key, so it can't be used to install anything else.
fn manifest_url() -> String {
    std::env::var("TIDYDEPS_UPDATE_URL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| MANIFEST_URL.into())
}

/// Debug builds don't check on their own unless TIDYDEPS_UPDATE_URL is set.
pub fn auto_check_allowed() -> bool {
    !cfg!(debug_assertions) || std::env::var_os("TIDYDEPS_UPDATE_URL").is_some()
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Can this copy replace itself? Only an installed app: TidyDeps.app on macOS, the release program elsewhere.
pub fn can_install() -> bool {
    target().is_some()
}

/// Ok(None) = up to date.
pub fn check() -> Result<Option<Update>, String> {
    let url = manifest_url();
    let body = get(&url, 1024 * 1024)?;
    let sig = get(&format!("{url}.sig"), 1024)?;
    verify_signature(&body, &sig)?;
    let doc: serde_json::Value = serde_json::from_slice(&body).map_err(|_| "The update information is damaged.".to_string())?;
    let version = doc["version"].as_str().ok_or("The update information is damaged.")?.to_string();
    if !newer(&version, current()) {
        return Ok(None);
    }
    let entry = &doc[PLATFORM];
    match (entry["url"].as_str(), entry["sha256"].as_str()) {
        (Some(url), Some(sha)) => Ok(Some(Update { version, url: url.into(), sha256: sha.to_ascii_lowercase() })),
        _ => Ok(None), // no build for this platform in this release
    }
}

/// Downloads, verifies and swaps in the update. On Ok, call `relaunch` and quit.
pub fn install(u: &Update) -> Result<(), String> {
    let target = target().ok_or_else(|| format!("This copy of TidyDeps can't update itself. Download the new version from {RELEASES_URL}."))?;
    let bytes = get(&u.url, MAX_DOWNLOAD)?;
    if hex(digest(&SHA256, &bytes).as_ref()) != u.sha256 {
        return Err("The downloaded update didn't match its checksum, so it wasn't installed.".into());
    }
    swap(&target, &bytes).map_err(|e| {
        let dir = target.parent().map(|p| p.display().to_string()).unwrap_or_default();
        format!("Couldn't install the update in {dir} ({e}). Download it from {RELEASES_URL} instead.")
    })
}

/// Starts the updated app once this process has exited, then the caller quits.
pub fn relaunch() {
    let Some(target) = target() else { return };
    #[cfg(target_os = "macos")]
    {
        let old = sibling(&target, ".TidyDeps-old.app");
        let script = format!(
            "while kill -0 {pid} 2>/dev/null; do sleep 0.2; done; rm -rf \"$1\"; open \"$2\"",
            pid = std::process::id()
        );
        let _ = Command::new("/bin/sh").arg("-c").arg(script).arg("sh").arg(old).arg(&target).spawn();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = Command::new(&target).spawn();
    }
}

/// Removes what a previous update left behind (Windows can't delete a running exe).
pub fn clean_up() {
    if let Some(t) = target() {
        #[cfg(windows)]
        let _ = std::fs::remove_file(t.with_extension("exe.old"));
        #[cfg(target_os = "macos")]
        {
            let _ = std::fs::remove_dir_all(sibling(&t, ".TidyDeps-old.app"));
            let _ = std::fs::remove_dir_all(sibling(&t, ".TidyDeps-update"));
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        let _ = t;
    }
}

// ------------------------------------------------------------------ internals

/// What gets replaced: the .app bundle on macOS, the program file on Windows and Linux.
fn target() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    if cfg!(target_os = "macos") {
        // …/TidyDeps.app/Contents/MacOS/tidydeps
        let app = exe.parent()?.parent()?.parent()?;
        (app.extension()? == "app" && exe.parent()?.ends_with("Contents/MacOS")).then(|| app.to_path_buf())
    } else if !cfg!(debug_assertions) {
        Some(exe)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn swap(app: &Path, zip: &[u8]) -> Result<(), String> {
    let staging = sibling(app, ".TidyDeps-update");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let result = (|| {
        let zip_path = staging.join("update.zip");
        std::fs::write(&zip_path, zip).map_err(|e| e.to_string())?;
        run(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&zip_path).arg(&staging))?;
        let new_app = staging.join("TidyDeps.app");
        if !new_app.join("Contents/MacOS/tidydeps").exists() {
            return Err("the download didn't contain TidyDeps.app".into());
        }
        run(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(&new_app))?;
        let _ = Command::new("/usr/bin/xattr").args(["-dr", "com.apple.quarantine"]).arg(&new_app).status();

        let old = sibling(app, ".TidyDeps-old.app");
        let _ = std::fs::remove_dir_all(&old);
        std::fs::rename(app, &old).map_err(|e| e.to_string())?;
        if let Err(e) = std::fs::rename(&new_app, app) {
            let _ = std::fs::rename(&old, app); // put the running version back
            return Err(e.to_string());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

#[cfg(windows)]
fn swap(exe: &Path, bytes: &[u8]) -> Result<(), String> {
    let new = exe.with_extension("exe.new");
    let old = exe.with_extension("exe.old");
    std::fs::write(&new, bytes).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(&new, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(e.to_string());
    }
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn swap(exe: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    if !bytes.starts_with(b"\x7fELF") {
        return Err("the download isn't a Linux program".into());
    }
    let new = exe.with_extension("new");
    std::fs::write(&new, bytes).map_err(|e| e.to_string())?;
    let result = std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))
        .and_then(|_| std::fs::rename(&new, exe))
        .map_err(|e| e.to_string());
    if result.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    result
}

#[cfg(target_os = "macos")]
fn sibling(app: &Path, name: &str) -> PathBuf {
    app.parent().unwrap_or(Path::new("/Applications")).join(name)
}

#[cfg(target_os = "macos")]
fn run(cmd: &mut Command) -> Result<(), String> {
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn get(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(300))).build().into();
    let mut resp = agent.get(url).call().map_err(|e| format!("Couldn't check for updates ({e})."))?;
    resp.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| format!("The download failed ({e})."))
}

fn verify_signature(body: &[u8], sig_hex: &[u8]) -> Result<(), String> {
    let bad = || "The update information isn't signed by TidyDeps, so it was ignored.".to_string();
    let sig = unhex(String::from_utf8_lossy(sig_hex).trim()).ok_or_else(bad)?;
    let key = unhex(PUBLIC_KEY).expect("PUBLIC_KEY is hex");
    UnparsedPublicKey::new(&ED25519, key).verify(body, &sig).map_err(|_| bad())
}

/// "0.2.0" > "0.1.10". Anything after a '-' or '+' is ignored.
fn newer(candidate: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> { v.split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (a, b) = (parse(candidate), parse(current));
    (0..a.len().max(b.len())).map(|i| (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0))).find(|(x, y)| x != y).is_some_and(|(x, y)| x > y)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (s.len() % 2 == 0).then_some(())?;
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert!(newer("0.1.10", "0.1.9"));
        assert!(newer("0.2.0", "0.1.99"));
        assert!(newer("1.0", "0.9.9"));
        assert!(!newer("0.1.1", "0.1.1"));
        assert!(!newer("0.1.0", "0.1.1"));
        assert!(!newer("0.1.1-beta", "0.1.1"));
    }

    #[test]
    fn rejects_unsigned_and_tampered_manifests() {
        assert!(verify_signature(b"{}", b"00").is_err());
        assert!(verify_signature(b"{}", &[b'a'; 128]).is_err());
    }
}
