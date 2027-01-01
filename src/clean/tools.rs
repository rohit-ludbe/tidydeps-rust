//! Space held by developer tools rather than projects: Docker, iOS simulators,
//! Android emulators and system images, and old toolchain versions (rustup,
//! nvm, fnm, pyenv). Nothing here is ever suggested for auto-clean.

use crate::clean::rules::{Category, Risk};
use crate::clean::scanner::{Cleaner, Item, dir_size};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant, SystemTime};

/// Everything this module finds. Slow parts (sizes) check `cancel`.
pub fn scan(cancel: &AtomicBool) -> Vec<Item> {
    let mut v = Vec::new();
    v.extend(docker());
    if cfg!(target_os = "macos") {
        v.extend(simulators(cancel));
    }
    v.extend(android(cancel));
    v.extend(toolchains(cancel));
    v
}

// ------------------------------------------------------------ running tools

/// Run a program with a time limit; no console window on Windows.
/// Returns (succeeded, stdout + stderr), or None if it couldn't start or timed out.
pub fn run(program: &Path, args: &[&str], limit: Duration) -> Option<(bool, String)> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().ok()?;
    // Drain both pipes on threads so a chatty tool can't block on a full pipe.
    let mut out = child.stdout.take()?;
    let mut err = child.stderr.take()?;
    let t_out = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut out, &mut s);
        s
    });
    let t_err = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut err, &mut s);
        s
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let text = t_out.join().unwrap_or_default() + &t_err.join().unwrap_or_default();
    Some((status.success(), text))
}

/// Find a tool. GUI apps on macOS don't get the shell's PATH, so look in the
/// usual install places too. On macOS, /usr/bin shims are skipped on purpose:
/// without the Command Line Tools they pop up an install dialog.
pub fn find(name: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".cargo/bin"));
        dirs.push(home.join(".docker/bin"));
    }
    if cfg!(target_os = "macos") {
        dirs.retain(|d| d != Path::new("/usr/bin"));
        for d in [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/Applications/Docker.app/Contents/Resources/bin",
            "/Library/Developer/CommandLineTools/usr/bin",
            "/Applications/Xcode.app/Contents/Developer/usr/bin",
        ] {
            dirs.push(PathBuf::from(d));
        }
    }
    if cfg!(windows) {
        dirs.push(PathBuf::from(r"C:\Program Files\Docker\Docker\resources\bin"));
        dirs.push(PathBuf::from(r"C:\Program Files\Git\cmd"));
    }
    dirs.into_iter().map(|d| d.join(&exe)).find(|p| p.is_file())
}

fn item(path: PathBuf, label: String, ecosystem: &'static str, category: Category, risk: Risk, bytes: u64, files: u64, reason: String, cleaner: Cleaner) -> Item {
    let suggested = risk == Risk::Safe;
    Item { path, label, ecosystem, category, risk, bytes, files, idle_days: None, suggested, reason, cleaner, uncommitted: false }
}

// ------------------------------------------------------------ Docker

/// Docker's own numbers (`docker system df`), cleaned with Docker's prune commands.
fn docker() -> Vec<Item> {
    let Some(bin) = find("docker") else { return Vec::new() };
    // Fails fast when Docker Desktop / the daemon isn't running: then there's nothing to report.
    let Some((true, out)) = run(&bin, &["system", "df", "--format", "{{json .}}"], Duration::from_secs(15)) else {
        return Vec::new();
    };
    let mut v = Vec::new();
    for line in out.lines() {
        let Ok(row) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let kind = row["Type"].as_str().unwrap_or_default();
        let bytes = row["Reclaimable"].as_str().and_then(parse_docker_size).unwrap_or(0);
        if bytes < 1 << 20 {
            continue;
        }
        let (key, label, risk, reason, args): (&str, &str, Risk, &str, &[&str]) = match kind {
            "Build Cache" => ("build-cache", "Docker build cache", Risk::Safe, "Build cache; rebuilt on the next docker build", &["builder", "prune", "--all", "--force"]),
            "Images" => ("images", "Unused Docker images", Risk::Review, "Review: images not used by any container. Pulled ones download again; locally built ones need a rebuild", &["image", "prune", "--all", "--force"]),
            "Containers" => ("containers", "Stopped Docker containers", Risk::Review, "Review: stopped containers and anything written inside them", &["container", "prune", "--force"]),
            "Local Volumes" => ("volumes", "Unused Docker volumes", Risk::Review, "Review: volumes often hold databases. Only clear ones you no longer need", &["volume", "prune", "--all", "--force"]),
            _ => continue,
        };
        let cmd = std::iter::once(bin.to_string_lossy().to_string()).chain(args.iter().map(|s| s.to_string())).collect();
        v.push(item(PathBuf::from(format!("docker:/{key}")), label.into(), "Docker", Category::Docker, risk, bytes, 0, reason.into(), Cleaner::Command(cmd)));
    }
    v
}

