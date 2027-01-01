//! Storage analyzer: what fills a drive or folder. One parallel walk builds a tree of
//! folder sizes; projects, copies of the same project and virtual disk files come out
//! of the same walk. Read-only: nothing here deletes anything.

use crate::clean::rules::{self, Risk};
use crate::clean::scanner;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Files at least this big get their own row; smaller ones are summed per folder.
const BIG_FILE: u64 = 4 << 20;
/// Two projects are copies when this share of their files match.
const SAME: f64 = 0.8;
const MIN_FILES_TO_COMPARE: usize = 5;
const MAX_FILES_TO_COMPARE: usize = 20_000;

pub struct Node {
    pub name: Box<str>,
    pub parent: u32,
    /// Everything below, on disk.
    pub bytes: u64,
    pub files: u64,
    pub children: Vec<u32>,
    /// Files directly inside that are too small for `Report::files`.
    pub small_bytes: u64,
    pub small_files: u64,
    /// Build output, dependencies or caches that TidyDeps can clear.
    pub junk: bool,
}

pub struct BigFile {
    pub node: u32,
    pub name: Box<str>,
    pub bytes: u64,
}

pub struct Project {
    pub node: u32,
    pub path: PathBuf,
    pub kind: &'static str,
    pub bytes: u64,
    /// The part that a rebuild or reinstall brings back.
    pub clearable: u64,
    pub idle_days: Option<u64>,
}

pub struct Copies {
    /// Indexes into `Report::projects` with the % of files shared with the first.
    /// The most recently used copy comes first.
    pub members: Vec<(usize, u8)>,
    /// Set when every copy has the same Git remote.
    pub remote: Option<String>,
    /// Size of every copy but the first.
    pub extra: u64,
}

pub struct VirtualDisk {
    pub path: PathBuf,
    pub bytes: u64,
    pub owner: &'static str,
}

pub struct Report {
    pub root: PathBuf,
    pub nodes: Vec<Node>,
    pub files: Vec<BigFile>,
    files_in: HashMap<u32, Vec<u32>>,
    /// Largest first.
    pub projects: Vec<Project>,
    pub copies: Vec<Copies>,
    pub disks: Vec<VirtualDisk>,
    /// Folders the OS wouldn't let us read.
    pub denied: u64,
    pub took: Duration,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Entry {
    Dir(u32),
    /// Index into `Report::files`.
    File(u32),
    /// The small files directly in this folder: count, bytes.
    Rest(u64, u64),
}

impl Report {
    pub fn path(&self, node: u32) -> PathBuf {
        let mut names = Vec::new();
        let mut n = node;
        while n != 0 {
            names.push(&*self.nodes[n as usize].name);
            n = self.nodes[n as usize].parent;
        }
        let mut p = self.root.clone();
        p.extend(names.into_iter().rev());
        p
    }

