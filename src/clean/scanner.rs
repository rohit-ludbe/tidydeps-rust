//! Filesystem scanner and deleter. Pure std + a few crates, no UI code,
//! so it can be tested headless (`tidydeps --scan <dir>`).

use crate::clean::rules::{self, Category, Risk};
use std::fs;
use std::path::{Path, PathBuf};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// Project items smaller than this are not worth listing.
const MIN_PROJECT_BYTES: u64 = 1024 * 1024;
const IDLE_DAYS_SUGGEST: u64 = 30;
const INSTALLER_DAYS_SUGGEST: u64 = 14;

#[derive(Clone, Debug)]
pub struct Volume {
    pub mount: PathBuf,
    pub name: String,
    pub external: bool,
    pub total: u64,
    pub free: u64,
}

/// Every mounted drive: internal, external, USB, SD cards.
pub fn volumes() -> Vec<Volume> {
    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else {
        return fallback_volumes();
    };
    let mut out: Vec<Volume> = Vec::new();
    for d in &disks {
        let mount = d.mount_point().to_path_buf();
        let m = mount.to_string_lossy();
        if d.total_space() == 0 {
            continue;
        }
        // macOS exposes the sealed system + data volumes separately; "/" covers them.
        if cfg!(target_os = "macos") && (m.starts_with("/System/Volumes") || m.starts_with("/private/")) {
            continue;
        }
        if cfg!(target_os = "linux") && !linux_real_disk(&m, &d.file_system().to_string_lossy()) {
            continue;
        }
        if out.iter().any(|v| v.mount == mount) {
            continue;
        }
        let external = d.is_removable()
            || (cfg!(target_os = "macos") && m.starts_with("/Volumes/"))
            || (cfg!(target_os = "linux") && ["/media/", "/run/media/", "/mnt/"].iter().any(|p| m.starts_with(p)));
        let mut name = d.name().to_string_lossy().to_string();
        if name.is_empty() {
            name = if external { "External".into() } else { "Local disk".into() };
        }
        out.push(Volume { mount, name, external, total: d.total_space(), free: d.available_space() });
    }
    out.sort_by(|a, b| a.external.cmp(&b.external).then(a.mount.cmp(&b.mount)));
    if out.is_empty() { fallback_volumes() } else { out }
}

/// Linux lists every mount: keep real filesystems people store projects on.
fn linux_real_disk(mount: &str, fs: &str) -> bool {
    const PSEUDO_FS: &[&str] = &["tmpfs", "devtmpfs", "squashfs", "overlay", "ramfs", "efivarfs", "vfat", "iso9660", "fuse.snapfuse", "nsfs", "autofs"];
    const SYSTEM: &[&str] = &["/boot", "/snap", "/var/snap", "/var/lib/docker", "/var/lib/snapd", "/proc", "/sys", "/dev", "/run", "/tmp"];
    if PSEUDO_FS.contains(&fs) {
        // FAT is fine on a USB stick, not as the EFI partition.
        return fs == "vfat" && !mount.starts_with("/boot");
    }
    let under = |p: &&str| mount == *p || mount.starts_with(&format!("{p}/"));
    mount.starts_with("/run/media/") || !SYSTEM.iter().any(under)
}