/// "1.234GB (35%)" → bytes. Docker uses decimal units.
fn parse_docker_size(s: &str) -> Option<u64> {
    let s = s.split_whitespace().next()?;
    let split = s.find(|c: char| c.is_ascii_alphabetic())?;
    let (num, unit) = s.split_at(split);
    let n: f64 = num.parse().ok()?;
    let mult = match unit.to_ascii_lowercase().as_str() {
        "b" => 1.0,
        "kb" => 1e3,
        "mb" => 1e6,
        "gb" => 1e9,
        "tb" => 1e12,
        _ => return None,
    };
    Some((n * mult).round() as u64)
}

// ------------------------------------------------------------ iOS simulators (macOS)

/// Simulators whose runtime is gone ("unavailable"): Xcode can't run them anymore.
fn simulators(cancel: &AtomicBool) -> Vec<Item> {
    let Some(xcrun) = find("xcrun") else { return Vec::new() };
    let Some((true, out)) = run(&xcrun, &["simctl", "list", "devices", "unavailable", "-j"], Duration::from_secs(20)) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&out) else { return Vec::new() };
    let (mut bytes, mut files, mut count) = (0, 0, 0);
    for devices in json["devices"].as_object().into_iter().flat_map(|m| m.values()) {
        for d in devices.as_array().into_iter().flatten() {
            // dataPath is <device>/data; the whole <device> folder goes.
            if let Some(dir) = d["dataPath"].as_str().map(Path::new).and_then(Path::parent) {
                let (b, f) = dir_size(dir, cancel);
                bytes += b;
                files += f;
                count += 1;
            }
        }
    }
    if count == 0 || bytes < 1 << 20 {
        return Vec::new();
    }
    let devices_dir = dirs::home_dir().unwrap_or_default().join("Library/Developer/CoreSimulator/Devices");
    let cmd = vec![xcrun.to_string_lossy().to_string(), "simctl".into(), "delete".into(), "unavailable".into()];
    vec![item(
        devices_dir,
        format!("{count} unavailable simulator{}", if count == 1 { "" } else { "s" }),
        "iOS Simulator",
        Category::Emulator,
        Risk::Safe,
        bytes,
        files,
        "Simulators for iOS versions no longer installed; Xcode can't run them".into(),
        Cleaner::Command(cmd),
    )]
}

// ------------------------------------------------------------ Android

fn android_sdk() -> Option<PathBuf> {
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(p) = std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_dir()) {
            return Some(p);
        }
    }
    let p = if cfg!(target_os = "macos") {
        dirs::home_dir()?.join("Library/Android/sdk")
    } else if cfg!(windows) {
        dirs::data_local_dir()?.join("Android").join("Sdk")
    } else {
        dirs::home_dir()?.join("Android/Sdk")
    };
    p.is_dir().then_some(p)
}

/// Emulators (AVDs) and the system images they boot from.
fn android(cancel: &AtomicBool) -> Vec<Item> {
    let mut v = Vec::new();
    let avd_home = std::env::var_os("ANDROID_AVD_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".android").join("avd")));
    if let Some(avd_home) = avd_home {
        for e in fs::read_dir(&avd_home).into_iter().flatten().flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            let Some(stem) = name.strip_suffix(".avd") else { continue };
            if !path.is_dir() {
                continue;
            }
            let (bytes, files) = dir_size(&path, cancel);
            if bytes < 50 << 20 {
                continue;
            }
            let mut it = item(
                path.clone(),
                format!("{} emulator", stem.replace('_', " ")),
                "Android emulator",
                Category::Emulator,
                Risk::Review,
                bytes,
                files,
                "Review: the emulator and the apps and data inside it. Create it again in Android Studio".into(),
                // Android Studio lists an AVD from its .ini; remove both or it shows a broken entry.
                Cleaner::Files(vec![avd_home.join(format!("{stem}.ini"))]),
            );
            it.idle_days = newest_age_days(&path);
            v.push(it);
        }
    }
    if let Some(sdk) = android_sdk() {
        for e in fs::read_dir(sdk.join("system-images")).into_iter().flatten().flatten() {
            let path = e.path();
            if !path.is_dir() {
                continue;
            }
            let (bytes, files) = dir_size(&path, cancel);
            if bytes < 50 << 20 {
                continue;
            }
            let api = e.file_name().to_string_lossy().replace("android-", "API ");
            let mut it = item(
                path.clone(),
                format!("Android {api} system images"),
                "Android SDK",
                Category::Emulator,
                Risk::Review,
                bytes,
                files,
                "Review: emulators on this Android version need it. Reinstall from the SDK Manager".into(),
                Cleaner::Files(Vec::new()),
            );
            it.idle_days = newest_age_days(&path);
            v.push(it);
        }
    }
    v
}