    /// What's directly in a folder, largest first.
    pub fn entries(&self, node: u32) -> Vec<(Entry, u64)> {
        let n = &self.nodes[node as usize];
        let mut v: Vec<(Entry, u64)> = n.children.iter().map(|&c| (Entry::Dir(c), self.nodes[c as usize].bytes)).collect();
        v.extend(self.files_in.get(&node).into_iter().flatten().map(|&f| (Entry::File(f), self.files[f as usize].bytes)));
        if n.small_files > 0 {
            v.push((Entry::Rest(n.small_files, n.small_bytes), n.small_bytes));
        }
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v
    }
}

#[derive(Default, Clone)]
pub struct Progress {
    pub folders: u64,
    pub files: u64,
    pub bytes: u64,
    pub current: String,
    /// The walk is over; projects are being compared.
    pub comparing: bool,
    pub report: Option<Arc<Report>>,
}

#[derive(Clone)]
pub struct Handle {
    pub progress: Arc<Mutex<Progress>>,
    pub cancel: Arc<AtomicBool>,
}

impl Handle {
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Analyze a drive or folder in the background. A stopped analysis never reports.
pub fn start(root: PathBuf) -> Handle {
    let h = Handle { progress: Arc::default(), cancel: Arc::default() };
    let out = h.clone();
    std::thread::spawn(move || {
        let r = analyze(root, &h);
        if !h.cancel.load(Ordering::Relaxed) {
            h.progress.lock().unwrap().report = Some(Arc::new(r));
        }
    });
    out
}

// ------------------------------------------------------------ the walk

struct Job {
    node: u32,
    path: PathBuf,
    /// Inside installed apps, caches or dependencies: sizes only, no projects.
    quiet: bool,
}

struct Candidate {
    node: u32,
    kind: &'static str,
    git: bool,
}

#[derive(Default)]
struct Found {
    nodes: Vec<Node>,
    files: Vec<BigFile>,
    candidates: Vec<Candidate>,
    disks: Vec<VirtualDisk>,
    denied: u64,
}

struct Queue {
    jobs: Vec<Job>,
    /// Queued plus being read; the walk is over at zero.
    open: usize,
}

struct Walk<'a> {
    h: &'a Handle,
    found: Mutex<Found>,
    queue: Mutex<Queue>,
    wake: Condvar,
    /// Other drives and pseudo filesystems mounted below the root.
    skip: Vec<PathBuf>,
    /// Folders that hold projects but never are one, whatever files lie in them.
    never: Vec<PathBuf>,
    /// Shared package caches, which TidyDeps can clear whole.
    caches: HashSet<PathBuf>,
    #[cfg(unix)]
    links: Mutex<HashSet<(u64, u64)>>,
}

fn analyze(root: PathBuf, h: &Handle) -> Report {
    let begun = Instant::now();
    let mut skip: Vec<PathBuf> = scanner::volumes().into_iter().map(|v| v.mount).filter(|m| *m != root).collect();
    if cfg!(unix) {
        skip.extend(["/proc", "/sys", "/dev", "/run", "/System/Volumes", "/Volumes"].map(PathBuf::from));
    }
    let home = dirs::home_dir();
    let never = [home.as_deref().and_then(Path::parent).map(Path::to_path_buf), home, dirs::desktop_dir(), dirs::document_dir(), dirs::download_dir()]
        .into_iter()
        .flatten()
        .collect();
    let first = Node { name: root.to_string_lossy().into(), parent: 0, bytes: 0, files: 0, children: Vec::new(), small_bytes: 0, small_files: 0, junk: false };
    let w = Walk {
        h,
        found: Mutex::new(Found { nodes: vec![first], ..Default::default() }),
        queue: Mutex::new(Queue { jobs: vec![Job { node: 0, path: root.clone(), quiet: false }], open: 1 }),
        wake: Condvar::new(),
        skip,
        never,
        caches: rules::global_caches().into_iter().filter(|c| c.risk == Risk::Safe).map(|c| c.path).collect(),
        #[cfg(unix)]
        links: Mutex::default(),
    };
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| w.work());
        }
    });
    h.progress.lock().unwrap().comparing = true;
    finish(root, w.found.into_inner().unwrap(), begun, &h.cancel)
}

