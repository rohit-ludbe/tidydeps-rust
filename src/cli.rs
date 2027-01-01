//! Command line: `tidydeps scan` and `tidydeps clean` for terminals, scripts and CI.
//!
//! `clean` only reports what it would remove unless `--yes` is given, and by
//! default follows the same rules as auto-clean: safe items in projects idle for
//! 30+ days, never repos with uncommitted changes or folders on the "Never
//! clean" list.

use crate::clean::auto;
use crate::clean::rules::{Category, Risk};
use crate::clean::scanner::{self, DeleteMode, Item, fmt_bytes};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const HELP: &str = "\
TidyDeps: find and clear build output, dependency installs and caches.

USAGE
  tidydeps                      Open the app
  tidydeps <folder>...          Open the app and scan these folders
  tidydeps scan  [folder...] [options]
  tidydeps clean [folder...] [options]

  With no folders, every drive is scanned (plus shared caches and tools).
  `clean` only shows what it would remove. Add --yes to remove it.

OPTIONS
  --older-than <age>   Only projects idle at least this long: 30d, 12w, 6m, 1y (default 30d)
  --kind <kinds>       Comma-separated: deps, build, cache, caches, installers,
                       docker, emulators, toolchains (default deps,build,cache)
  --min-size <size>    Skip anything smaller, e.g. 100mb, 1gb
  --include-review     Also items marked \"check before clearing\" (dist, .venv, ...)
  --include-dirty      Also repos with uncommitted changes
  --permanent          Delete instead of moving to the Trash / Recycle Bin
  -y, --yes            Actually clear (clean only)
  --json               Machine-readable output
  -h, --help           This help
  -V, --version        Version

EXAMPLES
  tidydeps clean ~/code --older-than 90d          # preview
  tidydeps clean ~/code --older-than 90d --yes    # clear
  tidydeps clean --kind caches,docker --json      # shared caches and Docker, as JSON

EXIT CODES
  0 ok · 1 some items failed · 2 bad usage
";

#[derive(Debug, PartialEq)]
pub struct Opts {
    pub clean: bool,
    pub folders: Vec<PathBuf>,
    pub older_than: u64,
    pub kinds: Vec<Category>,
    pub min_size: u64,
    pub include_review: bool,
    pub include_dirty: bool,
    pub permanent: bool,
    pub yes: bool,
    pub json: bool,
}

/// Is this a command-line invocation? (the app itself takes bare folder paths)
pub fn wants(args: &[String]) -> bool {
    matches!(args.get(1).map(String::as_str), Some("scan" | "clean" | "--scan" | "help" | "-h" | "--help" | "-V" | "--version"))
}

/// Run the command line and return the process exit code.
pub fn main(args: &[String]) -> i32 {
    match args.get(1).map(String::as_str) {
        Some("help" | "-h" | "--help") => {
            print!("{HELP}");
            return 0;
        }
        Some("-V" | "--version") => {
            println!("tidydeps {}", env!("CARGO_PKG_VERSION"));
            return 0;
        }
        _ => {}
    }
    match parse(args) {
        Ok(o) if o.folders.iter().any(|f| !f.is_dir()) => {
            let bad = o.folders.iter().find(|f| !f.is_dir()).unwrap();
            eprintln!("tidydeps: not a folder: {}", bad.display());
            2
        }
        Ok(o) => run(&o),
        Err(e) => {
            eprintln!("tidydeps: {e}\nRun `tidydeps --help` for usage.");
            2
        }
    }
}

pub fn parse(args: &[String]) -> Result<Opts, String> {
    let clean = match args.get(1).map(String::as_str) {
        Some("clean") => true,
        Some("scan" | "--scan") => false,
        _ => return Err("expected `scan` or `clean`".into()),
    };
    let mut o = Opts {
        clean,
        folders: Vec::new(),
        older_than: 30,
        kinds: vec![Category::Dependencies, Category::BuildOutput, Category::Cache],
        min_size: 0,
        include_review: false,
        include_dirty: false,
        permanent: false,
        yes: false,
        json: false,
    };
    let mut it = args[2..].iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or_else(|| format!("{name} needs a value"));
        match a.as_str() {
            "--older-than" => o.older_than = parse_age(&value(a)?)?,
            "--kind" | "--kinds" => o.kinds = parse_kinds(&value(a)?)?,
            "--min-size" => o.min_size = parse_size(&value(a)?)?,
            "--include-review" => o.include_review = true,
            "--include-dirty" => o.include_dirty = true,
            "--permanent" => o.permanent = true,
            "-y" | "--yes" => o.yes = true,
            "--dry-run" => o.yes = false,
            "--json" => o.json = true,
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s => o.folders.push(PathBuf::from(s)),
        }
    }
    if o.yes && !o.clean {
        return Err("--yes only applies to `clean`".into());
    }
    Ok(o)
}