/// If disk enumeration fails: drive letters on Windows, "/" + /Volumes/* elsewhere.
fn fallback_volumes() -> Vec<Volume> {
    let mut mounts: Vec<(PathBuf, bool)> = Vec::new();
    if cfg!(windows) {
        for l in b'A'..=b'Z' {
            let p = PathBuf::from(format!("{}:\\", l as char));
            if p.exists() {
                mounts.push((p, l != b'C'));
            }
        }
    } else {
        mounts.push((PathBuf::from("/"), false));
        for base in ["/Volumes", "/media", "/mnt"] {
            if let Ok(rd) = fs::read_dir(base) {
                for e in rd.flatten() {
                    if e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()) {
                        mounts.push((e.path(), true));
                    }
                }
            }
        }
    }
    mounts
        .into_iter()
        .map(|(mount, external)| Volume {
            name: if external { "External".into() } else { "Local disk".into() },
            mount,
            external,
            total: 0,
            free: 0,
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Item {
    pub path: PathBuf,
    pub label: String,
    pub ecosystem: &'static str,
    pub category: Category,
    pub risk: Risk,
    pub bytes: u64,
    pub files: u64,
    pub idle_days: Option<u64>,
    pub suggested: bool,
    pub reason: String,
    /// How it's removed.
    pub cleaner: Cleaner,
    /// The project's git repo has uncommitted changes: never pre-selected or auto-cleaned.
    pub uncommitted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cleaner {
    /// Delete the item's path, plus these companion paths (trash or permanent).
    Files(Vec<PathBuf>),
    /// Run the tool's own cleanup (program + args). Can't go to the Trash.
    Command(Vec<String>),
}

impl Default for Cleaner {
    fn default() -> Self {
        Cleaner::Files(Vec::new())
    }
}

impl Item {
    /// The cleanup command, for display, if this item isn't removed as files.
    pub fn command_text(&self) -> Option<String> {
        match &self.cleaner {
            Cleaner::Command(cmd) => {
                let prog = Path::new(&cmd[0]).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                Some(std::iter::once(prog).chain(cmd[1..].iter().cloned()).collect::<Vec<_>>().join(" "))
            }
            Cleaner::Files(_) => None,
        }
    }
}

#[derive(Default)]
pub struct Progress {
    /// New items since the UI last drained them.
    pub items: Vec<Item>,
    pub current: String,
    pub dirs_seen: u64,
    pub workers_left: usize,
    pub finished: bool,
}

#[derive(Clone)]
pub struct ScanHandle {
    pub progress: Arc<Mutex<Progress>>,
    pub cancel: Arc<AtomicBool>,
}

impl ScanHandle {
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Folders to scan as full paths, each once. The "Never clean" list and the shared caches hold
/// full paths, so a relative root ("." in a terminal) would slip past both. For the same reason
/// a folder keeps the name it was given, not the one its links lead to (/var is /private/var on macOS).
fn full_roots(roots: Vec<PathBuf>) -> Vec<PathBuf> {
    use std::path::Component;
    let mut out: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    for r in roots {
        let full = std::path::absolute(&r).unwrap_or(r);
        let real = fs::canonicalize(&full).ok();
        let mut plain = PathBuf::new();
        for c in full.components() {
            if c == Component::ParentDir { plain.pop(); } else { plain.push(c); }
        }
        // Unix keeps "..", because it can cross a link: then dropping it names another folder.
        let crossed = full.components().any(|c| c == Component::ParentDir) && fs::canonicalize(&plain).ok() != real;
        let full = if crossed { real.clone().unwrap_or(full) } else { plain };
        if !out.iter().any(|(o, o_real)| rules::same_path(o, &full) || real.is_some() && *o_real == real) {
            out.push((full, real));
        }
    }
    out.into_iter().map(|(full, _)| full).collect()
}

/// Start scanning. `roots` are walked for project folders, and shared caches inside them are
/// listed whole; if `system_wide` is set, every shared cache and old installers are checked too.
pub fn start(roots: Vec<PathBuf>, system_wide: bool) -> ScanHandle {
    let handle = ScanHandle {
        progress: Arc::new(Mutex::new(Progress::default())),
        cancel: Arc::new(AtomicBool::new(false)),
    };
    let roots = full_roots(roots);
    // Shared caches are one item each: the walk stays out of them.
    let caches: Arc<Vec<rules::GlobalCache>> = Arc::new(rules::global_caches());
    let inside = |c: &rules::GlobalCache| roots.iter().any(|r| rules::within(&c.path, r));
    let wanted: Vec<usize> = (0..caches.len()).filter(|&i| system_wide || inside(&caches[i])).collect();
    let with_caches = system_wide || !wanted.is_empty();
    let workers = roots.len() + usize::from(with_caches);
    handle.progress.lock().unwrap().workers_left = workers;
    if workers == 0 {
        handle.progress.lock().unwrap().finished = true;
    }

    // Other mount points must not be re-walked from "/" (they get their own thread).
    let all_roots: Arc<Vec<PathBuf>> = Arc::new(roots.clone());
    for root in roots {
        let h = handle.clone();
        let (all, caches) = (all_roots.clone(), caches.clone());
        std::thread::spawn(move || {
            walk_projects(&root, &all, &caches, &h);
            worker_done(&h);
        });
    }
    if with_caches {
        let h = handle.clone();
        std::thread::spawn(move || {
            scan_globals(wanted.iter().map(|&i| &caches[i]), &h);
            if system_wide {
                scan_installers(&h);
            }
            if system_wide && !h.cancel.load(Ordering::Relaxed) {
                h.progress.lock().unwrap().current = "Docker, simulators and toolchains".into();
                for item in crate::clean::tools::scan(&h.cancel) {
                    push(&h, item);
                }
            }
            worker_done(&h);
        });
    }
    handle
}

fn worker_done(h: &ScanHandle) {
    let mut p = h.progress.lock().unwrap();
    p.workers_left = p.workers_left.saturating_sub(1);
    if p.workers_left == 0 {
        p.finished = true;
        p.current.clear();
    }
}

fn push(h: &ScanHandle, item: Item) {
    h.progress.lock().unwrap().items.push(item);
}

fn walk_projects(root: &Path, all_roots: &[PathBuf], caches: &[rules::GlobalCache], h: &ScanHandle) {
    if caches.iter().any(|c| rules::within(root, &c.path)) {
        return;
    }
    let mut git = Git::default();
    let mut stack = vec![root.to_path_buf()];
    let mut seen: u64 = 0;
    while let Some(dir) = stack.pop() {
        if h.cancel.load(Ordering::Relaxed) {
            return;
        }
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        let mut subdirs: Vec<(String, PathBuf)> = Vec::new();
        let mut listing: Vec<String> = Vec::new();
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            // file_type() does not follow links; junctions count as links on Windows.
            if let Ok(ft) = e.file_type() {
                if ft.is_dir() && !ft.is_symlink() {
                    subdirs.push((name.clone(), e.path()));
                }
            }
            listing.push(name);
        }

        seen += 1;
        if seen % 256 == 0 {
            let mut p = h.progress.lock().unwrap();
            p.dirs_seen += 256;
            p.current = dir.to_string_lossy().to_string();
        }

        for (name, path) in subdirs {
            if path != root && all_roots.iter().any(|r| rules::same_path(r, &path)) || caches.iter().any(|c| rules::same_path(&c.path, &path)) {
                continue;
            }
            if let Some(rule) = match_rule(&dir, &name, &path, &listing) {
                let (bytes, files) = dir_size(&path, &h.cancel);
                if bytes < MIN_PROJECT_BYTES {
                    continue;
                }
                // Git activity (last commit, checkout or pull) beats file dates: editors and
                // tools touch files without real work happening.
                let repo = git.repo_of(&dir);
                let git_idle = repo.as_ref().and_then(|r| git.last_activity_days(r));
                let idle = git_idle.or_else(|| project_idle_days(&dir, &name));
                let app = rules::app_owned(&path);
                let risk = if app { Risk::Review } else { rule.risk };
                let (mut suggested, mut reason) = suggest_project(rule.category, risk, idle, rule.ecosystem, git_idle.is_some());
                if app {
                    reason = "Review: part of an installed app, which may stop working without it".into();
                }
                // Only ask git for status when it matters: an item we'd otherwise pre-select.
                let uncommitted = suggested && repo.as_ref().is_some_and(|r| git.is_dirty(r));
                if uncommitted {
                    suggested = false;
                    reason = "Repo has uncommitted changes; left unselected".into();
                }
                push(h, Item {
                    path,
                    label: name,
                    ecosystem: rule.ecosystem,
                    category: rule.category,
                    risk,
                    bytes,
                    files,
                    idle_days: idle,
                    suggested,
                    reason,
                    cleaner: Cleaner::default(),
                    uncommitted,
                });
                continue; // never descend into a matched folder
            }
            if name.starts_with('.') || rules::skip_dir(&name, &path) {
                continue;
            }
            stack.push(path);
        }
    }
}

pub(crate) fn match_rule(
    parent: &Path,
    name: &str,
    path: &Path,
    listing: &[String],
) -> Option<&'static rules::ProjectRule> {
    rules::PROJECT_RULES.iter().find(|r| {
        rules::name_matches(r.dir, name)
            && rules::has_any_marker(parent, r.sibling_any, listing)
            && r.inside_all.iter().all(|m| path.join(m).exists())
    })
}

fn suggest_project(cat: Category, risk: Risk, idle: Option<u64>, eco: &str, from_git: bool) -> (bool, String) {
    let idle_d = idle.unwrap_or(0);
    let what = if from_git { "No commits for" } else { "Project idle" };
    match risk {
        Risk::Review => (false, format!("Review: {eco} output; check before clearing")),
        Risk::Safe if idle_d >= IDLE_DAYS_SUGGEST => (true, format!("{what} {idle_d} days; regenerates on next build")),
        Risk::Safe if cat == Category::Cache && idle_d >= 7 => (true, "Cache; rebuilt automatically".into()),
        Risk::Safe if from_git => (false, format!("Active repo (last git activity {idle_d}d ago)")),
        Risk::Safe => (false, format!("Active project (touched {idle_d}d ago)")),
    }
}

/// Per-scan git lookups, cached by repo so a monorepo is read once.
#[derive(Default)]
struct Git {
    /// Folder → repo's git dir (None: not in a repo).
    repos: HashMap<PathBuf, Option<PathBuf>>,
    activity: HashMap<PathBuf, Option<u64>>,
    dirty: HashMap<PathBuf, bool>,
    bin: Option<Option<PathBuf>>,
}

impl Git {
    /// The git dir of the repo containing `dir` (walks up at most 8 levels).
    fn repo_of(&mut self, dir: &Path) -> Option<PathBuf> {
        if let Some(r) = self.repos.get(dir) {
            return r.clone();
        }
        let mut found = None;
        for d in dir.ancestors().take(8) {
            let dot = d.join(".git");
            if dot.is_dir() {
                found = Some(dot);
                break;
            }
            // Worktrees and submodules: ".git" is a file pointing at the real git dir.
            if let Ok(s) = fs::read_to_string(&dot) {
                if let Some(p) = s.trim().strip_prefix("gitdir:") {
                    let p = PathBuf::from(p.trim());
                    found = Some(if p.is_absolute() { p } else { d.join(p) });
                }
                break;
            }
        }
        self.repos.insert(dir.to_path_buf(), found.clone());
        found
    }

    /// Days since the newest entry in the HEAD reflog (commits, checkouts, pulls).
    fn last_activity_days(&mut self, git_dir: &Path) -> Option<u64> {
        if let Some(v) = self.activity.get(git_dir) {
            return *v;
        }
        let v = last_reflog_unix(&git_dir.join("logs/HEAD")).map(|t| {
            let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs();
            now.saturating_sub(t) / 86_400
        });
        self.activity.insert(git_dir.to_path_buf(), v);
        v
    }

    /// `git status` reports tracked changes. Unknown (no git, timeout) counts as clean.
    fn is_dirty(&mut self, git_dir: &Path) -> bool {
        if let Some(v) = self.dirty.get(git_dir) {
            return *v;
        }
        let bin = self.bin.get_or_insert_with(|| crate::clean::tools::find("git")).clone();
        let work_tree = worktree_of(git_dir);
        let dirty = match (bin, work_tree) {
            (Some(bin), Some(wt)) => {
                let wt = wt.to_string_lossy().to_string();
                crate::clean::tools::run(&bin, &["-C", &wt, "status", "--porcelain", "--untracked-files=no"], Duration::from_secs(5))
                    .is_some_and(|(ok, out)| ok && !out.trim().is_empty())
            }
            _ => false,
        };
        self.dirty.insert(git_dir.to_path_buf(), dirty);
        dirty
    }
}

/// The working tree for a git dir: "<repo>/.git" → "<repo>"; worktrees record theirs in `gitdir`.
fn worktree_of(git_dir: &Path) -> Option<PathBuf> {
    if git_dir.file_name().is_some_and(|n| n == ".git") {
        return git_dir.parent().map(Path::to_path_buf);
    }
    let s = fs::read_to_string(git_dir.join("gitdir")).ok()?;
    Path::new(s.trim()).parent().map(Path::to_path_buf)
}

/// Timestamp of the last line of a reflog ("<old> <new> Name <mail> <unix> <tz>\tmsg").
/// Reads only the tail, since reflogs of old repos can be large.
fn last_reflog_unix(path: &Path) -> Option<u64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(4096))).ok()?;
    let mut buf = String::new();
    f.read_to_string(&mut buf).ok()?;
    let line = buf.lines().rev().find(|l| !l.trim().is_empty())?;
    let head = line.split('\t').next()?;
    let mut parts = head.rsplitn(3, ' ');
    let _tz = parts.next()?;
    parts.next()?.parse().ok()
}