impl Walk<'_> {
    fn stopped(&self) -> bool {
        self.h.cancel.load(Ordering::Relaxed)
    }

    fn work(&self) {
        loop {
            let job = {
                let mut q = self.queue.lock().unwrap();
                loop {
                    if q.open == 0 || self.stopped() {
                        return;
                    }
                    if let Some(j) = q.jobs.pop() {
                        break j;
                    }
                    q = self.wake.wait_timeout(q, Duration::from_millis(100)).unwrap().0;
                }
            };
            let next = self.read(&job);
            let mut q = self.queue.lock().unwrap();
            q.open = q.open + next.len() - 1;
            q.jobs.extend(next);
            self.wake.notify_all();
        }
    }

    /// Read one folder: record it, and return the folders inside.
    fn read(&self, job: &Job) -> Vec<Job> {
        let dir = &job.path;
        let Ok(rd) = fs::read_dir(dir) else {
            self.found.lock().unwrap().denied += 1;
            return Vec::new();
        };
        let mut listing = Vec::new();
        let mut subs: Vec<(String, PathBuf)> = Vec::new();
        let mut big = Vec::new();
        let mut disks = Vec::new();
        let (mut small_bytes, mut small_files, mut bytes, mut files) = (0u64, 0u64, 0u64, 0u64);
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if ft.is_dir() {
                subs.push((name.clone(), e.path()));
            } else if let Ok(m) = e.metadata() {
                let size = self.size_on_disk(&e, &m);
                bytes += size;
                files += 1;
                if size >= BIG_FILE {
                    if let Some(owner) = virtual_disk(&e.path(), &name) {
                        disks.push(VirtualDisk { path: e.path(), bytes: size, owner });
                    }
                    big.push((name.clone(), size));
                } else {
                    small_bytes += size;
                    small_files += 1;
                }
            }
            listing.push(name);
        }
        subs.retain(|(_, p)| !self.skip.contains(p));

        let is_root_of_drive = dir.parent().is_none();
        let kind = if job.quiet || is_root_of_drive || self.never.contains(dir) { None } else { project_kind(&listing) };
        let git = kind.is_some() && dir.join(".git").is_dir();

        // (name, path, junk, quiet), decided before taking the lock.
        let subs: Vec<(String, PathBuf, bool, bool)> = subs
            .into_iter()
            .map(|(name, path)| {
                let junk = self.caches.contains(&path)
                    || !job.quiet && !rules::app_owned(&path) && scanner::match_rule(dir, &name, &path, &listing).is_some_and(|r| r.risk == Risk::Safe);
                let quiet = job.quiet || junk || holds_no_projects(dir, &name, &path);
                (name, path, junk, quiet)
            })
            .collect();

        let mut next = Vec::with_capacity(subs.len());
        {
            let mut f = self.found.lock().unwrap();
            for (name, path, junk, quiet) in subs {
                let id = f.nodes.len() as u32;
                f.nodes.push(Node { name: name.into(), parent: job.node, bytes: 0, files: 0, children: Vec::new(), small_bytes: 0, small_files: 0, junk });
                next.push(Job { node: id, path, quiet });
            }
            f.files.extend(big.into_iter().map(|(name, bytes)| BigFile { node: job.node, name: name.into(), bytes }));
            f.disks.extend(disks);
            if let Some(kind) = kind {
                f.candidates.push(Candidate { node: job.node, kind, git });
            }
            let n = &mut f.nodes[job.node as usize];
            n.children = next.iter().map(|j| j.node).collect();
            (n.bytes, n.files, n.small_bytes, n.small_files) = (bytes, files, small_bytes, small_files);
        }
        let mut p = self.h.progress.lock().unwrap();
        p.folders += 1;
        p.files += files;
        p.bytes += bytes;
        if p.folders % 128 == 0 {
            p.current = dir.to_string_lossy().to_string();
        }
        next
    }

    /// Space the file takes on this disk: nothing for cloud files that aren't downloaded,
    /// the allocated part of sparse and compressed files.
    #[cfg(windows)]
    fn size_on_disk(&self, e: &fs::DirEntry, m: &fs::Metadata) -> u64 {
        use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCompressedFileSizeW(name: *const u16, high: *mut u32) -> u32;
        }
        const OFFLINE: u32 = 0x1000;
        const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
        const SPARSE_OR_COMPRESSED: u32 = 0x200 | 0x800;
        let a = m.file_attributes();
        if a & (OFFLINE | RECALL_ON_DATA_ACCESS) != 0 {
            return 0;
        }
        if a & SPARSE_OR_COMPRESSED != 0 {
            let name: Vec<u16> = e.path().as_os_str().encode_wide().chain([0]).collect();
            let mut high = 0u32;
            // SAFETY: `name` is NUL-terminated and both pointers outlive the call.
            let low = unsafe { GetCompressedFileSizeW(name.as_ptr(), &mut high) };
            if low != u32::MAX {
                return (high as u64) << 32 | low as u64;
            }
        }
        m.len()
    }

    /// Allocated blocks, with hard-linked files (pnpm, Time Machine) counted once.
    #[cfg(unix)]
    fn size_on_disk(&self, _: &fs::DirEntry, m: &fs::Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        if m.nlink() > 1 && !self.links.lock().unwrap().insert((m.dev(), m.ino())) {
            return 0;
        }
        m.blocks() * 512
    }
}

