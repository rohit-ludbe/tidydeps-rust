//! Auto-clean: settings, which items qualify, the blocking run used by the
//! background schedule (`tidydeps --auto-clean`), and run history.
//!
//! Safety rules, on top of the scanner's own:
//! - only `Risk::Safe` items (never `dist`, `.venv` and other "review" folders),
//! - only items whose project has been idle at least `days`,
//! - never anything with an unknown idle time (global caches),
//! - never anything under a "Never clean" path,
//! - Recycle Bin / Trash by default.

use crate::clean::rules::{self, Category, Risk};
use crate::system::time;
use crate::clean::scanner::{self, DeleteMode, Item};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DAY_CHOICES: [(u64, &str); 3] = [(7, "1 week"), (30, "1 month"), (90, "3 months")];
/// A scheduled run is skipped if the last one was this recent (launchd also runs at login).
const MIN_GAP_SECS: u64 = 20 * 3600;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Scheduled background cleaning is on.
    pub enabled: bool,
    pub days: u64,
    pub deps: bool,
    pub builds: bool,
    pub caches: bool,
    pub installers: bool,
    pub permanent: bool,
    /// Folders to clean; empty means every drive.
    pub folders: Vec<PathBuf>,
    /// Never clean anything inside these.
    pub keep: Vec<PathBuf>,
    /// "light" or "dark"; anything else follows the system until you pick one.
    pub mode: String,
    /// Look for a new version when TidyDeps opens.
    pub check_updates: bool,
    /// Show the menu bar / tray icon and keep running there when the window closes.
    pub tray: bool,
    /// Notify when an internal drive is almost full (needs the tray).
    pub disk_alerts: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            days: 30,
            deps: true,
            builds: true,
            caches: true,
            installers: false,
            permanent: false,
            folders: Vec::new(),
            keep: Vec::new(),
            mode: "system".into(),
            check_updates: true,
            tray: true,
            disk_alerts: true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Run {
    pub at: u64,
    pub scheduled: bool,
    pub items: usize,
    pub bytes: u64,
    pub failed: usize,
    /// Set when the run did nothing on purpose.
    pub note: Option<String>,
}

fn dir() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("TidyDeps"))
}

fn read<T: for<'de> Deserialize<'de> + Default>(name: &str) -> T {
    dir()
        .and_then(|d| std::fs::read_to_string(d.join(name)).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write<T: Serialize>(name: &str, v: &T) {
    if let Some(d) = dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join(name), serde_json::to_string_pretty(v).unwrap_or_default());
    }
}

pub fn load() -> Settings {
    read("auto.json")
}

pub fn save(s: &Settings) {
    write("auto.json", s)
}

/// Everything TidyDeps has freed on this computer, by hand and by auto-clean.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub bytes: u64,
    pub items: u64,
    /// Unix time of the first clear.
    pub since: u64,
}

pub fn totals() -> Totals {
    read("totals.json")
}

/// Add a clear to the running total and return the new total.
pub fn add_freed(bytes: u64, items: u64) -> Totals {
    let mut t = totals();
    if bytes == 0 {
        return t;
    }
    if t.since == 0 {
        t.since = time::now_unix();
    }
    t.bytes += bytes;
    t.items += items;
    write("totals.json", &t);
    t
}

/// Rounded for display: "212 GB", "8.4 GB", "640 MB", "1.3 TB".
pub fn rounded_size(bytes: u64) -> String {
    let (v, unit) = match bytes {
        b if b >= 1 << 40 => (b as f64 / (1u64 << 40) as f64, "TB"),
        b if b >= 1 << 30 => (b as f64 / (1u64 << 30) as f64, "GB"),
        b => (b as f64 / (1u64 << 20) as f64, "MB"),
    };
    if v >= 10.0 { format!("{v:.0} {unit}") } else { format!("{v:.1} {unit}") }
}

pub fn history() -> Vec<Run> {
    read("history.json")
}

fn record(run: &Run) {
    let mut h = history();
    h.insert(0, run.clone());
    h.truncate(30);
    write("history.json", &h);
}

/// Is this on the "Never clean" list? Also true when a listed folder is inside `path`:
/// clearing `path` would take it along.
pub fn is_kept(path: &Path, keep: &[PathBuf]) -> bool {
    keep.iter().any(|k| rules::within(path, k) || rules::within(k, path))
}