/// Days since work happened in a project: Git activity if it's a repo, else file dates.
pub(crate) fn project_idle(project: &Path) -> Option<u64> {
    Git::default().last_activity_days(&project.join(".git")).or_else(|| project_idle_days(project, ""))
}

/// Days since anything at the project's top level (other than the matched folder) changed.
fn project_idle_days(project: &Path, matched: &str) -> Option<u64> {
    let mut newest: Option<SystemTime> = None;
    for e in fs::read_dir(project).ok()?.flatten() {
        if e.file_name().to_string_lossy() == matched {
            continue;
        }
        if let Ok(t) = e.metadata().and_then(|m| m.modified()) {
            newest = Some(newest.map_or(t, |n| n.max(t)));
        }
    }
    let age = SystemTime::now().duration_since(newest?).unwrap_or(Duration::ZERO);
    Some(age.as_secs() / 86_400)
}

/// Total size + file count, not following links.
pub fn dir_size(path: &Path, cancel: &AtomicBool) -> (u64, u64) {
    let mut bytes = 0u64;
    let mut files = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(d) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(e.path());
            } else if let Ok(m) = e.metadata() {
                bytes += m.len();
                files += 1;
            }
        }
    }
    (bytes, files)
}

fn scan_globals<'a>(caches: impl Iterator<Item = &'a rules::GlobalCache>, h: &ScanHandle) {
    for g in caches {
        if h.cancel.load(Ordering::Relaxed) {
            return;
        }
        h.progress.lock().unwrap().current = g.path.to_string_lossy().to_string();
        let (bytes, files) = dir_size(&g.path, &h.cancel);
        if bytes == 0 {
            continue;
        }
        let (suggested, reason) = match g.risk {
            Risk::Safe => (true, "Global cache; re-downloads on demand".to_string()),
            Risk::Review => (false, "Review: may hold debug symbols for shipped builds".to_string()),
        };
        push(h, Item {
            label: g.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            path: g.path.clone(),
            ecosystem: g.ecosystem,
            category: Category::GlobalCache,
            risk: g.risk,
            bytes,
            files,
            idle_days: None,
            suggested,
            reason,
            cleaner: Cleaner::default(),
            uncommitted: false,
        });
    }
}