/// Folders whose contents belong to a tool or an app rather than to you.
fn holds_no_projects(parent: &Path, name: &str, path: &Path) -> bool {
    const NAMES: &[&str] = &["node_modules", "bower_components", "vendor", "Pods", "site-packages", "target", "third_party"];
    name.starts_with('.') || NAMES.contains(&name) || (name == "mod" && parent.file_name().is_some_and(|p| p == "pkg")) || rules::skip_dir(name, path)
}

/// What kind of project a folder is, from the names of the files in it.
fn project_kind(listing: &[String]) -> Option<&'static str> {
    const MARKERS: &[(&str, &str)] = &[
        ("ProjectSettings", "Unity"),
        ("*.uproject", "Unreal"),
        ("pubspec.yaml", "Flutter / Dart"),
        ("Cargo.toml", "Rust"),
        ("go.mod", "Go"),
        ("*.sln", ".NET"),
        ("*.csproj", ".NET"),
        ("*.xcodeproj", "Xcode"),
        ("Package.swift", "Swift"),
        ("pom.xml", "Maven"),
        ("build.gradle", "Gradle"),
        ("build.gradle.kts", "Gradle"),
        ("composer.json", "PHP"),
        ("Gemfile", "Ruby"),
        ("mix.exs", "Elixir"),
        ("build.zig", "Zig"),
        ("pyproject.toml", "Python"),
        ("requirements.txt", "Python"),
        ("setup.py", "Python"),
        ("package.json", "JavaScript"),
        ("CMakeLists.txt", "C / C++"),
        (".git", "Git repo"),
    ];
    MARKERS
        .iter()
        .find(|(m, _)| match m.strip_prefix("*.") {
            Some(ext) => listing.iter().any(|n| Path::new(n).extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))),
            None => listing.iter().any(|n| n == m),
        })
        .map(|(_, kind)| *kind)
}

/// Same check for a folder on disk.
pub fn project_kind_of(dir: &Path) -> Option<&'static str> {
    let listing: Vec<String> = fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    project_kind(&listing)
}

/// Is this a virtual machine or container disk, and whose?
fn virtual_disk(path: &Path, name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map(|x| x.1)?;
    if !matches!(ext, "vhdx" | "vhd" | "avhdx" | "vmdk" | "vdi" | "qcow2" | "qcow" | "hds") && lower != "docker.raw" {
        return None;
    }
    let p = path.to_string_lossy().to_ascii_lowercase();
    Some(if p.contains("docker") {
        "Docker Desktop"
    } else if lower == "ext4.vhdx" || p.contains("wsl") {
        "WSL"
    } else if p.contains(".android") || p.contains("system-images") {
        "Android emulator"
    } else {
        match ext {
            "vmdk" => "VMware",
            "vdi" => "VirtualBox",
            "hds" => "Parallels",
            "qcow2" | "qcow" => "QEMU",
            _ => "Virtual machine",
        }
    })
}

// ------------------------------------------------------------ the report