/// "90d", "12w", "6m", "1y" or a plain number of days.
fn parse_age(s: &str) -> Result<u64, String> {
    let s = s.trim().to_ascii_lowercase();
    let (num, mult) = match s.chars().last() {
        Some('d') => (&s[..s.len() - 1], 1),
        Some('w') => (&s[..s.len() - 1], 7),
        Some('m') => (&s[..s.len() - 1], 30),
        Some('y') => (&s[..s.len() - 1], 365),
        _ => (s.as_str(), 1),
    };
    num.parse::<u64>().map(|n| n.saturating_mul(mult)).map_err(|_| format!("bad age {s:?} (try 30d, 12w, 6m or 1y)"))
}

/// "500mb", "1.5gb", "200k", or plain bytes.
fn parse_size(s: &str) -> Result<u64, String> {
    let s = s.trim().to_ascii_lowercase();
    let split = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: f64 = num.parse().map_err(|_| format!("bad size {s:?} (try 100mb or 1gb)"))?;
    let mult = match unit {
        "" | "b" => 1u64,
        "k" | "kb" => 1 << 10,
        "m" | "mb" => 1 << 20,
        "g" | "gb" => 1 << 30,
        "t" | "tb" => 1 << 40,
        _ => return Err(format!("bad size unit in {s:?}")),
    };
    Ok((n * mult as f64) as u64)
}

fn parse_kinds(s: &str) -> Result<Vec<Category>, String> {
    s.split(',')
        .map(|k| match k.trim().to_ascii_lowercase().as_str() {
            "deps" | "dependencies" => Ok(Category::Dependencies),
            "build" | "builds" => Ok(Category::BuildOutput),
            "cache" | "project-caches" => Ok(Category::Cache),
            "caches" | "global" | "package-caches" => Ok(Category::GlobalCache),
            "installers" | "installer" => Ok(Category::Installer),
            "docker" => Ok(Category::Docker),
            "emulators" | "simulators" => Ok(Category::Emulator),
            "toolchains" | "toolchain" => Ok(Category::Toolchain),
            other => Err(format!("unknown kind {other:?}")),
        })
        .collect()
}

/// Does `clean` pick this item?
pub fn selected(i: &Item, o: &Opts, keep: &[PathBuf]) -> bool {
    o.kinds.contains(&i.category)
        && (o.include_review || i.risk == Risk::Safe)
        && (o.include_dirty || !i.uncommitted)
        && i.bytes >= o.min_size
        // Project folders need a known idle time; shared caches and tools don't have one.
        && i.idle_days.map_or(!i.category.is_project(), |d| d >= o.older_than)
        && !auto::is_kept(&i.path, keep)
}

fn run(o: &Opts) -> i32 {
    let system_wide = o.folders.is_empty() || o.kinds.iter().any(|k| !k.is_project());
    let roots = if o.folders.is_empty() { scanner::volumes().into_iter().map(|v| v.mount).collect() } else { o.folders.clone() };
    let mut items = scan(roots, system_wide, o.json);
    let settings = auto::load();
    if o.clean {
        items.retain(|i| selected(i, o, &settings.keep));
    } else {
        items.retain(|i| o.kinds.contains(&i.category) && i.bytes >= o.min_size);
    }
    items.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    let total: u64 = items.iter().map(|i| i.bytes).sum();

    if !o.clean || !o.yes {
        if o.json {
            println!("{}", serde_json::to_string_pretty(&items.iter().map(to_json).collect::<Vec<_>>()).unwrap_or_default());
        } else {
            print_items(&items);
            let verb = if o.clean { "Would clear" } else { "Found" };
            println!("{verb} {} items, {}.", items.len(), fmt_bytes(total));
            if o.clean && !items.is_empty() {
                println!("Nothing was removed. Add --yes to clear these.");
            }
        }
        return 0;
    }

    let mode = if o.permanent { DeleteMode::Permanent } else { DeleteMode::Trash };
    let results = scanner::clean(&items, mode);
    let (mut freed, mut ok, mut failed) = (0u64, 0u64, Vec::new());
    let mut report = Vec::new();
    for (res, it) in results.into_iter().zip(&items) {
        let mut j = to_json(it);
        match res {
            Ok(()) => {
                freed += it.bytes;
                ok += 1;
                j["cleared"] = true.into();
            }
            Err(e) => {
                j["cleared"] = false.into();
                j["error"] = e.clone().into();
                failed.push((it.path.clone(), e));
            }
        }
        report.push(j);
    }
    let totals = auto::add_freed(freed, ok);
    if o.json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    } else {
        println!("Cleared {ok} items, {}. {} freed with TidyDeps so far.", fmt_bytes(freed), auto::rounded_size(totals.bytes));
        for (p, e) in &failed {
            println!("  failed: {}: {e}", p.display());
        }
    }
    if failed.is_empty() { 0 } else { 1 }
}