/// Would auto-clean remove this item?
pub fn eligible(i: &Item, s: &Settings) -> bool {
    let wanted = match i.category {
        Category::Dependencies => s.deps,
        Category::BuildOutput => s.builds,
        Category::Cache => s.caches,
        Category::Installer => s.installers,
        // Shared caches and tools (Docker, emulators, toolchains) are always a manual choice.
        Category::GlobalCache | Category::Docker | Category::Emulator | Category::Toolchain => false,
    };
    wanted && !i.uncommitted && i.risk == Risk::Safe && i.idle_days.is_some_and(|d| d >= s.days) && !is_kept(&i.path, &s.keep)
}

/// Blocking scan of the configured places; returns what auto-clean would remove.
pub fn candidates(s: &Settings) -> Vec<Item> {
    let system_wide = s.folders.is_empty();
    let roots = if system_wide { scanner::volumes().into_iter().map(|v| v.mount).collect() } else { s.folders.clone() };
    let h = scanner::start(roots, system_wide && s.installers);
    let mut all = Vec::new();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let mut p = h.progress.lock().unwrap();
        all.append(&mut p.items);
        if p.finished {
            break;
        }
    }
    all.retain(|i| eligible(i, s));
    all.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    all
}

/// Scan and clean. Used by "Run now" and by the background schedule.
pub fn run(s: &Settings, scheduled: bool) -> Run {
    let mut run = Run { at: time::now_unix(), scheduled, items: 0, bytes: 0, failed: 0, note: None };
    let items = candidates(s);
    let mode = if s.permanent { DeleteMode::Permanent } else { DeleteMode::Trash };
    for (res, item) in scanner::clean(&items, mode).into_iter().zip(&items) {
        match res {
            Ok(()) => {
                run.items += 1;
                run.bytes += item.bytes;
            }
            Err(_) => run.failed += 1,
        }
    }
    add_freed(run.bytes, run.items as u64);
    record(&run);
    run
}