fn finish(root: PathBuf, f: Found, begun: Instant, cancel: &AtomicBool) -> Report {
    let Found { mut nodes, files, candidates, mut disks, denied } = f;
    // A folder is always recorded before what's inside it, so going backwards adds up.
    for i in (1..nodes.len()).rev() {
        let (parent, bytes, count) = (nodes[i].parent as usize, nodes[i].bytes, nodes[i].files);
        nodes[parent].bytes += bytes;
        nodes[parent].files += count;
    }
    let mut files_in: HashMap<u32, Vec<u32>> = HashMap::new();
    for (i, file) in files.iter().enumerate() {
        files_in.entry(file.node).or_default().push(i as u32);
    }
    disks.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    let mut r = Report { root, nodes, files, files_in, projects: Vec::new(), copies: Vec::new(), disks, denied, took: Duration::ZERO };

    let above = |r: &Report, node: u32| {
        let mut v = Vec::new();
        let mut n = node;
        while n != 0 {
            n = r.nodes[n as usize].parent;
            v.push(n);
        }
        v
    };
    let kept = top_projects(&candidates, |n| above(&r, n));
    let mut clearable: HashMap<u32, u64> = HashMap::new();
    for i in 0..r.nodes.len() as u32 {
        if r.nodes[i as usize].junk {
            for a in above(&r, i) {
                *clearable.entry(a).or_default() += r.nodes[i as usize].bytes;
            }
        }
    }
    for c in kept {
        if cancel.load(Ordering::Relaxed) {
            return r;
        }
        let path = r.path(c.node);
        r.projects.push(Project {
            node: c.node,
            kind: c.kind,
            bytes: r.nodes[c.node as usize].bytes,
            clearable: clearable.get(&c.node).copied().unwrap_or(0),
            idle_days: scanner::project_idle(&path),
            path,
        });
    }
    r.projects.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    r.copies = find_copies(&r.projects, cancel);
    r.took = begun.elapsed();
    r
}

/// Every Git repo is a project. Other projects count only at the top (not the packages of a
/// monorepo), and not when they merely hold repos.
fn top_projects(all: &[Candidate], above: impl Fn(u32) -> Vec<u32>) -> Vec<&Candidate> {
    let holds_repo: HashSet<u32> = all.iter().filter(|c| c.git).flat_map(|c| above(c.node)).collect();
    let mut sorted: Vec<&Candidate> = all.iter().collect();
    sorted.sort_by_key(|c| c.node); // parents first
    let mut kept: HashSet<u32> = HashSet::new();
    sorted.retain(|c| {
        let keep = c.git || (!holds_repo.contains(&c.node) && !above(c.node).iter().any(|a| kept.contains(a)));
        if keep {
            kept.insert(c.node);
        }
        keep
    });
    sorted
}

/// Source files as hashes of relative path + size, leaving out Git data, build output,
/// dependencies and other projects inside.
fn fingerprint(root: &Path, others: &HashSet<&Path>, cancel: &AtomicBool) -> HashSet<u64> {
    let mut out = HashSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) || out.len() >= MAX_FILES_TO_COMPARE {
            break;
        }
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        let entries: Vec<_> = rd.flatten().filter_map(|e| Some((e.file_name().to_string_lossy().to_string(), e.file_type().ok()?, e))).collect();
        let listing: Vec<String> = entries.iter().map(|e| e.0.clone()).collect();
        for (name, ft, e) in &entries {
            let path = e.path();
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if !holds_no_projects(&dir, name, &path) && !others.contains(path.as_path()) && scanner::match_rule(&dir, name, &path, &listing).is_none() {
                    stack.push(path);
                }
            } else if let (Ok(m), Ok(rel)) = (e.metadata(), path.strip_prefix(root)) {
                let mut h = DefaultHasher::new();
                rel.hash(&mut h);
                m.len().hash(&mut h);
                out.insert(h.finish());
            }
        }
    }
    out
}