fn scan_installers(h: &ScanHandle) {
    for dir in rules::installer_dirs() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let path = e.path();
            let Some(ext) = path.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()) else { continue };
            if !rules::INSTALLER_EXTS.contains(&ext.as_str()) {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            if !m.is_file() {
                continue;
            }
            let age = m
                .modified()
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .map(|d| d.as_secs() / 86_400);
            // A bare .exe/.iso may be a portable app or a disk image you still use.
            let risk = if ext == "exe" || ext == "iso" { Risk::Review } else { Risk::Safe };
            let old = age.unwrap_or(0) >= INSTALLER_DAYS_SUGGEST;
            let (suggested, reason) = match (risk, old) {
                (Risk::Safe, true) => (true, format!("Installer downloaded {}d ago; app is likely installed", age.unwrap_or(0))),
                (Risk::Safe, false) => (false, "Recent download".into()),
                (Risk::Review, _) => (false, "Review: could be a portable app".into()),
            };
            push(h, Item {
                label: e.file_name().to_string_lossy().to_string(),
                path,
                ecosystem: "Installer",
                category: Category::Installer,
                risk,
                bytes: m.len(),
                files: 1,
                idle_days: age,
                suggested,
                reason,
                cleaner: Cleaner::default(),
                uncommitted: false,
            });
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeleteMode {
    /// Recycle Bin / Trash: recoverable.
    Trash,
    Permanent,
}

/// Delete each path; returns per-path result. Never follows links outward:
/// `remove_dir_all` removes links themselves, not their targets.
pub fn delete(paths: &[PathBuf], mode: DeleteMode) -> Vec<(PathBuf, Result<(), String>)> {
    paths
        .iter()
        .map(|p| {
            let r = match mode {
                DeleteMode::Trash => trash::delete(p).map_err(|e| e.to_string()),
                DeleteMode::Permanent => remove_permanent(p),
            };
            (p.clone(), r)
        })
        .collect()
}

/// Clean each item its own way: files (plus companions) to the Trash or deleted,
/// or the tool's cleanup command. Returns one result per item.
pub fn clean(items: &[Item], mode: DeleteMode) -> Vec<Result<(), String>> {
    items
        .iter()
        .map(|it| match &it.cleaner {
            Cleaner::Files(extra) => {
                let r = delete(std::slice::from_ref(&it.path), mode).remove(0).1;
                if r.is_ok() {
                    // Companions (e.g. an emulator's .ini) are small; a missing one is fine.
                    for p in extra.iter().filter(|p| p.exists()) {
                        let _ = delete(std::slice::from_ref(p), mode);
                    }
                }
                r
            }
            Cleaner::Command(cmd) => {
                let args: Vec<&str> = cmd[1..].iter().map(String::as_str).collect();
                match crate::clean::tools::run(Path::new(&cmd[0]), &args, Duration::from_secs(600)) {
                    Some((true, _)) => Ok(()),
                    Some((false, out)) => Err(out.lines().find(|l| !l.trim().is_empty()).unwrap_or("command failed").trim().to_string()),
                    None => Err(format!("couldn't run {}", it.command_text().unwrap_or_default())),
                }
            }
        })
        .collect()
}

fn remove_permanent(p: &Path) -> Result<(), String> {
    let first = if p.is_dir() { fs::remove_dir_all(p) } else { fs::remove_file(p) };
    match first {
        Ok(()) => Ok(()),
        Err(_) if p.is_dir() => {
            // Read-only files (common on Windows) block deletion: clear the flag and retry.
            clear_readonly(p);
            fs::remove_dir_all(p).map_err(|e| e.to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}

fn clear_readonly(root: &Path) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(e.path());
            } else if let Ok(m) = e.metadata() {
                let mut perm = m.permissions();
                if perm.readonly() {
                    #[allow(clippy::permissions_set_readonly_false)]
                    perm.set_readonly(false);
                    let _ = fs::set_permissions(e.path(), perm);
                }
            }
        }
    }
}