/// Blocking scan with a progress line on stderr (only when it's a terminal).
fn scan(roots: Vec<PathBuf>, system_wide: bool, quiet: bool) -> Vec<Item> {
    let h = scanner::start(roots, system_wide);
    let show = !quiet && std::io::stderr().is_terminal();
    let mut all = Vec::new();
    let mut last = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let mut p = h.progress.lock().unwrap();
        all.append(&mut p.items);
        if show && last.elapsed() > Duration::from_millis(400) {
            last = Instant::now();
            let cur: String = p.current.chars().take(70).collect();
            eprint!("\r\x1b[2KScanning… {} folders  {cur}", p.dirs_seen);
            let _ = std::io::stderr().flush();
        }
        if p.finished {
            break;
        }
    }
    if show {
        eprint!("\r\x1b[2K");
    }
    all
}

fn print_items(items: &[Item]) {
    for i in items {
        println!(
            "{:>10}  {:<16}  {}  [{}]",
            fmt_bytes(i.bytes),
            i.ecosystem,
            i.command_text().unwrap_or_else(|| i.path.display().to_string()),
            i.reason
        );
    }
}

fn to_json(i: &Item) -> serde_json::Value {
    serde_json::json!({
        "path": i.path,
        "label": i.label,
        "ecosystem": i.ecosystem,
        "kind": i.category.label().to_ascii_lowercase(),
        "risk": if i.risk == Risk::Safe { "safe" } else { "review" },
        "bytes": i.bytes,
        "files": i.files,
        "idle_days": i.idle_days,
        "suggested": i.suggested,
        "uncommitted": i.uncommitted,
        "reason": i.reason,
        "command": i.command_text(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        std::iter::once("tidydeps").chain(s.split_whitespace()).map(str::to_string).collect()
    }

    #[test]
    fn huge_ages_never_wrap_into_small_ones() {
        // 2^64 / 365 rounded up: a plain multiplication wraps to a few days.
        assert_eq!(parse_age("50539024859478224y"), Ok(u64::MAX));
    }

    #[test]
    fn parses_options() {
        let o = parse(&args("clean /code --older-than 6m --kind deps,docker --min-size 1.5gb --yes --json")).unwrap();
        assert!(o.clean && o.yes && o.json);
        assert_eq!(o.folders, [PathBuf::from("/code")]);
        assert_eq!(o.older_than, 180);
        assert_eq!(o.kinds, [Category::Dependencies, Category::Docker]);
        assert_eq!(o.min_size, 3 << 29);
        assert!(parse(&args("scan --yes")).is_err(), "--yes is only for clean");
        assert!(parse(&args("clean --bogus")).is_err());
        assert!(parse(&args("clean --kind nope")).is_err());
        assert!(parse(&args("clean --older-than")).is_err());
        assert_eq!(parse_age("2w"), Ok(14));
        assert_eq!(parse_age("45"), Ok(45));
        assert!(wants(&args("clean")) && wants(&args("--scan /x")) && !wants(&args("/some/folder")));
    }

    #[test]
    fn selection_matches_auto_clean_rules() {
        let o = parse(&args("clean --older-than 30d")).unwrap();
        let mk = |cat, risk, idle, uncommitted| Item {
            path: PathBuf::from("/p/a/node_modules"),
            label: "node_modules".into(),
            ecosystem: "Node.js",
            category: cat,
            risk,
            bytes: 5 << 20,
            files: 1,
            idle_days: idle,
            suggested: false,
            reason: String::new(),
            cleaner: Default::default(),
            uncommitted,
        };
        assert!(selected(&mk(Category::Dependencies, Risk::Safe, Some(40), false), &o, &[]));
        assert!(!selected(&mk(Category::Dependencies, Risk::Safe, Some(10), false), &o, &[]), "too recent");
        assert!(!selected(&mk(Category::Dependencies, Risk::Review, Some(40), false), &o, &[]), "review needs a flag");
        assert!(!selected(&mk(Category::Dependencies, Risk::Safe, Some(40), true), &o, &[]), "dirty repo");
        assert!(!selected(&mk(Category::Dependencies, Risk::Safe, None, false), &o, &[]), "unknown age");
        assert!(!selected(&mk(Category::Docker, Risk::Safe, None, false), &o, &[]), "kind not asked for");
        assert!(!selected(&mk(Category::Dependencies, Risk::Safe, Some(40), false), &o, &[PathBuf::from("/p/a")]), "kept");
        let tools = parse(&args("clean --kind docker")).unwrap();
        assert!(selected(&mk(Category::Docker, Risk::Safe, None, false), &tools, &[]), "tools have no age");
    }
}