/// The "origin" URL, reduced to host/owner/repo so SSH and HTTPS clones match and
/// credentials inside it are never shown.
fn git_remote(project: &Path) -> Option<String> {
    let config = fs::read_to_string(project.join(".git").join("config")).ok()?;
    let mut in_origin = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            in_origin = line == "[remote \"origin\"]";
        } else if in_origin {
            if let Some(url) = line.strip_prefix("url").and_then(|l| l.trim_start().strip_prefix('=')) {
                return normal_remote(url.trim());
            }
        }
    }
    None
}

fn normal_remote(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://").map_or((false, url), |x| (true, x.1));
    let slash = rest.find('/').unwrap_or(rest.len());
    let rest = match rest[..slash].rfind('@') {
        Some(at) => &rest[at + 1..],
        None => rest,
    };
    let rest = if scheme { rest.to_string() } else { rest.replacen(':', "/", 1) };
    let s = rest.trim_end_matches('/').trim_end_matches(".git").to_lowercase();
    (!s.is_empty()).then_some(s)
}

fn find_copies(projects: &[Project], cancel: &AtomicBool) -> Vec<Copies> {
    let paths: HashSet<&Path> = projects.iter().map(|p| p.path.as_path()).collect();
    let prints: Vec<HashSet<u64>> = projects.iter().map(|p| fingerprint(&p.path, &paths, cancel)).collect();
    let remotes: Vec<Option<String>> = projects.iter().map(|p| git_remote(&p.path)).collect();
    if cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }

    // Count shared files per pair through an index, instead of comparing every pair in full.
    let mut index: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, set) in prints.iter().enumerate() {
        for h in set {
            index.entry(*h).or_default().push(i);
        }
    }
    let mut shared: HashMap<(usize, usize), usize> = HashMap::new();
    // A file found in very many projects (an empty .gitkeep) says nothing about any two.
    for owners in index.values().filter(|o| o.len() > 1 && o.len() <= 64) {
        for (n, &a) in owners.iter().enumerate() {
            for &b in &owners[n + 1..] {
                *shared.entry((a, b)).or_default() += 1;
            }
        }
    }
    let alike = |a: usize, b: usize| -> f64 {
        let most = prints[a].len().max(prints[b].len()).max(1);
        shared.get(&(a.min(b), a.max(b))).copied().unwrap_or(0) as f64 / most as f64
    };

    let mut group: Vec<usize> = (0..projects.len()).collect();
    fn top(g: &mut [usize], mut i: usize) -> usize {
        while g[i] != i {
            g[i] = g[g[i]];
            i = g[i];
        }
        i
    }
    let nested = |a: usize, b: usize| projects[a].path.starts_with(&projects[b].path) || projects[b].path.starts_with(&projects[a].path);
    let mut join = |a: usize, b: usize| {
        if !nested(a, b) {
            let (x, y) = (top(&mut group, a), top(&mut group, b));
            group[x] = y;
        }
    };
    for &(a, b) in shared.keys() {
        if prints[a].len().min(prints[b].len()) >= MIN_FILES_TO_COMPARE && alike(a, b) >= SAME {
            join(a, b);
        }
    }
    let mut by_remote: HashMap<&str, usize> = HashMap::new();
    for (i, r) in remotes.iter().enumerate() {
        if let Some(r) = r {
            match by_remote.get(r.as_str()) {
                Some(&first) => join(first, i),
                None => {
                    by_remote.insert(r, i);
                }
            }
        }
    }

    let mut sets: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..projects.len() {
        sets.entry(top(&mut group, i)).or_default().push(i);
    }
    let mut out: Vec<Copies> = sets
        .into_values()
        .filter(|m| m.len() > 1)
        .map(|mut m| {
            m.sort_by_key(|&i| (projects[i].idle_days.unwrap_or(u64::MAX), i));
            let first = m[0];
            let remote = remotes[first].clone().filter(|_| m.iter().all(|&i| remotes[i] == remotes[first]));
            Copies {
                extra: m[1..].iter().map(|&i| projects[i].bytes).sum(),
                remote,
                members: m.iter().map(|&i| (i, if i == first { 100 } else { (alike(first, i) * 100.) as u8 })).collect(),
            }
        })
        .collect();
    out.sort_by(|a, b| b.extra.cmp(&a.extra));
    out
}