pub fn fmt_bytes(b: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{b} B") } else { format!("{v:.2} {}", U[i]) }
}

#[cfg(test)]
mod tests {

    #[test]
    fn linux_disk_filter() {
        assert!(linux_real_disk("/", "ext4"));
        assert!(linux_real_disk("/home", "btrfs"));
        assert!(linux_real_disk("/media/me/USB", "vfat"));
        assert!(linux_real_disk("/run/media/me/Data", "ntfs3"));
        assert!(!linux_real_disk("/boot/efi", "vfat"));
        assert!(!linux_real_disk("/snap/core22/1380", "squashfs"));
        assert!(!linux_real_disk("/run/user/1000", "tmpfs"));
        assert!(!linux_real_disk("/var/snap/x", "ext4"));
        assert!(!linux_real_disk("/boot", "ext4"));
    }

    use super::*;

    fn fixture(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tidydeps-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn blob(dir: &Path, bytes: usize) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("blob.bin"), vec![0u8; bytes]).unwrap();
    }

    fn scan(root: &Path) -> Vec<Item> {
        let h = start(vec![root.to_path_buf()], false);
        let mut out = Vec::new();
        loop {
            std::thread::sleep(Duration::from_millis(20));
            let mut p = h.progress.lock().unwrap();
            out.append(&mut p.items);
            if p.finished {
                return out;
            }
        }
    }

    #[test]
    fn markers_gate_matches() {
        let root = fixture("markers");
        fs::write(root.join("package.json"), "{}").unwrap();
        blob(&root.join("node_modules/a"), 2 << 20);
        blob(&root.join("loose/node_modules"), 2 << 20); // no package.json next to it
        blob(&root.join("loose/target"), 2 << 20); // no Cargo.toml
        let items = scan(&root);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].label, "node_modules");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn walk_stays_out_of_shared_caches() {
        let root = fixture("caches");
        let cache = root.join("Yarn").join("Cache");
        for dir in [cache.join("v6/pkg"), root.join("app")] {
            blob(&dir.join("node_modules/a"), 2 << 20);
            fs::write(dir.join("package.json"), "{}").unwrap();
        }
        let walk = |from: &Path| {
            let h = ScanHandle { progress: Arc::default(), cancel: Arc::default() };
            let caches = [rules::GlobalCache { path: cache.clone(), ecosystem: "Yarn cache", risk: Risk::Safe }];
            walk_projects(from, &[], &caches, &h);
            scan_globals(caches.iter(), &h);
            std::mem::take(&mut h.progress.lock().unwrap().items)
        };
        let found: Vec<PathBuf> = walk(&root).into_iter().map(|i| i.path).collect();
        assert_eq!(found, [root.join("app").join("node_modules"), cache.clone()]);
        assert_eq!(walk(&cache).len(), 1, "a scan of the cache itself lists it whole");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parts_of_installed_apps_need_a_look() {
        let p = |parts: &[&str]| parts.iter().collect::<PathBuf>();
        assert!(rules::app_owned(&p(&["C", "Users", "me", "AppData", "Local", "Zed", "copilot", "node_modules"])));
        assert!(!rules::app_owned(&p(&["D", "codes", "AppDataViewer", "node_modules"])));
        #[cfg(windows)]
        assert!(rules::app_owned(&p(&["c", "users", "me", "appdata", "local", "zed", "node_modules"])));
        assert!(!rules::app_owned(&std::env::temp_dir().join("x").join("node_modules")));
    }

    #[test]
    fn small_items_hidden_and_no_descent() {
        let root = fixture("small");
        fs::write(root.join("Cargo.toml"), "").unwrap();
        blob(&root.join("target"), 10); // under 1 MB
        fs::write(root.join("package.json"), "{}").unwrap();
        blob(&root.join("node_modules/pkg/node_modules"), 2 << 20);
        fs::write(root.join("node_modules/pkg/package.json"), "{}").unwrap();
        let items = scan(&root);
        assert_eq!(items.len(), 1, "nested node_modules must not be listed separately: {items:?}");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn permanent_delete_handles_readonly() {
        let root = fixture("delete");
        let target = root.join("target");
        blob(&target.join("deep/er"), 100);
        let f = target.join("deep/er/blob.bin");
        let mut perm = fs::metadata(&f).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(&f, perm).unwrap();
        let r = delete(&[target.clone()], DeleteMode::Permanent);
        assert!(r[0].1.is_ok(), "{:?}", r[0].1);
        assert!(!target.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_reached_through_a_link_counts_once() {
        let root = fixture("links");
        fs::create_dir_all(root.join("real/app/sub")).unwrap();
        fs::create_dir_all(root.join("other")).unwrap();
        std::os::unix::fs::symlink(root.join("real"), root.join("link")).unwrap();
        std::os::unix::fs::symlink(root.join("real/app/sub"), root.join("other/sub")).unwrap();
        let app = root.join("link/app");
        // The first name given stays, so it still matches the "Never clean" list.
        assert_eq!(full_roots(vec![app.clone(), root.join("real/app"), app.join("sub/..")]), [app.clone()]);
        assert_eq!(full_roots(vec![app.join("sub/..")]), [app]);
        // ".." after a link leads to the parent of the link's target.
        assert_eq!(full_roots(vec![root.join("other/sub/..")]), [fs::canonicalize(root.join("real/app")).unwrap()]);
        assert_eq!(full_roots(vec![root.join("real"), root.join("other")]).len(), 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn trash_delete_moves_item() {
        let root = fixture("trash");
        let target = root.join("node_modules");
        blob(&target, 100);
        let r = delete(&[target.clone()], DeleteMode::Trash);
        assert!(r[0].1.is_ok(), "{:?}", r[0].1);
        assert!(!target.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn git_activity_sets_idle_and_reason() {
        let root = fixture("git");
        fs::write(root.join("package.json"), "{}").unwrap();
        blob(&root.join("node_modules/a"), 2 << 20);
        fs::create_dir_all(root.join(".git/logs")).unwrap();
        let old = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() - 90 * 86_400;
        let line = |t: u64| format!("{} {} Dev <dev@example.com> {t} +0000\tcommit: work\n", "0".repeat(40), "1".repeat(40));
        fs::write(root.join(".git/logs/HEAD"), line(old - 86_400) + &line(old)).unwrap();
        let items = scan(&root);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].idle_days, Some(90));
        assert!(items[0].reason.starts_with("No commits for 90 days"), "{}", items[0].reason);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reflog_tail() {
        let root = fixture("reflog");
        let p = root.join("HEAD");
        let mut s = String::new();
        for t in 0..400u64 {
            s += &format!("{} {} A B <a@b> {} -0700\tcheckout: moving\n", "0".repeat(40), "1".repeat(40), 1_700_000_000 + t);
        }
        fs::write(&p, s).unwrap();
        assert_eq!(last_reflog_unix(&p), Some(1_700_000_399));
        fs::remove_dir_all(root).unwrap();
    }
}