// ------------------------------------------------------------ toolchains

/// One installed version of a toolchain.
struct Version {
    path: PathBuf,
    name: String,
    extras: Vec<PathBuf>,
}

/// Old versions only: the default/active one and the newest one are never listed.
fn toolchains(cancel: &AtomicBool) -> Vec<Item> {
    let mut v = Vec::new();
    let mut add = |found: Vec<Version>, keep: Vec<String>, manager: &'static str, what: &str| {
        let newest = found.iter().map(|x| x.name.clone()).max_by(|a, b| cmp_versions(a, b));
        for ver in found {
            if keep.iter().any(|k| matches_version(&ver.name, k)) || Some(&ver.name) == newest.as_ref() {
                continue;
            }
            let (bytes, files) = dir_size(&ver.path, cancel);
            if bytes < 20 << 20 {
                continue;
            }
            let mut it = item(
                ver.path.clone(),
                format!("{what} {}", ver.name.trim_start_matches('v')),
                manager,
                Category::Toolchain,
                Risk::Review,
                bytes,
                files,
                format!("Review: an older {what} installed with {manager}. Projects pinned to it need it again"),
                Cleaner::Files(ver.extras),
            );
            it.idle_days = newest_age_days(&ver.path);
            v.push(it);
        }
    };
    let Some(home) = dirs::home_dir() else { return v };

    // rustup: ~/.rustup/toolchains/<name>; default in settings.toml.
    let rustup = std::env::var_os("RUSTUP_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".rustup"));
    let settings = fs::read_to_string(rustup.join("settings.toml")).unwrap_or_default();
    let default = settings
        .lines()
        .find_map(|l| l.trim().strip_prefix("default_toolchain"))
        .map(|r| r.trim_start_matches([' ', '=']).trim().trim_matches('"').to_string());
    // Overrides (rustup override set) pin toolchains to folders: keep those too.
    let mut keep: Vec<String> = default.into_iter().collect();
    keep.extend(settings.lines().filter(|l| l.contains("\" = \"")).filter_map(|l| l.rsplit('"').nth(1).map(str::to_string)));
    let found = subdirs(&rustup.join("toolchains"))
        .into_iter()
        .map(|(name, path)| Version { extras: vec![rustup.join("update-hashes").join(&name)], path, name })
        .collect();
    add(found, keep, "rustup", "Rust");

    // nvm (macOS/Linux): ~/.nvm/versions/node/vX.Y.Z; default alias in alias/default.
    let nvm = std::env::var_os("NVM_DIR").map(PathBuf::from).unwrap_or_else(|| home.join(".nvm"));
    let keep = fs::read_to_string(nvm.join("alias/default")).map(|s| vec![s.trim().to_string()]).unwrap_or_default();
    add(versions_in(&nvm.join("versions/node")), keep, "nvm", "Node.js");

    // nvm-windows: %APPDATA%\nvm\vX.Y.Z; the active one is where the nodejs link points.
    if cfg!(windows) {
        if let Some(appdata) = dirs::data_dir() {
            let link = std::env::var_os("NVM_SYMLINK").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Program Files\nodejs"));
            let keep = fs::read_link(&link).ok().and_then(|t| t.file_name().map(|n| n.to_string_lossy().to_string())).into_iter().collect();
            let root = std::env::var_os("NVM_HOME").map(PathBuf::from).unwrap_or_else(|| appdata.join("nvm"));
            add(versions_in(&root), keep, "nvm", "Node.js");
        }
    }

    // fnm: <dir>/node-versions/vX.Y.Z; default alias is a link into one of them.
    let fnm = std::env::var_os("FNM_DIR").map(PathBuf::from).or_else(|| {
        if cfg!(target_os = "macos") {
            Some(home.join("Library/Application Support/fnm"))
        } else if cfg!(windows) {
            dirs::data_dir().map(|d| d.join("fnm"))
        } else {
            Some(home.join(".local/share/fnm"))
        }
    });
    if let Some(fnm) = fnm {
        let keep = fs::read_link(fnm.join("aliases/default"))
            .ok()
            .and_then(|t| t.components().map(|c| c.as_os_str().to_string_lossy().to_string()).find(|c| c.starts_with('v')))
            .into_iter()
            .collect();
        add(versions_in(&fnm.join("node-versions")), keep, "fnm", "Node.js");
    }

    // pyenv: ~/.pyenv/versions/X.Y.Z; global versions in ~/.pyenv/version (pyenv-win has its own tree).
    let pyenv = std::env::var_os("PYENV_ROOT").map(PathBuf::from).unwrap_or_else(|| home.join(".pyenv"));
    for root in [pyenv.clone(), pyenv.join("pyenv-win")] {
        let keep = fs::read_to_string(root.join("version")).map(|s| s.split_whitespace().map(str::to_string).collect()).unwrap_or_default();
        add(versions_in(&root.join("versions")), keep, "pyenv", "Python");
    }
    v
}