// ------------------------------------------------------------ treemap

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Squarified treemap: areas proportional to `sizes` (sorted, largest first), kept close to square.
pub fn treemap(sizes: &[u64], w: f32, h: f32) -> Vec<Tile> {
    let total: f64 = sizes.iter().map(|&s| s as f64).sum();
    let mut out = Vec::with_capacity(sizes.len());
    if total <= 0. || w <= 0. || h <= 0. {
        return out;
    }
    let scale = w as f64 * h as f64 / total;
    let areas: Vec<f64> = sizes.iter().map(|&s| s as f64 * scale).filter(|a| *a > 0.).collect();
    let (mut x, mut y, mut w, mut h) = (0f64, 0f64, w as f64, h as f64);
    let mut i = 0;
    while i < areas.len() {
        let side = w.min(h).max(1e-6);
        // Worst aspect ratio of a strip holding areas[i..end].
        let worst = |sum: f64, max: f64, min: f64| (side * side * max / (sum * sum)).max(sum * sum / (side * side * min));
        let (mut end, mut sum) = (i + 1, areas[i]);
        while end < areas.len() && worst(sum + areas[end], areas[i], areas[end]) <= worst(sum, areas[i], areas[end - 1]) {
            sum += areas[end];
            end += 1;
        }
        let thick = sum / side;
        let mut at = 0.;
        for a in &areas[i..end] {
            let long = a / thick;
            out.push(if w >= h {
                Tile { x: x as f32, y: (y + at) as f32, w: thick as f32, h: long as f32 }
            } else {
                Tile { x: (x + at) as f32, y: y as f32, w: long as f32, h: thick as f32 }
            });
            at += long;
        }
        if w >= h {
            x += thick;
            w -= thick;
        } else {
            y += thick;
            h -= thick;
        }
        i = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tidydeps-storage-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(p: PathBuf, bytes: usize) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![7u8; bytes]).unwrap();
    }

    fn run(root: &Path) -> Arc<Report> {
        let h = start(root.to_path_buf());
        loop {
            std::thread::sleep(Duration::from_millis(10));
            if let Some(r) = h.progress.lock().unwrap().report.clone() {
                return r;
            }
        }
    }

    #[test]
    fn adds_up_folders_and_splits_files() {
        let root = fixture("sizes");
        put(root.join("a/deep/big.bin"), 5 << 20);
        put(root.join("a/one.txt"), 8192);
        put(root.join("b/two.txt"), 4096);
        let r = run(&root);
        assert_eq!(r.nodes[0].files, 3);
        assert_eq!(r.nodes[0].bytes, (5 << 20) + 8192 + 4096);
        let top = r.entries(0);
        assert_eq!(top.len(), 2);
        let Entry::Dir(a) = top[0].0 else { panic!("{top:?}") };
        assert_eq!(r.path(a), root.join("a"));
        assert_eq!(r.entries(a)[1], (Entry::Rest(1, 8192), 8192));
        let Entry::Dir(deep) = r.entries(a)[0].0 else { panic!() };
        assert!(matches!(r.entries(deep)[0], (Entry::File(_), b) if b == 5 << 20));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finds_projects_and_what_can_be_cleared() {
        let root = fixture("projects");
        // A monorepo is one project; packages in node_modules are none.
        put(root.join("web/package.json"), 100);
        put(root.join("web/packages/ui/package.json"), 100);
        put(root.join("web/node_modules/x/package.json"), 1 << 20);
        // A folder with a stray manifest around separate repos isn't a project; the repos are.
        put(root.join("work/package.json"), 10);
        put(root.join("work/api/go.mod"), 10);
        put(root.join("work/api/.git/HEAD"), 10);
        put(root.join("work/tool/Cargo.toml"), 10);
        let r = run(&root);
        let mut names: Vec<String> = r.projects.iter().map(|p| p.path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/")).collect();
        assert_eq!(names[0], "web");
        assert!(r.projects[0].clearable >= 1 << 20);
        names.sort();
        assert_eq!(names, ["web", "work/api", "work/tool"]);
        assert_eq!(r.projects.iter().find(|p| p.path.ends_with("api")).unwrap().kind, "Go");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finds_copies_by_files_and_by_remote() {
        let root = fixture("copies");
        for copy in ["app", "app-old"] {
            put(root.join(copy).join("Cargo.toml"), 50);
            for i in 0..9 {
                put(root.join(copy).join(format!("src/m{i}.rs")), 100 + i);
            }
        }
        put(root.join("app-old/src/m0.rs"), 999); // 9 of 10 files still match
        put(root.join("app/target/junk.o"), 1 << 20); // build output isn't compared
        // Same remote, written two ways, with different files.
        for (dir, url) in [("c1", "https://user:secret@github.com/Me/Repo.git"), ("c2", "git@github.com:me/repo.git")] {
            put(root.join(dir).join("go.mod"), 10);
            fs::create_dir_all(root.join(dir).join(".git")).unwrap();
            fs::write(root.join(dir).join(".git/config"), format!("[core]\n\tbare = false\n[remote \"origin\"]\n\turl = {url}\n")).unwrap();
        }
        put(root.join("other/Cargo.toml"), 51);
        let r = run(&root);
        assert_eq!(r.copies.len(), 2);
        let by_files = r.copies.iter().find(|c| c.remote.is_none()).unwrap();
        assert_eq!(by_files.members.len(), 2);
        assert_eq!(by_files.members[1].1, 90);
        assert!(r.copies.iter().any(|c| c.remote.as_deref() == Some("github.com/me/repo")));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn remotes_drop_credentials() {
        assert_eq!(normal_remote("https://tok@en:x@github.com/a/b.git").as_deref(), Some("github.com/a/b"));
        assert_eq!(normal_remote("ssh://git@host.dev/a/b/").as_deref(), Some("host.dev/a/b"));
        assert_eq!(normal_remote("git@gitlab.com:g/s/p.git").as_deref(), Some("gitlab.com/g/s/p"));
    }

    #[test]
    fn recognises_virtual_disks() {
        let d = |p: &str| virtual_disk(Path::new(p), p.rsplit('/').next().unwrap());
        assert_eq!(d("/x/Docker/wsl/disk/docker_data.vhdx"), Some("Docker Desktop"));
        assert_eq!(d("/x/Packages/Ubuntu/LocalState/ext4.vhdx"), Some("WSL"));
        assert_eq!(d("/vms/win.VDI"), Some("VirtualBox"));
        assert_eq!(d("/vms/notes.txt"), None);
        assert_eq!(d("/vms/noext"), None);
    }

    #[test]
    fn treemap_fills_the_area() {
        let sizes = [600, 300, 200, 100, 50, 1, 0];
        let t = treemap(&sizes, 400., 200.);
        assert_eq!(t.len(), 6, "empty entries get no tile");
        let area: f32 = t.iter().map(|r| r.w * r.h).sum();
        assert!((area - 80_000.).abs() < 50., "{area}");
        for r in &t {
            assert!(r.x >= -0.1 && r.y >= -0.1 && r.x + r.w <= 400.1 && r.y + r.h <= 200.1, "{r:?}");
        }
        assert!((t[0].w * t[0].h / area - 600. / 1251.).abs() < 0.01);
        assert!(treemap(&[], 10., 10.).is_empty() && treemap(&[0], 10., 10.).is_empty());
    }
}