/// Entry point for `tidydeps --auto-clean` (what the OS scheduler launches).
pub fn scheduled_entry(force: bool) {
    let s = load();
    if !s.enabled && !force {
        return;
    }
    let recent = history().iter().find(|r| r.scheduled).is_some_and(|r| time::now_unix().saturating_sub(r.at) < MIN_GAP_SECS);
    if recent && !force {
        return;
    }
    let r = run(&s, true);
    println!(
        "auto-clean: {} items, {} cleared, {} failed{}",
        r.items,
        scanner::fmt_bytes(r.bytes),
        r.failed,
        r.note.map(|n| format!(" ({n})")).unwrap_or_default()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(cat: Category, risk: Risk, idle: Option<u64>, path: &str) -> Item {
        Item {
            path: PathBuf::from(path),
            label: "x".into(),
            ecosystem: "Node.js",
            category: cat,
            risk,
            bytes: 10,
            files: 1,
            idle_days: idle,
            suggested: false,
            reason: String::new(),
            cleaner: Default::default(),
            uncommitted: false,
        }
    }

    /// The whole path of a scheduled run on real folders: scan, choose, delete.
    #[test]
    fn clears_only_old_safe_folders() {
        let root = std::env::temp_dir().join(format!("tidydeps-auto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let put = |p: PathBuf, bytes: usize| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, vec![0u8; bytes]).unwrap();
        };
        for (name, days) in [("old", 90), ("active", 2), ("kept", 90)] {
            let app = root.join(name);
            put(app.join("package.json"), 2);
            put(app.join("src").join("main.js"), 2 << 20);
            put(app.join("node_modules").join("a.bin"), 2 << 20);
            put(app.join("dist").join("bundle.js"), 2 << 20); // could be hand-made: never automatic
            let line = format!("{} {} Dev <dev@example.com> {} +0000\tcommit: x\n", "0".repeat(40), "1".repeat(40), time::now_unix() - days * 86_400);
            put(app.join(".git").join("logs").join("HEAD"), 0);
            std::fs::write(app.join(".git").join("logs").join("HEAD"), line).unwrap();
        }
        put(root.join("no-manifest").join("node_modules").join("a.bin"), 2 << 20);
        let s = Settings { folders: vec![root.clone()], keep: vec![root.join("kept")], ..Default::default() };

        let picked = candidates(&s);
        assert_eq!(picked.iter().map(|i| i.path.clone()).collect::<Vec<_>>(), [root.join("old").join("node_modules")]);
        assert!(scanner::clean(&picked, DeleteMode::Permanent).iter().all(Result::is_ok));

        assert!(!root.join("old/node_modules").exists());
        for left in ["old/src/main.js", "old/dist/bundle.js", "old/package.json", "old/.git/logs/HEAD", "active/node_modules/a.bin", "kept/node_modules/a.bin", "no-manifest/node_modules/a.bin"] {
            assert!(root.join(left).exists(), "{left} must stay");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn never_clean_ignores_letter_case_where_the_system_does() {
        let kept = |p: &str, k: &str| is_kept(Path::new(p), &[PathBuf::from(k)]);
        assert!(kept("/Work/App/node_modules", "/Work/App"));
        assert!(!kept("/Work/App2/node_modules", "/Work/App"), "a longer name is another folder");
        assert_eq!(kept("/work/app/node_modules", "/Work/App"), cfg!(any(windows, target_os = "macos")));
    }

    #[test]
    fn never_clean_protects_a_folder_inside_the_item() {
        // Clearing `target` would take `target/data` with it.
        assert!(is_kept(Path::new("/w/app/target"), &[PathBuf::from("/w/app/target/data")]));
    }

    #[test]
    fn never_clean_holds_for_relative_folders() {
        let rel = Path::new("target").join(format!("keep-test-{}", std::process::id()));
        let app = rel.join("app");
        std::fs::create_dir_all(app.join("node_modules")).unwrap();
        // Its own valid, clean repository: this folder is inside TidyDeps' own checkout.
        for d in ["logs", "objects", "refs", "info"] {
            std::fs::create_dir_all(app.join(".git").join(d)).unwrap();
        }
        std::fs::write(app.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(app.join(".git").join("info").join("exclude"), "*\n").unwrap();
        std::fs::write(app.join("package.json"), "{}").unwrap();
        std::fs::write(app.join("node_modules").join("a.bin"), vec![0u8; 2 << 20]).unwrap();
        let line = format!("{} {} Dev <dev@example.com> {} +0000\tcommit: x\n", "0".repeat(40), "1".repeat(40), time::now_unix() - 90 * 86_400);
        std::fs::write(app.join(".git").join("logs").join("HEAD"), line).unwrap();
        let mut s = Settings { folders: vec![rel.clone()], ..Default::default() };
        let before = candidates(&s).len();
        s.keep = vec![std::env::current_dir().unwrap().join(&app)];
        let after = candidates(&s).len();
        std::fs::remove_dir_all(&rel).unwrap();
        assert_eq!((before, after), (1, 0));
    }

    #[test]
    fn risky_settings_are_off_by_default() {
        let s = Settings::default();
        assert!(!s.enabled && !s.permanent && !s.installers);
        // A settings file from an older version, or a damaged one, falls back to the same.
        assert_eq!(serde_json::from_str::<Settings>("{}").unwrap(), s);
    }

    #[test]
    fn rounded_sizes() {
        assert_eq!(rounded_size(212 << 30), "212 GB");
        assert_eq!(rounded_size((84 << 30) / 10), "8.4 GB");
        assert_eq!(rounded_size(640 << 20), "640 MB");
    }

    #[test]
    fn eligibility_rules() {
        let mut s = Settings::default(); // 30 days, deps/builds/caches
        assert!(eligible(&item(Category::Dependencies, Risk::Safe, Some(31), "/p/a/node_modules"), &s));
        assert!(!eligible(&item(Category::Dependencies, Risk::Safe, Some(12), "/p/a/node_modules"), &s), "too recent");
        assert!(!eligible(&item(Category::BuildOutput, Risk::Review, Some(400), "/p/a/dist"), &s), "review items never");
        assert!(!eligible(&item(Category::GlobalCache, Risk::Safe, None, "/h/.npm"), &s), "unknown idle never");
        assert!(!eligible(&item(Category::Docker, Risk::Safe, Some(400), "docker:/build-cache"), &s), "tools never");
        let mut dirty = item(Category::Dependencies, Risk::Safe, Some(400), "/p/c/node_modules");
        dirty.uncommitted = true;
        assert!(!eligible(&dirty, &s), "uncommitted changes never");
        assert!(!eligible(&item(Category::Installer, Risk::Safe, Some(90), "/h/Downloads/x.dmg"), &s), "installers off by default");
        s.days = 7;
        assert!(eligible(&item(Category::Dependencies, Risk::Safe, Some(12), "/p/a/node_modules"), &s));
        s.keep.push(PathBuf::from("/p/a"));
        assert!(!eligible(&item(Category::Dependencies, Risk::Safe, Some(12), "/p/a/node_modules"), &s), "kept");
        s.deps = false;
        assert!(!eligible(&item(Category::Dependencies, Risk::Safe, Some(99), "/p/b/node_modules"), &s));
    }
}