fn subdirs(dir: &Path) -> Vec<(String, PathBuf)> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        // Linked toolchains (rustup toolchain link, nvm junctions) point at someone else's files.
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()))
        .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
        .collect()
}

/// Folders named like a version (v20.11.1, 3.12.2).
fn versions_in(dir: &Path) -> Vec<Version> {
    let mut v: Vec<Version> = subdirs(dir)
        .into_iter()
        .filter(|(n, _)| n.trim_start_matches('v').starts_with(|c: char| c.is_ascii_digit()))
        .map(|(name, path)| Version { path, name, extras: Vec::new() })
        .collect();
    v.sort_by(|a, b| cmp_versions(&a.name, &b.name));
    v
}

fn version_parts(s: &str) -> Vec<u64> {
    s.trim_start_matches('v').split(|c: char| !c.is_ascii_digit()).filter_map(|p| p.parse().ok()).collect()
}

fn cmp_versions(a: &str, b: &str) -> std::cmp::Ordering {
    version_parts(a).cmp(&version_parts(b))
}

/// Does an installed version satisfy a pin like "20", "v20.11", "3.12.2" or a full rustup name?
fn matches_version(installed: &str, pin: &str) -> bool {
    if installed == pin || installed.trim_start_matches('v') == pin.trim_start_matches('v') {
        return true;
    }
    // rustup: "stable" pins "stable-x86_64-pc-windows-msvc".
    if installed.starts_with(&format!("{pin}-")) {
        return true;
    }
    let (i, p) = (version_parts(installed), version_parts(pin));
    !p.is_empty() && pin.trim_start_matches('v').starts_with(|c: char| c.is_ascii_digit()) && i.starts_with(&p)
}

/// Days since anything directly inside `dir` changed.
fn newest_age_days(dir: &Path) -> Option<u64> {
    let newest = fs::read_dir(dir).ok()?.flatten().filter_map(|e| e.metadata().ok()?.modified().ok()).max()?;
    Some(SystemTime::now().duration_since(newest).unwrap_or_default().as_secs() / 86_400)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_sizes() {
        assert_eq!(parse_docker_size("1.5GB (35%)"), Some(1_500_000_000));
        assert_eq!(parse_docker_size("512.3kB"), Some(512_300));
        assert_eq!(parse_docker_size("0B (0%)"), Some(0));
        assert_eq!(parse_docker_size("n/a"), None);
    }

    #[test]
    fn version_pins() {
        assert!(matches_version("v20.11.1", "20"));
        assert!(matches_version("v20.11.1", "v20.11"));
        assert!(!matches_version("v18.19.0", "20"));
        assert!(matches_version("stable-x86_64-pc-windows-msvc", "stable"));
        assert!(!matches_version("nightly-x86_64-pc-windows-msvc", "stable"));
        assert!(matches_version("3.12.2", "3.12.2"));
        assert!(!matches_version("v20.1.0", "lts/*"));
        assert_eq!(cmp_versions("v9.0.0", "v20.0.0"), std::cmp::Ordering::Less);
    }

    #[test]
    fn keeps_default_and_newest() {
        let root = std::env::temp_dir().join(format!("tidydeps-tc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for v in ["v16.20.2", "v18.19.0", "v20.11.1", "v22.1.0"] {
            fs::create_dir_all(root.join(v)).unwrap();
        }
        let found = versions_in(&root);
        assert_eq!(found.len(), 4);
        let newest = found.iter().map(|x| x.name.clone()).max_by(|a, b| cmp_versions(a, b));
        assert_eq!(newest.as_deref(), Some("v22.1.0"));
        let listed: Vec<_> = found.iter().filter(|x| !matches_version(&x.name, "18") && Some(&x.name) != newest.as_ref()).map(|x| x.name.as_str()).collect();
        assert_eq!(listed, ["v16.20.2", "v20.11.1"]);
        fs::remove_dir_all(root).unwrap();
    }
}
