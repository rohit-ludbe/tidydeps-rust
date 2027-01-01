//! TidyDeps GPUI interface: the "Command" design.
//!
//! Search first and keyboard first. A search field on top, results grouped
//! below (suggested / check first / active / shared caches), and a preview
//! pane for the item under the cursor. Palette: ink on warm paper.
//! Type: IBM Plex Serif for titles only, Geist for everything else, Geist Mono
//! for sizes and commands. Fonts are bundled, so it looks the same on macOS.

use crate::update::{self, Update};
use crate::auto::{self, Run, Settings};
use crate::rules::{Category, Risk};
use crate::scanner::{self, fmt_bytes, DeleteMode, Item, ScanHandle, Volume};
use crate::schedule;
use crate::time;
use gpui::{
    ClipboardItem,
    img, Image, ImageFormat,
    actions, div, point, prelude::*, px, relative, rgb, size, uniform_list, AnyElement, AnyView, App, Bounds, ClickEvent,
    Context, Div, ElementId, FocusHandle, FontWeight, Hsla, KeyBinding, KeyDownEvent, Menu, MenuItem, MouseButton,
    PathPromptOptions, PromptLevel, ScrollStrategy, SharedString, Stateful, TitlebarOptions, UniformListScrollHandle,
    Global, QuitMode, Window, WindowAppearance, WindowBounds, WindowHandle, WindowOptions,
};
use gpui_platform::application;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod ports_view;
mod storage_view;

actions!(tidydeps, [Quit]);

const MAC: bool = cfg!(target_os = "macos");
const SERIF: &str = "IBM Plex Serif";
const SANS: &str = "Geist";
const MONO: &str = "Geist Mono";
const MOD: &str = if MAC { "⌘" } else { "Ctrl" };
const ROW_H: f32 = 40.;

// ---------------------------------------------------------------- theme

#[derive(Clone, Copy)]
struct Theme {
    paper: Hsla,
    card: Hsla,
    ink: Hsla,
    ink2: Hsla,
    muted: Hsla,
    line: Hsla,
    line2: Hsla,
    hover: Hsla,
    sel: Hsla,
    green: Hsla,
    amber: Hsla,
    red: Hsla,
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Catppuccin: Latte for light, Mocha for dark.
/// Order: paper, card, ink, ink2, muted, line, line2, hover, sel, green, amber, red.
const LATTE: [u32; 12] = [0xeff1f5, 0xe6e9ef, 0x4c4f69, 0x5c5f77, 0x7c7f93, 0xdce0e8, 0xbcc0cc, 0xe6e9ef, 0xdce3f5, 0x40a02b, 0xdf8e1d, 0xd20f39];
const MOCHA: [u32; 12] = [0x1e1e2e, 0x181825, 0xcdd6f4, 0xbac2de, 0x7f849c, 0x313244, 0x45475a, 0x262637, 0x2b2d45, 0xa6e3a1, 0xf9e2af, 0xf38ba8];

impl Theme {
    fn from(p: [u32; 12]) -> Self {
        Theme {
            paper: c(p[0]),
            card: c(p[1]),
            ink: c(p[2]),
            ink2: c(p[3]),
            muted: c(p[4]),
            line: c(p[5]),
            line2: c(p[6]),
            hover: c(p[7]),
            sel: c(p[8]),
            green: c(p[9]),
            amber: c(p[10]),
            red: c(p[11]),
        }
    }
    fn pick(dark: bool) -> Self {
        Theme::from(if dark { MOCHA } else { LATTE })
    }
}

fn load_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/IBMPlexSerif-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/IBMPlexSerif-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/GeistMono-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/GeistMono-Medium.ttf")),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("could not load bundled fonts: {e}");
    }
}

// ---------------------------------------------------------------- helpers

fn trash_name() -> &'static str {
    if MAC { "Trash" } else { "Recycle Bin" }
}

fn file_manager() -> &'static str {
    if MAC { "Finder" } else if cfg!(windows) { "Explorer" } else { "file manager" }
}

fn cat_name(cat: Category) -> &'static str {
    match cat {
        Category::Dependencies => "Dependencies",
        Category::BuildOutput => "Build output",
        Category::Cache => "Project cache",
        Category::GlobalCache => "Package cache",
        Category::Installer => "Installer",
        Category::Docker => "Docker",
        Category::Emulator => "Simulators and emulators",
        Category::Toolchain => "Old toolchains",
    }
}

/// What brings a folder back after it's cleared.
fn regen(it: &Item) -> &'static str {
    match it.category {
        Category::GlobalCache => return "refills on next install",
        Category::Installer => return "download it again",
        Category::Docker => return "pulled or built again when needed",
        Category::Emulator => return "create it again when needed",
        Category::Toolchain => return "install that version again",
        _ => {}
    }
    match it.label.as_str() {
        "node_modules" => "npm install",
        "target" if it.ecosystem == "Rust" => "cargo build",
        "target" => "mvn package",
        ".next" => "next build",
        ".nuxt" => "nuxt build",
        "dist" | "build" if it.ecosystem.contains("JS") || it.ecosystem.contains("Node") => "npm run build",
        "build" | ".gradle" => "gradle build",
        "__pycache__" | ".pytest_cache" | ".mypy_cache" => "automatic",
        ".venv" | "venv" => "python -m venv",
        "bin" | "obj" => "dotnet build",
        "Pods" => "pod install",
        "DerivedData" | ".build" => "build in Xcode",
        "vendor" => "composer install",
        ".dart_tool" => "flutter pub get",
        "Library" | "Temp" => "reopen in Unity",
        "Intermediate" | "Saved" | "DerivedDataCache" => "reopen in Unreal",
        _ => "rebuild the project",
    }
}

fn ago(days: Option<u64>) -> String {
    match days {
        None => String::new(),
        Some(0) => "used today".into(),
        Some(1) => "used yesterday".into(),
        Some(d) if d < 60 => format!("idle {d} days"),
        Some(d) if d < 730 => format!("idle {} months", d / 30),
        Some(d) => format!("idle {} years", d / 365),
    }
}

fn commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn fmt_date(t: u64) -> String {
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (y, m, d, h, mi, _) = time::civil(t);
    format!("{} {d}, {y} · {h:02}:{mi:02} UTC", M[(m as usize).saturating_sub(1).min(11)])
}

// ---------------------------------------------------------------- state

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Group {
    Suggested,
    Review,
    Active,
    Shared,
}

impl Group {
    const ORDER: [Group; 4] = [Group::Suggested, Group::Review, Group::Active, Group::Shared];
    fn of(i: &Item) -> Group {
        if i.suggested {
            Group::Suggested
        } else if i.risk == Risk::Review {
            Group::Review
        } else if !i.category.is_project() {
            Group::Shared
        } else {
            Group::Active
        }
    }
    fn label(self) -> &'static str {
        match self {
            Group::Suggested => "Suggested",
            Group::Review => "Check before clearing",
            Group::Active => "Active projects",
            Group::Shared => "Caches, tools and installers",
        }
    }
}

#[derive(Clone, Copy)]
enum Line {
    Head(Group, usize, u64),
    Item(usize),
}

/// A chip in the search box. Filters of the same kind widen the result
/// (Rust or Go); different kinds narrow it (Rust and idle over a month).
#[derive(Clone, PartialEq, Debug)]
enum Filter {
    Text(String),
    Section(Group),
    Lang(&'static str),
    Kind(Category),
    IdleOver(u64),
    Larger(u64),
    Drive(PathBuf),
    Project(String),
}

const IDLE_CHOICES: [(u64, &str); 4] = [(7, "1 week"), (30, "1 month"), (90, "3 months"), (365, "1 year")];
const SIZE_CHOICES: [(u64, &str); 3] = [(100 << 20, "100 MB"), (500 << 20, "500 MB"), (1 << 30, "1 GB")];
const KINDS: [Category; 8] = [
    Category::Dependencies,
    Category::BuildOutput,
    Category::Cache,
    Category::GlobalCache,
    Category::Installer,
    Category::Docker,
    Category::Emulator,
    Category::Toolchain,
];

impl Filter {
    fn slot(&self) -> u8 {
        match self {
            Filter::Text(_) => 0,
            Filter::Section(_) => 1,
            Filter::Lang(_) => 2,
            Filter::Kind(_) => 3,
            Filter::IdleOver(_) => 4,
            Filter::Larger(_) => 5,
            Filter::Drive(_) => 6,
            Filter::Project(_) => 7,
        }
    }
    fn title(&self) -> String {
        match self {
            Filter::Text(s) => format!("\u{201c}{s}\u{201d}"),
            Filter::Section(g) => g.label().into(),
            Filter::Lang(s) => (*s).into(),
            Filter::Project(s) => s.clone(),
            Filter::Kind(c) => cat_name(*c).into(),
            Filter::IdleOver(d) => match IDLE_CHOICES.iter().find(|x| x.0 == *d) {
                Some(x) => format!("Idle over {}", x.1),
                None if *d == 1 => "Idle over 1 day".into(),
                None => format!("Idle over {d} days"),
            },
            Filter::Larger(b) => match SIZE_CHOICES.iter().find(|x| x.0 == *b) {
                Some(x) => format!("Over {}", x.1),
                None if *b >= 1 << 30 && *b % (1 << 30) == 0 => format!("Over {} GB", b >> 30),
                None if *b >= 1 << 30 => format!("Over {:.1} GB", *b as f64 / (1u64 << 30) as f64),
                None => format!("Over {} MB", (b >> 20).max(1)),
            },
            Filter::Drive(p) => p.display().to_string(),
        }
    }
    fn kind(&self) -> &'static str {
        match self {
            Filter::Text(_) => "Text",
            Filter::Section(_) => "Section",
            Filter::Lang(_) => "Language",
            Filter::Kind(_) => "Type",
            Filter::IdleOver(_) => "Last used",
            Filter::Larger(_) => "Size",
            Filter::Drive(_) => "Drive",
            Filter::Project(_) => "Project",
        }
    }
    fn matches(&self, it: &Item) -> bool {
        match self {
            Filter::Text(q) => {
                let hay = format!("{} {} {} {}", TidyDeps::names(it).0, it.label, it.ecosystem, cat_name(it.category)).to_lowercase();
                q.to_lowercase().split_whitespace().all(|w| hay.contains(w))
            }
            Filter::Section(g) => Group::of(it) == *g,
            Filter::Lang(s) => it.ecosystem == *s,
            Filter::Kind(c) => it.category == *c,
            Filter::IdleOver(d) => it.idle_days.is_some_and(|x| x >= *d),
            Filter::Larger(b) => it.bytes >= *b,
            Filter::Drive(p) => it.path.starts_with(p),
            Filter::Project(s) => it.category.is_project() && TidyDeps::names(it).0 == *s,
        }
    }
}

/// Turns typed values into filters: "500mb", ">2gb", "45d", "6 months".
/// A bare number becomes the kind in `hint` (slot 4 idle, 5 size), or both.
fn parse_value(q: &str, hint: Option<u8>) -> Vec<Filter> {
    let q = q.trim().to_lowercase();
    let q = q.trim_start_matches(|c| c == '>' || c == '=').trim_start_matches("over").trim();
    let split = q.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(q.len());
    let Ok(n) = q[..split].parse::<f64>() else { return Vec::new() };
    if n <= 0. {
        return Vec::new();
    }
    let unit = q[split..].trim();
    let size = |mul: u64| Filter::Larger((n * mul as f64) as u64);
    let idle = |mul: f64| Filter::IdleOver((n * mul).round().max(1.) as u64);
    match unit {
        "g" | "gb" | "gib" => vec![size(1 << 30)],
        "m" | "mb" | "mib" => vec![size(1 << 20)],
        "t" | "tb" => vec![size(1 << 40)],
        "d" | "day" | "days" => vec![idle(1.)],
        "w" | "wk" | "week" | "weeks" => vec![idle(7.)],
        "mo" | "mon" | "month" | "months" => vec![idle(30.)],
        "y" | "yr" | "year" | "years" => vec![idle(365.)],
        "" => match hint {
            Some(4) => vec![idle(1.)],
            Some(5) => vec![size(1 << 20)],
            _ => vec![idle(1.), size(1 << 20)],
        },
        _ => Vec::new(),
    }
}

fn passes(filters: &[Filter], it: &Item) -> bool {
    (0..8u8).all(|slot| {
        let mut same = filters.iter().filter(|f| f.slot() == slot).peekable();
        if same.peek().is_none() {
            true
        } else if slot == 0 {
            same.all(|f| f.matches(it)) // text narrows
        } else {
            same.any(|f| f.matches(it))
        }
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Results,
    Storage,
    Ports,
    Settings,
}

struct Row {
    item: Item,
    selected: bool,
}

/// Filters worth offering for `query`, each with how many items it would show and their size.
/// `editing` is the filter being replaced.
fn suggest(rows: &[Row], filters: &[Filter], editing: Option<usize>, query: &str, drives: &[PathBuf]) -> Vec<(Filter, usize, u64)> {
    let q = query.trim().to_lowercase();
    let editing = editing.filter(|&i| i < filters.len());
    let slot = editing.map(|i| filters[i].slot());
    let base: Vec<Filter> = filters.iter().enumerate().filter(|(i, _)| Some(*i) != editing).map(|(_, f)| f.clone()).collect();
    let mut cands: Vec<Filter> = parse_value(&q, slot);
    cands.extend(Group::ORDER.iter().map(|g| Filter::Section(*g)));
    let mut langs: Vec<&'static str> = rows.iter().map(|r| r.item.ecosystem).collect();
    langs.sort();
    langs.dedup();
    cands.extend(langs.into_iter().map(Filter::Lang));
    let parsed = cands.iter().take_while(|f| matches!(f, Filter::IdleOver(_) | Filter::Larger(_))).count();
    cands.extend(KINDS.iter().map(|k| Filter::Kind(*k)));
    cands.extend(IDLE_CHOICES.iter().map(|d| Filter::IdleOver(d.0)));
    cands.extend(SIZE_CHOICES.iter().map(|b| Filter::Larger(b.0)));
    cands.extend(drives.iter().map(|d| Filter::Drive(d.clone())));
    let mut projects: Vec<String> = rows
        .iter()
        .filter(|r| r.item.category.is_project())
        .map(|r| TidyDeps::names(&r.item).0)
        .collect();
    projects.sort();
    projects.dedup();
    cands.extend(projects.into_iter().map(Filter::Project));

    let count = |fs: &[Filter]| rows.iter().filter(|r| passes(fs, &r.item)).fold((0, 0), |(n, b), r| (n + 1, b + r.item.bytes));
    // There can be thousands of projects and this runs on every repaint of the panel, so
    // projects are added up in one pass instead of one pass each.
    let is_project = |f: &Filter| matches!(f, Filter::Project(_));
    let (own, others): (Vec<Filter>, Vec<Filter>) = base.iter().cloned().partition(|f| is_project(f));
    let mut shown = (0, 0);
    let mut per_project: HashMap<String, (usize, u64)> = HashMap::new();
    for r in rows.iter().filter(|r| passes(&others, &r.item)) {
        if own.iter().any(|f| f.matches(&r.item)) {
            shown = (shown.0 + 1, shown.1 + r.item.bytes);
        } else if r.item.category.is_project() {
            let e = per_project.entry(TidyDeps::names(&r.item).0).or_default();
            *e = (e.0 + 1, e.1 + r.item.bytes);
        }
    }
    let with = |f: &Filter| {
        if let Filter::Project(name) = f {
            let (n, b) = per_project.get(name).copied().unwrap_or_default();
            return (shown.0 + n, shown.1 + b);
        }
        let mut fs = base.clone();
        fs.push(f.clone());
        count(&fs)
    };
    let mut out: Vec<(Filter, usize, u64)> = Vec::new();
    for (ci, f) in cands.into_iter().enumerate() {
        let typed = ci < parsed;
        if slot.is_some_and(|s| f.slot() != s) || base.contains(&f) || (!is_project(&f) && out.iter().any(|o| o.0 == f)) {
            continue;
        }
        if !typed && !q.is_empty() && !f.title().to_lowercase().contains(&q) && !f.kind().to_lowercase().starts_with(&q) {
            continue;
        }
        let (n, b) = with(&f);
        if n > 0 || typed {
            out.push((f, n, b));
        }
    }
    if !q.is_empty() {
        out.sort_by_key(|(f, ..)| !(matches!(f, Filter::IdleOver(_) | Filter::Larger(_)) || f.title().to_lowercase().starts_with(&q)));
        if slot.is_none_or(|s| s == 0) {
            let text = Filter::Text(query.trim().to_string());
            let (n, b) = with(&text);
            out.insert(0, (text, n, b));
        }
    } else if let Some(i) = editing {
        // The current value first, as in "replace with…".
        let cur = filters[i].clone();
        out.retain(|o| o.0 != cur);
        let (n, b) = with(&cur);
        out.insert(0, (cur, n, b));
    }
    out
}

/// Shortcuts that act on the Clean up list, which isn't on screen in Settings.
fn list_only(key: &str, cmd: bool) -> bool {
    key == "backspace" || (cmd && matches!(key, "a" | "k" | "r"))
}

/// Rows that "Clear" acts on: ticked, and not hidden by a filter. Nothing you can't see is cleared.
fn to_clear(rows: &[Row], filters: &[Filter]) -> Vec<usize> {
    (0..rows.len()).filter(|&i| rows[i].selected && passes(filters, &rows[i].item)).collect()
}

/// A group's checkbox: all, none or some (None) of its rows are ticked. Kept rows, which the
/// checkbox never ticks, don't count against "all".
fn group_state(rows: &[Row], members: &[usize], keep: &[PathBuf]) -> Option<bool> {
    let picked = members.iter().filter(|&&i| rows[i].selected).count();
    if picked == 0 {
        Some(false)
    } else if members.iter().all(|&i| rows[i].selected || auto::is_kept(&rows[i].item.path, keep)) {
        Some(true)
    } else {
        None
    }
}

/// What the empty search panel says.
fn no_suggestions(rows: usize, scanning: bool, editing: bool) -> &'static str {
    if rows == 0 && scanning {
        "Scanning… Filters show up here as results come in."
    } else if rows == 0 {
        "Scan first, then filter the results here."
    } else if editing {
        "Nothing to swap in. Try a value like 2gb or 45d."
    } else {
        "No more filters to add."
    }
}

enum Event {
    Deleted { ok: Vec<PathBuf>, failed: Vec<(PathBuf, String)>, freed: u64 },
    Scheduled(Result<bool, String>),
    ScheduleState(bool),
    Preview(Vec<Item>),
    AutoRan(Run),
    UpdateChecked { result: Result<Option<Update>, String>, manual: bool },
    UpdateInstalled(Result<(), String>),
    Ports(Result<Vec<crate::ports::Port>, String>),
    PortStopped { port: u16, name: String, result: Result<(), String> },
}

#[derive(Clone, PartialEq)]
enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(Update),
    Installing(String),
    Failed(String),
}

struct TidyDeps {
    focus: FocusHandle,
    page: Page,
    query: String,
    filters: Vec<Filter>,
    editing: Option<usize>, // chip being replaced
    dark: bool,
    suggest_open: bool,
    sugs: Vec<(Filter, usize, u64)>,
    sug_cursor: Option<usize>, // nothing is highlighted until you type or press ↓
    sug_scroll: UniformListScrollHandle,
    lines: Vec<Line>,
    cursor: Option<usize>, // index into rows
    volumes: Vec<Volume>,
    include: Vec<bool>,
    rows: Vec<Row>,
    scan: Option<ScanHandle>,
    scanning: bool,
    system_wide: bool,
    dirs_seen: u64,
    current: String,
    started: Option<Instant>,
    elapsed: Option<Duration>,
    mode: DeleteMode,
    busy: Option<String>,
    notice: Option<(String, bool)>,
    freed_session: u64,
    /// Running total across sessions and auto-clean (shown in Settings).
    totals: auto::Totals,
    events: Arc<Mutex<Vec<Event>>>,
    list_scroll: UniformListScrollHandle,
    home: Option<PathBuf>,
    auto: Settings,
    scheduled: Option<bool>,
    preview: Option<Vec<Item>>,
    history: Vec<Run>,
    auto_busy: Option<String>,
    update: UpdateState,
    /// "Later" hides the update bar until the next launch.
    update_dismissed: bool,
    /// Set once an update is installed: relaunch and quit on the next tick.
    restart: bool,
    /// Search text on the Storage and Ports pages.
    tool_query: String,
    storage: storage_view::StorageState,
    /// Drives as shown on the Storage page (free space changes; `volumes` is tied to `include`).
    volumes_now: Vec<Volume>,
    ports: ports_view::PortsState,
}

impl TidyDeps {
    fn new(cx: &mut Context<Self>) -> Self {
        let volumes = scanner::volumes();
        let events: Arc<Mutex<Vec<Event>>> = Arc::default();
        let auto_settings = auto::load();
        update::clean_up();
        if auto_settings.check_updates && update::auto_check_allowed() {
            let ev = events.clone();
            std::thread::spawn(move || {
                let result = update::check();
                ev.lock().unwrap().push(Event::UpdateChecked { result, manual: false });
            });
        }

        {
            let (ev, enabled) = (events.clone(), auto_settings.enabled);
            std::thread::spawn(move || {
                let mut on = schedule::is_installed();
                if enabled && !on {
                    on = schedule::install().is_ok();
                }
                ev.lock().unwrap().push(Event::ScheduleState(on));
            });
        }

        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                break;
            }
        })
        .detach();

        let page = match dev_page().as_deref() {
            Some("auto") => Page::Settings,
            Some("ports") => Page::Ports,
            Some(p) if p.starts_with("storage") => Page::Storage,
            _ => Page::Results,
        };

        Self {
            suggest_open: false,
            query: String::new(),
            focus: cx.focus_handle(),
            page,
            filters: Vec::new(),
            editing: None,
            dark: false,
            sugs: Vec::new(),
            sug_cursor: None,
            sug_scroll: UniformListScrollHandle::new(),
            lines: Vec::new(),
            cursor: None,
            include: vec![true; volumes.len()],
            volumes_now: volumes.clone(),
            volumes,
            rows: Vec::new(),
            scan: None,
            scanning: false,
            system_wide: true,
            dirs_seen: 0,
            current: String::new(),
            started: None,
            elapsed: None,
            mode: DeleteMode::Trash,
            busy: None,
            notice: None,
            freed_session: 0,
            totals: auto::totals(),
            events,
            list_scroll: UniformListScrollHandle::new(),
            home: dirs::home_dir(),
            auto: auto_settings,
            scheduled: None,
            preview: None,
            history: auto::history(),
            auto_busy: None,
            update: UpdateState::Idle,
            update_dismissed: false,
            restart: false,
            tool_query: String::new(),
            storage: Default::default(),
            ports: Default::default(),
        }
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if let Some(h) = &self.scan {
            let mut p = h.progress.lock().unwrap();
            if !p.items.is_empty() {
                // Keep the cursor on the same item across the re-sort.
                let cur = self.cursor.map(|i| self.rows[i].item.path.clone());
                for item in p.items.drain(..) {
                    let selected = item.suggested && !auto::is_kept(&item.path, &self.auto.keep);
                    self.rows.push(Row { item, selected });
                }
                self.rows.sort_by(|a, b| b.item.bytes.cmp(&a.item.bytes));
                self.cursor = cur.and_then(|p| self.rows.iter().position(|r| r.item.path == p));
                changed = true;
            }
            if self.dirs_seen != p.dirs_seen || self.current != p.current {
                self.dirs_seen = p.dirs_seen;
                self.current = p.current.clone();
                changed = true;
            }
            if p.finished && self.scanning {
                self.scanning = false;
                self.elapsed = self.started.map(|s| s.elapsed());
                changed = true;
            }
        }
        changed |= self.storage_tick();
        self.ports_tick();
        let events: Vec<Event> = std::mem::take(&mut *self.events.lock().unwrap());
        for e in events {
            changed = true;
            self.handle_event(e);
        }
        if self.restart {
            update::relaunch();
            cx.quit();
            return;
        }
        if changed {
            cx.notify();
        }
    }

    fn handle_event(&mut self, e: Event) {
        match e {
            Event::Deleted { ok, failed, freed } => {
                self.busy = None;
                let cur = self.cursor.map(|i| self.rows[i].item.path.clone());
                self.rows.retain(|r| !ok.contains(&r.item.path));
                self.cursor = cur.and_then(|p| self.rows.iter().position(|r| r.item.path == p));
                self.freed_session += freed;
                let before = self.totals.bytes;
                self.totals = auto::add_freed(freed, ok.len() as u64);
                self.notice = Some(if failed.is_empty() {
                    let so_far = if before > 0 { format!(" {} freed with TidyDeps so far.", auto::rounded_size(self.totals.bytes)) } else { String::new() };
                    (format!("Cleared {} items and got back {}.{so_far}", ok.len(), fmt_bytes(freed)), false)
                } else {
                    let hint = if self.mode == DeleteMode::Trash {
                        " Drives without a Recycle Bin or Trash (some USB and SD cards) need permanent delete."
                    } else {
                        " Some files may be in use or need admin rights."
                    };
                    (
                        format!("Cleared {} ({}), {} failed: {}.{hint}", ok.len(), fmt_bytes(freed), failed.len(), failed[0].1),
                        true,
                    )
                });
            }
            Event::Scheduled(Ok(on)) => {
                self.auto_busy = None;
                self.scheduled = Some(on);
                self.auto.enabled = on;
                auto::save(&self.auto);
                self.notice = Some((
                    if on {
                        format!("Auto-clean is on. It runs daily at {} in the background.", schedule::RUN_TIME)
                    } else {
                        "Auto-clean is off and the background task was removed.".into()
                    },
                    false,
                ));
            }
            Event::Scheduled(Err(msg)) => {
                self.auto_busy = None;
                self.notice = Some((format!("Couldn't change the background task: {msg}"), true));
            }
            Event::ScheduleState(on) => self.scheduled = Some(on),
            Event::Preview(items) => {
                self.auto_busy = None;
                self.preview = Some(items);
            }
            Event::UpdateChecked { result, manual } => {
                self.update = match result {
                    Ok(Some(u)) => UpdateState::Available(u),
                    Ok(None) => UpdateState::UpToDate,
                    // A failed check in the background stays quiet; one you asked for says why.
                    Err(e) if manual => UpdateState::Failed(e),
                    Err(_) => UpdateState::Idle,
                };
            }
            Event::UpdateInstalled(Ok(())) => self.restart = true,
            Event::UpdateInstalled(Err(e)) => {
                self.update = UpdateState::Failed(e.clone());
                self.notice = Some((e, true));
            }
            Event::Ports(r) => self.ports_loaded(r),
            Event::PortStopped { port, name, result } => self.port_stopped(port, name, result),
            Event::AutoRan(run) => {
                self.auto_busy = None;
                self.preview = None;
                self.notice = Some(match &run.note {
                    Some(n) => (n.clone(), true),
                    None => (format!("Auto-clean cleared {} items ({}).", run.items, fmt_bytes(run.bytes)), false),
                });
                self.history = auto::history();
                self.totals = auto::totals();
            }
        }
    }

    // ------------------------------------------------ list model

    fn rebuild_lines(&mut self) {
        let filters = &self.filters;
        let hit = |r: &Row| passes(filters, &r.item);
        self.lines.clear();
        for g in Group::ORDER {
            let ix: Vec<usize> = self.rows.iter().enumerate().filter(|(_, r)| Group::of(&r.item) == g && hit(r)).map(|(i, _)| i).collect();
            if ix.is_empty() {
                continue;
            }
            let bytes = ix.iter().map(|&i| self.rows[i].item.bytes).sum();
            self.lines.push(Line::Head(g, ix.len(), bytes));
            self.lines.extend(ix.into_iter().map(Line::Item));
        }
        let shown = |c: usize| self.lines.iter().any(|l| matches!(l, Line::Item(i) if *i == c));
        if !self.cursor.is_some_and(shown) {
            self.cursor = self.lines.iter().find_map(|l| if let Line::Item(i) = l { Some(*i) } else { None });
        }
    }

    /// Filters worth offering for the current query, with what each would show.
    fn rebuild_suggestions(&mut self) {
        let drives: Vec<PathBuf> = self.volumes.iter().map(|v| v.mount.clone()).collect();
        self.sugs = suggest(&self.rows, &self.filters, self.editing, &self.query, &drives);
        self.sug_cursor = self.sug_cursor.filter(|_| !self.sugs.is_empty()).map(|c| c.min(self.sugs.len() - 1));
    }

    fn pick_suggestion(&mut self, i: usize, close: bool) {
        let close = close || self.editing.is_some();
        if let Some((f, ..)) = self.sugs.get(i).cloned() {
            match self.editing.take() {
                Some(e) if e < self.filters.len() => self.filters[e] = f,
                _ => self.filters.push(f),
            }
        }
        self.query.clear();
        self.sug_cursor = None;
        self.sug_scroll.scroll_to_item(0, ScrollStrategy::Top);
        if close {
            self.suggest_open = false;
            self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    fn edit_chip(&mut self, i: usize) {
        self.page = Page::Results;
        self.editing = Some(i);
        self.suggest_open = true;
        self.query.clear();
        self.sug_cursor = None;
        self.sug_scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    fn close_panel(&mut self) {
        self.suggest_open = false;
        self.editing = None;
        self.query.clear();
    }

    fn move_sug(&mut self, delta: isize) {
        if self.sugs.is_empty() {
            return;
        }
        let next = match self.sug_cursor {
            None => 0,
            Some(c) => (c as isize + delta).clamp(0, self.sugs.len() as isize - 1) as usize,
        };
        self.sug_cursor = Some(next);
        self.sug_scroll.scroll_to_item(next, ScrollStrategy::Nearest);
    }

    fn shown_items(&self) -> Vec<usize> {
        self.lines.iter().filter_map(|l| if let Line::Item(i) = l { Some(*i) } else { None }).collect()
    }

    fn move_cursor(&mut self, delta: isize) {
        let items = self.shown_items();
        if items.is_empty() {
            return;
        }
        let pos = self.cursor.and_then(|c| items.iter().position(|&i| i == c)).unwrap_or(0) as isize;
        let next = items[(pos + delta).clamp(0, items.len() as isize - 1) as usize];
        self.cursor = Some(next);
        if let Some(li) = self.lines.iter().position(|l| matches!(l, Line::Item(i) if *i == next)) {
            // Show the group header too when moving onto a group's first item.
            let target = if li > 0 && matches!(self.lines[li - 1], Line::Head(..)) && delta < 0 { li - 1 } else { li };
            self.list_scroll.scroll_to_item(target, ScrollStrategy::Nearest);
        }
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let cmd = k.modifiers.platform || k.modifiers.control;
        if cmd && let Some(page) = match k.key.as_str() {
            "1" => Some(Page::Results),
            "2" => Some(Page::Storage),
            "3" => Some(Page::Ports),
            _ => None,
        } {
            self.go(page);
            cx.notify();
            return;
        }
        if matches!(self.page, Page::Storage | Page::Ports) {
            if self.tool_key(k, cmd, window, cx) {
                cx.notify();
            }
            return;
        }
        if self.page == Page::Settings && !self.suggest_open {
            if list_only(&k.key, cmd) {
                return;
            }
        }
        if self.suggest_open {
            match k.key.as_str() {
                "escape" if !self.query.is_empty() => {
                    self.query.clear();
                    self.sug_cursor = None;
                }
                "escape" => self.close_panel(),
                "up" => self.move_sug(-1),
                "down" => self.move_sug(1),
                "enter" => match self.sug_cursor {
                    Some(c) => self.pick_suggestion(c, cmd),
                    None if self.editing.is_some() => self.editing = None,
                    None => self.close_panel(),
                },
                "backspace" => {
                    if self.query.pop().is_none() {
                        match self.editing.take() {
                            Some(i) if i < self.filters.len() => {
                                self.filters.remove(i);
                                self.suggest_open = false;
                            }
                            _ => {
                                self.filters.pop();
                            }
                        }
                    }
                    self.sug_cursor = if self.query.is_empty() { None } else { Some(0) };
                }
                "left" if self.query.is_empty() && !self.filters.is_empty() => {
                    let i = self.editing.map_or(self.filters.len() - 1, |i| i.saturating_sub(1));
                    self.edit_chip(i);
                }
                "right" if self.query.is_empty() && self.editing.is_some() => {
                    let i = self.editing.unwrap() + 1;
                    if i < self.filters.len() {
                        self.edit_chip(i);
                    } else {
                        self.editing = None;
                    }
                }
                _ if !cmd => match &k.key_char {
                    Some(ch) if !ch.chars().any(char::is_control) => {
                        self.query.push_str(ch);
                        self.sug_cursor = Some(0);
                        self.sug_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    }
                    _ => return,
                },
                _ => return,
            }
            cx.notify();
            return;
        }
        match k.key.as_str() {
            "escape" => {
                if self.page == Page::Settings {
                    self.page = Page::Results;
                } else {
                    self.filters.clear();
                }
            }
            "f" if cmd => {
                self.page = Page::Results;
                self.suggest_open = true;
            }
            "up" if self.page == Page::Results => self.move_cursor(-1),
            "down" if self.page == Page::Results => self.move_cursor(1),
            "backspace" if cmd => self.request_clear(window, cx),
            "backspace" => {
                self.filters.pop();
            }
            "space" | "enter" if !cmd && self.page == Page::Results => {
                if let Some(r) = self.cursor.and_then(|c| self.rows.get_mut(c)) {
                    r.selected = !r.selected;
                }
            }
            "a" if cmd => {
                for i in self.shown_items() {
                    let kept = auto::is_kept(&self.rows[i].item.path, &self.auto.keep);
                    self.rows[i].selected = !kept;
                }
            }
            "r" if cmd => {
                if let Some(r) = self.cursor.and_then(|c| self.rows.get(c)).filter(|r| r.item.path.exists()) {
                    cx.reveal_path(&r.item.path);
                }
            }
            "k" if cmd => {
                if let Some(c) = self.cursor {
                    self.toggle_keep(c, cx);
                }
            }
            _ if !cmd => match &k.key_char {
                Some(ch) if !ch.chars().any(char::is_control) => {
                    self.page = Page::Results;
                    self.suggest_open = true;
                    self.sug_cursor = Some(0);
                    self.query.push_str(ch);
                }
                _ => return,
            },
            _ => return,
        }
        cx.notify();
    }

    // ------------------------------------------------ Storage and Ports pages

    fn go(&mut self, page: Page) {
        if self.page == page {
            return;
        }
        self.close_panel();
        self.page = page;
        self.tool_query.clear();
        self.notice = None;
        match page {
            Page::Storage if !self.storage_ready() => self.volumes_now = scanner::volumes(),
            Page::Storage => self.rebuild_storage(),
            Page::Ports => self.rebuild_ports(),
            _ => {}
        }
    }

    fn tool_query_changed(&mut self) {
        if self.page == Page::Ports { self.rebuild_ports() } else { self.rebuild_storage() }
    }

    /// Keys on the Storage and Ports pages: typing searches the page itself.
    fn tool_key(&mut self, k: &gpui::Keystroke, cmd: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let searchable = self.page == Page::Ports || self.storage_ready();
        match k.key.as_str() {
            "backspace" if !cmd && !self.tool_query.is_empty() => {
                self.tool_query.pop();
                self.tool_query_changed();
                return true;
            }
            "escape" if !self.tool_query.is_empty() => {
                self.tool_query.clear();
                self.tool_query_changed();
                return true;
            }
            _ => {}
        }
        let used = if self.page == Page::Ports { self.ports_key(&k.key, cmd, window, cx) } else { self.storage_key(&k.key, cmd, cx) };
        if used {
            return true;
        }
        if k.key == "escape" {
            self.go(Page::Results);
            return true;
        }
        match &k.key_char {
            Some(ch) if !cmd && searchable && !ch.chars().any(char::is_control) => {
                self.tool_query.push_str(ch);
                self.tool_query_changed();
                true
            }
            _ => false,
        }
    }

    /// The header's search box on the Storage and Ports pages.
    fn tool_search(&self, t: Theme) -> Div {
        let (hint, note) = match self.page {
            Page::Ports => ("Search by port, project or process", format!("{} ports", self.ports.list.len())),
            _ => ("Search this list", String::new()),
        };
        let caret = || div().w(px(1.5)).h(px(18.)).bg(t.ink);
        div()
            .flex_1()
            .min_w(px(0.))
            .max_w(px(760.))
            .h(px(46.))
            .px_4()
            .flex()
            .items_center()
            .gap_2()
            .overflow_hidden()
            .rounded(px(12.))
            .border_1()
            .border_color(t.line2)
            .bg(t.card)
            .child(div().mr_1().text_size(px(17.)).text_color(t.muted).child("⌕"))
            .child(if self.tool_query.is_empty() {
                div().flex().items_center().child(caret()).child(div().ml(px(6.)).text_color(t.muted).text_size(px(15.)).child(hint))
            } else {
                div().flex().items_center().text_size(px(15.)).child(self.tool_query.clone()).child(caret().ml(px(1.)))
            })
            .child(div().flex_1())
            .child(div().text_size(px(12.5)).text_color(t.muted).child(note))
            .when(!self.tool_query.is_empty(), |d| d.child(kbd("Esc", t)))
    }

    /// Page switcher under the header.
    fn nav(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        div().px_6().pb_2().flex().items_center().gap_1().border_b_1().border_color(t.line).children(
            [(Page::Results, "Clean up", "1"), (Page::Storage, "Storage", "2"), (Page::Ports, "Ports", "3")].into_iter().map(|(page, label, key)| {
                let on = self.page == page;
                div()
                    .id(label)
                    .h(px(28.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(7.))
                    .cursor_pointer()
                    .text_size(px(13.5))
                    .text_color(if on { t.ink } else { t.ink2 })
                    .when(on, |d| d.bg(t.sel).font_weight(FontWeight::MEDIUM))
                    .when(!on, |d| d.hover(|s| s.bg(t.hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.go(page);
                        cx.notify();
                    }))
                    .child(label)
                    .child(div().text_size(px(11.)).text_color(t.muted).child(format!("{MOD} {key}")))
            }),
        )
    }

    // ------------------------------------------------ scanning / clearing

    fn start_scan(&mut self, roots: Vec<PathBuf>, system_wide: bool, cx: &mut Context<Self>) {
        if let Some(h) = self.scan.take() {
            h.stop();
        }
        self.close_panel();
        self.tool_query.clear();
        self.page = Page::Results;
        self.rows.clear();
        self.cursor = None;
        self.dirs_seen = 0;
        self.notice = None;
        self.elapsed = None;
        self.started = Some(Instant::now());
        self.scanning = true;
        self.system_wide = system_wide;
        self.scan = Some(scanner::start(roots, system_wide));
        cx.notify();
    }

    fn scan_all(&mut self, cx: &mut Context<Self>) {
        let fresh = scanner::volumes();
        if fresh.len() != self.volumes.len() {
            self.include = vec![true; fresh.len()];
        }
        self.volumes = fresh;
        let roots = self.volumes.iter().zip(&self.include).filter(|(_, on)| **on).map(|(v, _)| v.mount.clone()).collect();
        self.start_scan(roots, true, cx);
    }

    fn pick_folders(cx: &mut Context<Self>, then: impl FnOnce(&mut Self, Vec<PathBuf>, &mut Context<Self>) + 'static) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some("Choose".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |this, cx| then(this, paths, cx));
            }
        })
        .detach();
    }

    /// What "Clear" would clear now: how many items, and their size.
    fn selected(&self) -> (usize, u64) {
        to_clear(&self.rows, &self.filters).into_iter().fold((0, 0), |(n, b), i| (n + 1, b + self.rows[i].item.bytes))
    }

    fn request_clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (n, bytes) = self.selected();
        if n == 0 || self.busy.is_some() || self.scanning {
            return;
        }
        // Taken now, so what gets cleared is what the question says.
        let targets: Vec<Item> = to_clear(&self.rows, &self.filters).into_iter().map(|i| self.rows[i].item.clone()).collect();
        let (title, detail, button) = match self.mode {
            DeleteMode::Trash => (
                format!("Move {n} items ({}) to the {}?", fmt_bytes(bytes), trash_name()),
                "Everything listed comes back when you reinstall or rebuild. You can restore it until you empty the bin.".to_string(),
                format!("Move to {}", trash_name()),
            ),
            DeleteMode::Permanent => (
                format!("Permanently delete {n} items ({})?", fmt_bytes(bytes)),
                "This skips the bin and can't be undone.".to_string(),
                "Delete permanently".to_string(),
            ),
        };
        let rx = window.prompt(PromptLevel::Warning, &title, Some(&detail), &[button.as_str(), "Cancel"], cx);
        cx.spawn(async move |this, cx| {
            if rx.await == Ok(0) {
                let _ = this.update(cx, |this, cx| this.clear(targets, cx));
            }
        })
        .detach();
    }

    fn clear(&mut self, targets: Vec<Item>, cx: &mut Context<Self>) {
        let mode = self.mode;
        let ev = self.events.clone();
        self.busy = Some(format!("Clearing {} items…", targets.len()));
        self.notice = None;
        std::thread::spawn(move || {
            let results = scanner::clean(&targets, mode);
            let (mut ok, mut failed, mut freed) = (Vec::new(), Vec::new(), 0);
            for (res, it) in results.into_iter().zip(&targets) {
                match res {
                    Ok(()) => {
                        freed += it.bytes;
                        ok.push(it.path.clone());
                    }
                    Err(e) => failed.push((it.path.clone(), e)),
                }
            }
            ev.lock().unwrap().push(Event::Deleted { ok, failed, freed });
        });
        cx.notify();
    }

    fn toggle_keep(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(r) = self.rows.get(ix) else { return };
        let path = r.item.path.clone();
        if auto::is_kept(&path, &self.auto.keep) {
            self.auto.keep.retain(|k| !auto::is_kept(&path, std::slice::from_ref(k)));
        } else {
            let project = path.parent().map(Path::to_path_buf).unwrap_or(path.clone());
            self.auto.keep.push(project);
        }
        auto::save(&self.auto);
        for r in &mut self.rows {
            if auto::is_kept(&r.item.path, &self.auto.keep) {
                r.selected = false;
            }
        }
        cx.notify();
    }

    // ------------------------------------------------ auto-clean actions

    fn update_auto(&mut self, f: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        f(&mut self.auto);
        auto::save(&self.auto);
        self.preview = None;
        cx.notify();
    }

    fn toggle_schedule(&mut self, cx: &mut Context<Self>) {
        if self.auto_busy.is_some() {
            return;
        }
        let turn_on = !self.scheduled.unwrap_or(self.auto.enabled);
        self.auto_busy = Some(if turn_on { "Turning on…" } else { "Turning off…" }.into());
        let ev = self.events.clone();
        std::thread::spawn(move || {
            let r = if turn_on { schedule::install() } else { schedule::uninstall() };
            ev.lock().unwrap().push(Event::Scheduled(r.map(|_| turn_on)));
        });
        cx.notify();
    }

    fn auto_preview(&mut self, cx: &mut Context<Self>) {
        if self.auto_busy.is_some() {
            return;
        }
        self.auto_busy = Some("Scanning…".into());
        let (s, ev) = (self.auto.clone(), self.events.clone());
        std::thread::spawn(move || {
            let items = auto::candidates(&s);
            ev.lock().unwrap().push(Event::Preview(items));
        });
        cx.notify();
    }

    fn auto_run_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.auto_busy.is_some() {
            return;
        }
        let where_to = if self.auto.permanent { "permanently delete".to_string() } else { format!("move to the {}", trash_name()) };
        let rx = window.prompt(
            PromptLevel::Warning,
            "Run auto-clean now?",
            Some(&format!("TidyDeps will scan, then {where_to} everything that matches your rules (unused for {}+ days).", self.auto.days)),
            &["Run now", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if rx.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    this.auto_busy = Some("Cleaning…".into());
                    let (s, ev) = (this.auto.clone(), this.events.clone());
                    std::thread::spawn(move || {
                        let r = auto::run(&s, false);
                        ev.lock().unwrap().push(Event::AutoRan(r));
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn check_for_update(&mut self, cx: &mut Context<Self>) {
        if matches!(self.update, UpdateState::Checking | UpdateState::Installing(_)) {
            return;
        }
        self.update = UpdateState::Checking;
        let ev = self.events.clone();
        std::thread::spawn(move || {
            let result = update::check();
            ev.lock().unwrap().push(Event::UpdateChecked { result, manual: true });
        });
        cx.notify();
    }

    fn install_update(&mut self, cx: &mut Context<Self>) {
        let UpdateState::Available(u) = self.update.clone() else { return };
        if !update::can_install() {
            cx.open_url(update::RELEASES_URL);
            return;
        }
        self.update = UpdateState::Installing(u.version.clone());
        let ev = self.events.clone();
        std::thread::spawn(move || {
            let r = update::install(&u);
            ev.lock().unwrap().push(Event::UpdateInstalled(r));
        });
        cx.notify();
    }

    fn update_bar(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let (version, installing) = match &self.update {
            UpdateState::Available(u) if !self.update_dismissed => (u.version.clone(), false),
            UpdateState::Installing(v) => (v.clone(), true),
            _ => return None,
        };
        let text = if installing {
            format!("Installing TidyDeps {version}… It reopens by itself when it's done.")
        } else {
            format!("TidyDeps {version} is available. You have {}.", update::current())
        };
        let action = if update::can_install() { "Update and restart" } else { "Download" };
        Some(
            div()
                .px_6()
                .py(px(7.))
                .flex()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(t.line)
                .bg(t.ink.opacity(0.04))
                .text_size(px(13.))
                .child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(t.green))
                .child(div().flex_1().child(text))
                .when(!installing, |d| {
                    d.child(link("update-later", "Later", t).on_click(cx.listener(|this, _, _, cx| {
                        this.update_dismissed = true;
                        cx.notify();
                    })))
                    .child(button("update-now", action, true, true, t).on_click(cx.listener(|this, _, _, cx| this.install_update(cx))))
                }),
        )
    }

    fn short(&self, p: &Path) -> String {
        if let Some(home) = &self.home {
            if let Ok(rest) = p.strip_prefix(home) {
                let r = rest.display().to_string();
                return if r.is_empty() { "~".into() } else { format!("~{}{}", std::path::MAIN_SEPARATOR, r) };
            }
        }
        p.display().to_string()
    }

    /// Project name and folder for display: ("webapp", "node_modules").
    fn names(it: &Item) -> (String, String) {
        // Most caches live in a folder just called "Cache": say whose it is.
        if it.category == Category::GlobalCache {
            return (it.ecosystem.to_string(), String::new());
        }
        if !it.category.is_project() {
            return (it.label.clone(), String::new());
        }
        let project = it.path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        (project, it.label.clone())
    }

    fn drive_of(&self, p: &Path) -> String {
        self.volumes
            .iter()
            .filter(|v| p.starts_with(&v.mount))
            .max_by_key(|v| v.mount.as_os_str().len())
            .map(|v| format!("{} {}", v.mount.display(), v.name))
            .unwrap_or_default()
    }
}

// ---------------------------------------------------------------- building blocks

/// The app icon for small sizes (two rings instead of three), decoded once.
fn app_icon() -> Arc<Image> {
    static ICON: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../assets/icon-small.png").to_vec()))).clone()
}

fn title(text: impl Into<SharedString>, size_px: f32, t: Theme) -> Div {
    div().font_family(SERIF).text_size(px(size_px)).line_height(relative(1.15)).text_color(t.ink).child(text.into())
}

fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, filled: bool, enabled: bool, t: Theme) -> Stateful<Div> {
    div()
        .id(id.into())
        .h(px(34.))
        .px(px(14.))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .text_size(px(13.5))
        .font_weight(FontWeight::MEDIUM)
        .when(filled, |d| d.bg(t.ink).text_color(t.paper))
        .when(!filled, |d| d.border_1().border_color(t.line2).text_color(t.ink))
        .child(label.into())
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled && filled, |d| d.cursor_pointer().hover(|s| s.opacity(0.85)))
        .when(enabled && !filled, |d| d.cursor_pointer().hover(|s| s.bg(t.hover)))
}

fn kbd(text: impl Into<SharedString>, t: Theme) -> Div {
    div()
        .flex_shrink_0()
        .px(px(5.))
        .rounded(px(4.))
        .border_1()
        .border_b_2()
        .border_color(t.line2)
        .font_family(MONO)
        .text_size(px(11.))
        .text_color(t.ink2)
        .child(text.into())
}

fn checkbox(on: bool, t: Theme) -> Div {
    checkbox_state(Some(on), t)
}

/// `None` is the mixed state: some of a section is selected.
fn checkbox_state(state: Option<bool>, t: Theme) -> Div {
    let on = state != Some(false);
    div()
        .size(px(15.))
        .flex_shrink_0()
        .rounded(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .when(on, |d| d.bg(t.ink).text_color(t.paper).child(if state.is_none() { "–" } else { "✓" }))
        .when(!on, |d| d.border_1().border_color(t.line2))
}

fn switch(on: bool, t: Theme) -> Div {
    div()
        .w(px(34.))
        .h(px(20.))
        .flex_shrink_0()
        .rounded_full()
        .p(px(2.))
        .flex()
        .bg(if on { t.ink } else { t.line2 })
        .when(on, |d| d.justify_end())
        .child(div().size(px(16.)).rounded_full().bg(t.paper))
}

/// Small uppercase label that sits between a serif section title and its rows.
fn subhead(text: &str, t: Theme) -> Div {
    div()
        .mt_8()
        .mb_1()
        .flex()
        .items_center()
        .gap_3()
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.ink2)
        .child(text.to_uppercase())
        .child(div().flex_1().h(px(1.)).bg(t.line))
}

fn leader(t: Theme) -> Div {
    div().flex_1().min_w(px(12.)).mx_2().mb(px(4.)).border_b_1().border_dashed().border_color(t.line2)
}

/// "label ........ value" row.
fn fact(label: impl Into<SharedString>, value: impl IntoElement, t: Theme) -> Div {
    div()
        .flex()
        .items_end()
        .py(px(5.))
        .text_size(px(13.5))
        .child(div().flex_shrink_0().text_color(t.muted).child(label.into()))
        .child(leader(t))
        .child(div().flex_shrink_0().child(value))
}

fn text_option(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool, t: Theme) -> Stateful<Div> {
    div()
        .id(id.into())
        .cursor_pointer()
        .text_color(if active { t.ink } else { t.muted })
        .when(active, |d| d.underline().font_weight(FontWeight::MEDIUM))
        .hover(|s| s.text_color(t.ink))
        .child(label.into())
}

fn link(id: impl Into<ElementId>, label: impl Into<SharedString>, t: Theme) -> Stateful<Div> {
    div().id(id.into()).flex_shrink_0().cursor_pointer().text_color(t.ink).hover(|s| s.underline()).child(label.into())
}

/// Tooltip: a line of text and, under it, a quieter one.
struct Tip {
    text: SharedString,
    note: SharedString,
    t: Theme,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.t;
        // Padding keeps the card clear of the pointer.
        div().pl_2().pt_2().child(
            div()
                .max_w(px(520.))
                .px_3()
                .py(px(7.))
                .rounded(px(8.))
                .border_1()
                .border_color(t.line2)
                .bg(t.card)
                .shadow_md()
                .font_family(SANS)
                .text_color(t.ink)
                .text_size(px(13.))
                .child(self.text.clone())
                .when(!self.note.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(t.ink2).child(self.note.clone()))),
        )
    }
}

fn tip(text: impl Into<SharedString>, note: impl Into<SharedString>, t: Theme) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (text, note) = (text.into(), note.into());
    move |_, cx| cx.new(|_| Tip { text: text.clone(), note: note.clone(), t }).into()
}

/// A clickable line in a preview pane, with its shortcut.
fn action_row(id: &'static str, label: String, keys: &[&'static str], t: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1()
        .py(px(5.))
        .px_2()
        .mx(px(-8.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(t.hover))
        .child(div().flex_1().child(label))
        .children(keys.iter().map(|k| kbd(*k, t)))
}

/// Tinted group header, one row tall, for the Storage and Ports lists.
fn group_band(label: &str, note: String, right: String, green: bool, t: Theme) -> AnyElement {
    let band = div()
        .w_full()
        .h(px(32.))
        .px_3()
        .flex()
        .items_center()
        .gap_3()
        .rounded(px(8.))
        .bg(if green { t.green.opacity(0.10) } else { t.hover })
        .text_size(px(12.5))
        .child(div().min_w(px(0.)).truncate().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(if green { t.green } else { t.ink2 }).child(label.to_uppercase()))
        .child(div().flex_shrink_0().text_color(t.muted).child(note))
        .child(div().flex_1())
        .child(div().flex_shrink_0().text_color(t.ink2).child(right));
    div().w_full().h(px(ROW_H)).flex().items_end().child(band).into_any_element()
}

/// Debug builds can open on a page: TIDYDEPS_DEV_PAGE=auto | ports | storage[:projects|duplicates|disks].
fn dev_page() -> Option<String> {
    if cfg!(debug_assertions) { std::env::var("TIDYDEPS_DEV_PAGE").ok() } else { None }
}

// ---------------------------------------------------------------- render

impl Render for TidyDeps {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let forced = if cfg!(debug_assertions) { std::env::var("TIDYDEPS_DEV_THEME").ok() } else { None };
        let mode = forced.unwrap_or_else(|| self.auto.mode.clone());
        let dark = match mode.as_str() {
            "dark" => true,
            "light" => false,
            _ => matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
        };
        self.dark = dark;
        let t = Theme::pick(dark);
        self.rebuild_lines();
        if self.suggest_open {
            self.rebuild_suggestions();
        }

        let fresh = self.rows.is_empty() && !self.scanning && self.elapsed.is_none();
        let nothing = self.rows.is_empty() && !self.scanning && self.elapsed.is_some();
        let body = match self.page {
            Page::Settings => self.settings_view(t, cx),
            Page::Storage => self.storage_view(f32::from(window.viewport_size().width), t, cx),
            Page::Ports => self.ports_view(t, cx),
            Page::Results if fresh => self.welcome(t, cx),
            Page::Results if nothing => self.all_clean(t, cx),
            Page::Results => self.results(t, cx),
        };

        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.focus.focus(window, cx)),
            )
            .flex()
            .flex_col()
            .size_full()
            .relative()
            .bg(t.paper)
            .text_color(t.ink)
            .font_family(SANS)
            .text_size(px(14.))
            .child(self.header(t, cx))
            .child(self.nav(t, cx))
            .children(self.update_bar(t, cx))
            .children(self.notice_bar(t))
            .child(div().flex_1().min_h(px(0.)).flex().flex_col().child(body))
            .when(self.page == Page::Results && !fresh && !nothing, |d| d.child(self.footer(t, cx)))
            .when(self.page == Page::Results && self.suggest_open, |d| d.child(self.suggest_overlay(t, cx)))
    }
}

impl TidyDeps {
    fn header(&self, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let can_scan = !self.scanning && self.busy.is_none();
        let shown = self.shown_items();
        let shown_bytes: u64 = shown.iter().map(|&i| self.rows[i].item.bytes).sum();
        let open = self.suggest_open;
        let search = div()
            .id("search")
            .flex_1()
            .min_w(px(0.))
            .max_w(px(760.))
            .h(px(46.))
            .pl_4()
            .pr_3()
            .flex()
            .items_center()
            .gap_2()
            .overflow_hidden()
            .rounded(px(12.))
            .border_1()
            .border_color(if open { t.ink2 } else { t.line2 })
            .bg(t.card)
            .cursor_text()
            .on_click(cx.listener(|this, _, _, cx| {
                this.page = Page::Results;
                if this.editing.is_some() {
                    this.editing = None;
                    this.query.clear();
                } else if this.suggest_open {
                    this.close_panel();
                } else {
                    this.suggest_open = true;
                }
                cx.notify();
            }))
            .child(div().mr_1().text_size(px(17.)).text_color(t.muted).child("⌕"))
            .children(self.filters.iter().enumerate().map(|(i, f)| {
                let editing = self.editing == Some(i);
                let typed = editing && !self.query.is_empty();
                div()
                    .id(("chip", i))
                    .flex_shrink_0()
                    .h(px(32.))
                    .pl(px(9.))
                    .pr(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(7.))
                    .bg(t.sel)
                    .border_1()
                    .border_color(if editing { t.ink2 } else { t.sel })
                    .cursor_pointer()
                    .hover(|s| s.border_color(t.line2))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.edit_chip(i);
                        cx.notify();
                    }))
                    .child(if typed {
                        div()
                            .flex()
                            .items_center()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.query.clone())
                            .child(div().ml(px(1.)).w(px(1.5)).h(px(16.)).bg(t.ink))
                    } else {
                        div()
                            .px(px(1.))
                            .rounded(px(3.))
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .when(editing, |d| d.bg(t.ink2.opacity(0.35)))
                            .child(f.title())
                    })
                    .child(div().text_size(px(11.5)).text_color(t.muted).child(f.kind()))
                    .child(
                        div()
                            .id(("chip-x", i))
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .cursor_pointer()
                            .text_color(t.muted)
                            .hover(|s| s.bg(t.hover).text_color(t.ink))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if i < this.filters.len() {
                                    this.filters.remove(i);
                                }
                                cx.notify();
                            }))
                            .child("×"),
                    )
            }))
            .child(if self.editing.is_some() {
                div().text_color(t.muted).text_size(px(15.)).child("Search…")
            } else if self.query.is_empty() && self.filters.is_empty() {
                div().flex().items_center().child(div().w(px(1.5)).h(px(18.)).bg(t.ink)).child(
                    div().ml(px(6.)).text_color(t.muted).text_size(px(15.)).child("Search or filter by language, project, age, size"),
                )
            } else {
                div()
                    .flex()
                    .items_center()
                    .text_size(px(15.))
                    .child(self.query.clone())
                    .child(div().ml(px(1.)).w(px(1.5)).h(px(18.)).bg(t.ink))
            })
            .child(div().flex_1())
            .child(div().text_size(px(12.5)).text_color(t.muted).child(if self.scanning {
                format!("Scanning · {} folders", commas(self.dirs_seen))
            } else if self.rows.is_empty() {
                String::new()
            } else {
                format!("{} · {}", shown.len(), fmt_bytes(shown_bytes))
            }))
            .when(!open && self.filters.is_empty(), |d| d.child(kbd(format!("{MOD} F"), t)))
            .when(!open && !self.filters.is_empty(), |d| {
                d.child(link("clear-filters", "Clear", t).text_size(px(12.5)).text_color(t.muted).on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.filters.clear();
                    cx.notify();
                })))
            })
            .when(open, |d| d.child(kbd("Esc", t)));

        div()
            .id("header")
            .h(px(if MAC { 76. } else { 72. }))
            .flex_shrink_0()
            .px_6()
            .when(MAC, |d| d.pt(px(14.)))
            .flex()
            .items_center()
            .gap_6()
            .when(MAC, |d| {
                d.on_click(|e: &ClickEvent, window, _| {
                    if e.click_count() == 2 {
                        window.titlebar_double_click();
                    }
                })
            })
            .child(
                div()
                    .w(px(190.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(MAC, |d| d.pl(px(64.)))
                    .child(img(app_icon()).size(px(22.)).flex_shrink_0())
                    .child(title("TidyDeps", 21., t)),
            )
            .child(div().flex_1().min_w(px(0.)).flex().justify_center().map(|d| match self.page {
                Page::Ports => d.child(self.tool_search(t)),
                Page::Storage if self.storage_ready() => d.child(self.tool_search(t)),
                Page::Storage => d,
                _ => d.child(search),
            }))
            .child(
                div()
                    .w(px(190.))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .id("settings-link")
                            .cursor_pointer()
                            .text_size(px(13.5))
                            .text_color(if self.page == Page::Settings { t.ink } else { t.ink2 })
                            .when(self.page == Page::Settings, |d| d.underline())
                            .hover(|s| s.text_color(t.ink))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.go(if this.page == Page::Settings { Page::Results } else { Page::Settings });
                                cx.notify();
                            }))
                            .child("Settings"),
                    )
                    .children(match self.page {
                        Page::Ports => Some(button("p-refresh", "Refresh", false, true, t).on_click(cx.listener(|this, _, _, cx| {
                            this.refresh_ports();
                            cx.notify();
                        }))),
                        Page::Storage if self.storage_busy() || self.storage_ready() => {
                            let label = if self.storage_busy() { "Stop" } else { "New analysis" };
                            Some(button("s-close", label, false, true, t).on_click(cx.listener(|this, _, _, cx| {
                                this.close_storage();
                                cx.notify();
                            })))
                        }
                        Page::Storage => None,
                        _ => Some(if self.scanning {
                        button("stop", "Stop", false, true, t).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(h) = &this.scan {
                                h.stop();
                            }
                            cx.notify();
                        }))
                    } else {
                        button("scan", "Scan", true, can_scan, t).when(can_scan, |b| b.on_click(cx.listener(|this, _, _, cx| this.scan_all(cx))))
                    }),
                    }),
            )
    }

    fn notice_bar(&self, t: Theme) -> Option<Div> {
        self.notice.clone().map(|(text, err)| {
            let col = if err { t.red } else { t.green };
            div()
                .px_6()
                .py(px(9.))
                .flex()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(t.line)
                .bg(col.opacity(0.08))
                .text_size(px(13.))
                .child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(col))
                .child(div().text_color(if err { col } else { t.ink }).child(text))
        })
    }

    fn welcome(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let can_scan = self.busy.is_none();
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_4()
            .px_8()
            .child(title("Find what your builds left behind", 34., t))
            .child(
                div()
                    .max_w(px(520.))
                    .text_center()
                    .text_size(px(15.))
                    .text_color(t.ink2)
                    .child("TidyDeps looks for node_modules, target, build output, caches and old installers on every drive. Nothing is removed until you say so."),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .mt_2()
                    .child(button("w-scan", "Scan all drives", true, can_scan, t).h(px(40.)).px_5().on_click(cx.listener(|this, _, _, cx| this.scan_all(cx))))
                    .child(button("w-folder", "Choose a folder…", false, can_scan, t).h(px(40.)).on_click(cx.listener(|_, _, _, cx| {
                        Self::pick_folders(cx, |this, paths, cx| this.start_scan(paths, false, cx))
                    }))),
            )
            .child(div().mt_4().flex().gap_2().items_center().text_size(px(12.5)).text_color(t.muted).child("Then type to filter, or use").child(kbd("↑", t)).child(kbd("↓", t)).child("and").child(kbd("Space", t)))
            .into_any_element()
    }

    /// A scan finished and found nothing worth clearing.
    fn all_clean(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let can_scan = self.busy.is_none();
        let scope = if self.system_wide {
            let n = self.include.iter().filter(|b| **b).count();
            if n == 1 { "1 drive".to_string() } else { format!("{n} drives") }
        } else {
            "the folder you chose".to_string()
        };
        let took = self.elapsed.map(|e| format!(" in {:.1}s", e.as_secs_f32())).unwrap_or_default();
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_4()
            .px_8()
            .child(title("Nothing to clean up", 34., t))
            .child(
                div()
                    .max_w(px(520.))
                    .text_center()
                    .text_size(px(15.))
                    .text_color(t.ink2)
                    .child(format!(
                        "TidyDeps checked {scope}{took} and found no dependencies, build output, caches or old installers. Try another drive or folder, or scan again after your next build."
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .mt_2()
                    .child(button("e-scan", "Scan all drives", true, can_scan, t).h(px(40.)).px_5().on_click(cx.listener(|this, _, _, cx| this.scan_all(cx))))
                    .child(button("e-folder", "Choose a folder…", false, can_scan, t).h(px(40.)).on_click(cx.listener(|_, _, _, cx| {
                        Self::pick_folders(cx, |this, paths, cx| this.start_scan(paths, false, cx))
                    }))),
            )
            .child(
                div()
                    .mt_2()
                    .text_size(px(12.5))
                    .text_color(t.muted)
                    .child("Turn drives on or off in Settings."),
            )
            .into_any_element()
    }

    fn results(&mut self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let list: AnyElement = if self.lines.is_empty() {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .text_color(t.muted)
                .child(if self.scanning {
                    let tail: String = self.current.chars().rev().take(60).collect::<Vec<_>>().into_iter().rev().collect();
                    format!("Looking in {tail}")
                } else if !self.filters.is_empty() {
                    "Nothing matches these filters.".into()
                } else {
                    "Nothing to clear here.".into()
                })
                .into_any_element()
        } else {
            uniform_list(
                "lines",
                self.lines.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| range.map(|li| this.render_line(li, t, cx)).collect::<Vec<_>>()),
            )
            .track_scroll(&self.list_scroll)
            .flex_1()
            .px_5()
            .py_2()
            .into_any_element()
        };
        div()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .child(div().flex_1().min_w(px(0.)).flex().flex_col().border_r_1().border_color(t.line).child(list))
            .child(self.preview_pane(t, cx))
            .into_any_element()
    }

    fn suggest_panel(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let sep = || div().text_color(t.line2).child("·");
        if let Some(e) = self.editing {
            let hints = div()
                .h(px(40.))
                .flex_shrink_0()
                .px_4()
                .flex()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(t.line)
                .text_size(px(12.5))
                .text_color(t.muted)
                .child(kbd("↵", t))
                .child("replace")
                .child(sep())
                .child(kbd("↑↓", t))
                .child("navigate")

                .child(sep())
                .child(kbd("Esc", t))
                .child("cancel")
                .child(div().flex_1())
                .child(div().text_color(t.ink2).child(format!("Editing {}", self.filters.get(e).map_or("", |f| f.kind()).to_lowercase())))
                .child(div().w_3())
                .child(link("sug-remove", "Remove", t).text_color(t.red).on_click(cx.listener(move |this, _, _, cx| {
                    if e < this.filters.len() {
                        this.filters.remove(e);
                    }
                    this.close_panel();
                    cx.notify();
                })));
            return self.panel_box(hints, t, cx);
        }
        let hints = div()
            .h(px(40.))
            .flex_shrink_0()
            .px_4()
            .flex()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(t.line)
            .text_size(px(12.5))
            .text_color(t.muted)
            .child(kbd("↵", t))
            .child("add filter")
            .child(sep())
            .child(kbd(format!("{MOD} ↵"), t))
            .child("add & close")
            .child(sep())
            .child(kbd("↑↓", t))
            .child("navigate")
            .child(div().flex_1())
            .when(self.scanning, |d| d.child(div().text_color(t.green).child("Scan is still running")).child(div().w_2()))
            .when(!self.filters.is_empty(), |d| {
                d.child(link("sug-clear", "Clear filters", t).text_color(t.ink2).on_click(cx.listener(|this, _, _, cx| {
                    this.filters.clear();
                    cx.notify();
                })))
            })
            .child(div().w_2())
            .child(link("sug-done", "Show results", t).font_weight(FontWeight::MEDIUM).on_click(cx.listener(|this, _, _, cx| {
                this.close_panel();
                cx.notify();
            })));
        self.panel_box(hints, t, cx)
    }

    /// The dropdown card: hint bar on top, then a list capped in height.
    fn panel_box(&self, hints: Div, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let list_h = if self.sugs.is_empty() { 96. } else { (self.sugs.len() as f32 * 62. + 20.).min(380.) };
        div()
            .w_full()
            .max_w(px(760.))
            .mt(px(6.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(12.))
            .border_1()
            .border_color(t.line2)
            .bg(t.card)
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(hints)
            .child(div().h(px(list_h)).flex().flex_col().child(self.sug_list(t, cx)))
            .into_any_element()
    }

    /// Floats the dropdown under the search box; clicking outside closes it.
    fn suggest_overlay(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let top = if MAC { 76. } else { 72. } - 10.;
        div()
            .absolute()
            .top(px(top))
            .left_0()
            .right_0()
            .bottom_0()
            .px_6()
            .flex()
            .gap_6()
            .bg(t.paper.opacity(0.45))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close_panel();
                    this.focus.focus(window, cx);
                    cx.notify();
                }),
            )
            .child(div().w(px(190.)).flex_shrink_0())
            .child(div().flex_1().min_w(px(0.)).flex().items_start().justify_center().child(self.suggest_panel(t, cx)))
            .child(div().w(px(190.)).flex_shrink_0())
    }

    fn sug_list(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.sugs.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.muted)
                .child(no_suggestions(self.rows.len(), self.scanning, self.editing.is_some()))
                .into_any_element()
        } else {
            uniform_list(
                "sugs",
                self.sugs.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| range.map(|i| this.render_sug(i, t, cx)).collect::<Vec<_>>()),
            )
            .track_scroll(&self.sug_scroll)
            .flex_1()
            .px_2()
            .py_2()
            .into_any_element()
        }
    }

    fn render_sug(&self, i: usize, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let (f, n, bytes) = &self.sugs[i];
        let cur = self.sug_cursor == Some(i);
        let current = self.editing.and_then(|e| self.filters.get(e)) == Some(f);
        div()
            .id(("sug", i))
            .w_full()
            .h(px(62.))
            .px_3()
            .flex()
            .items_center()
            .gap_4()
            .rounded(px(10.))
            .cursor_pointer()
            .when(cur, |d| d.bg(t.sel))
            .when(!cur, |d| d.hover(|s| s.bg(t.hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.pick_suggestion(i, true);
                cx.notify();
            }))
            .child(
                div()
                    .px(px(12.))
                    .py(px(5.))
                    .flex()
                    .flex_col()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if cur { t.line2 } else { t.line })
                    .bg(t.card)
                    .child(div().text_size(px(15.)).font_weight(FontWeight::MEDIUM).child(f.title()))
                    .child(div().text_size(px(12.)).text_color(t.muted).child(f.kind())),
            )
            .when(current, |d| d.child(div().text_size(px(12.5)).text_color(t.muted).child("current")))
            .child(div().flex_1())
            .child(div().text_size(px(12.5)).text_color(t.muted).child(match n {
                0 => "no matches".to_string(),
                1 => "1 item".to_string(),
                n => format!("{n} items"),
            }))
            .child(div().w(px(90.)).flex().justify_end().font_family(MONO).text_size(px(13.)).child(if *n > 0 { fmt_bytes(*bytes) } else { String::new() }))
            .child(div().w(px(24.)).flex().justify_end().when(cur, |d| d.child(kbd("↵", t))))
            .into_any_element()
    }

    fn render_line(&self, li: usize, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        match self.lines[li] {
            Line::Head(g, n, bytes) => {
                let members: Vec<usize> =
                    self.lines[li + 1..].iter().map_while(|l| if let Line::Item(i) = l { Some(*i) } else { None }).collect();
                let state = group_state(&self.rows, &members, &self.auto.keep);
                let tint = match g {
                    Group::Suggested => t.green.opacity(0.10),
                    Group::Review => t.amber.opacity(0.10),
                    _ => t.hover,
                };
                let band = div()
                    .w_full()
                    .h(px(32.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded(px(8.))
                    .bg(tint)
                    .text_size(px(12.5))
                    .child(
                        div()
                            .id(("head-cb", li))
                            .p_1()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let all = state == Some(true);
                                for &i in &members {
                                    let kept = auto::is_kept(&this.rows[i].item.path, &this.auto.keep);
                                    this.rows[i].selected = !all && !kept;
                                }
                                cx.notify();
                            }))
                            .child(checkbox_state(state, t)),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(match g {
                                Group::Suggested => t.green,
                                Group::Review => t.amber,
                                _ => t.ink2,
                            })
                            .child(g.label().to_uppercase()),
                    )
                    .child(div().text_color(t.muted).child(if n == 1 { "1 item".to_string() } else { format!("{n} items") }))
                    .child(div().flex_1())
                    .child(div().text_color(t.ink2).font_family(MONO).child(fmt_bytes(bytes)));
                // Headers sit low in their row so each group reads as one block.
                div().w_full().h(px(ROW_H)).flex().items_end().child(band).into_any_element()
            }
            Line::Item(ix) => {
                let r = &self.rows[ix];
                let it = &r.item;
                let (name, folder) = Self::names(it);
                let cur = self.cursor == Some(ix);
                let kept = auto::is_kept(&it.path, &self.auto.keep);
                div()
                    .id(("row", ix))
                    .w_full()
                    .h(px(ROW_H))
                    .pl(px(34.))
                    .pr_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(cur, |d| d.bg(t.sel))
                    .when(!cur, |d| d.hover(|s| s.bg(t.hover)))
                    // Many rows share a name ("app node_modules"): the path tells them apart.
                    .when(it.command_text().is_none(), |d| d.tooltip(tip(self.short(&it.path), String::new(), t)))
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        if this.cursor == Some(ix) || e.click_count() == 2 {
                            if let Some(r) = this.rows.get_mut(ix) {
                                r.selected = !r.selected;
                            }
                        }
                        this.cursor = Some(ix);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id(("cb", ix))
                            .p_1()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(r) = this.rows.get_mut(ix) {
                                    r.selected = !r.selected;
                                }
                                this.cursor = Some(ix);
                                cx.notify();
                            }))
                            .child(checkbox(r.selected, t)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).child(name))
                            .when(!folder.is_empty(), |d| d.child(div().flex_shrink_0().text_color(t.ink2).child(folder)))
                            .child(div().truncate().text_size(px(12.5)).text_color(t.muted).child(ago(it.idle_days)))
                            .when(kept, |d| d.child(div().flex_shrink_0().text_size(px(12.)).text_color(t.muted).child("· kept"))),
                    )
                    .child(div().flex_shrink_0().font_family(MONO).text_size(px(13.)).child(fmt_bytes(it.bytes)))
                    .into_any_element()
            }
        }
    }

    fn preview_pane(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let pane = div().w(px(400.)).flex_shrink_0().px_8().py_6().flex().flex_col();
        let Some(ix) = self.cursor else {
            return pane.child(title("Nothing picked", 24., t)).child(div().mt_2().text_color(t.muted).child("Move through the list with the arrow keys to see details here."));
        };
        let r = &self.rows[ix];
        let it = &r.item;
        let (name, folder) = Self::names(it);
        let kept = auto::is_kept(&it.path, &self.auto.keep);
        let path_reveal = it.path.clone();
        let can_reveal = it.path.exists();
        let command = it.command_text();
        // Where it lives: the project folder, or the tool for things that aren't folders (Docker).
        let place = if can_reveal { it.path.parent().map(|p| self.short(p)).unwrap_or_default() } else { "managed by the tool".into() };
        pane.child(div().text_size(px(12.5)).text_color(t.muted).truncate().child(if it.category == Category::GlobalCache { self.short(&it.path) } else { format!("{} · {place}", it.ecosystem) }))
            .child({
                // Long names (installers, versioned folders) get a smaller size, and every part is capped
                // at the pane's width so text wraps inside it instead of running past the edge.
                let size = if name.chars().count() + folder.chars().count() > 22 { 22. } else { 30. };
                div()
                    .mt_1()
                    .w_full()
                    .min_w(px(0.))
                    .flex()
                    .flex_wrap()
                    .gap_x_2()
                    .child(title(name, size, t).max_w_full().min_w(px(0.)))
                    .when(!folder.is_empty(), |d| d.child(title(format!("/ {folder}"), size, t).text_color(t.muted).max_w_full().min_w(px(0.))))
            })
            .child(div().mt_3().mb_4().font_family(MONO).text_size(px(26.)).child(fmt_bytes(it.bytes)))
            .when(it.suggested, |d| d.child(div().mb_3().text_size(px(13.)).text_color(t.green).child(format!("Suggested · {}", it.reason))))
            .when(it.risk == Risk::Review && !it.suggested, |d| {
                // Tools explain their own risk; project folders get the general warning.
                let text = match it.reason.strip_prefix("Review: ") {
                    Some(why) if !it.category.is_project() || crate::rules::app_owned(&it.path) => format!("Check before clearing: {why}."),
                    _ => "Check before clearing: this can hold things you made.".into(),
                };
                d.child(div().mb_3().text_size(px(13.)).text_color(t.amber).child(text))
            })
            .when(it.uncommitted, |d| d.child(div().mb_3().text_size(px(13.)).text_color(t.muted).child("This repo has uncommitted changes, so it isn't pre-selected or auto-cleaned.")))
            .when(it.idle_days.is_some(), |d| d.child(fact("Last change", ago(it.idle_days), t)))
            .child(fact("Comes back with", div().font_family(MONO).text_size(px(12.5)).child(regen(it)), t))
            .when_some(command, |d, cmd| {
                d.child(fact("Cleared with", div().font_family(MONO).text_size(px(12.5)).child(cmd), t))
                    .child(div().mt_1().text_size(px(12.5)).text_color(t.muted).child(format!("Runs the tool's own cleanup, so it can't be restored from the {}.", trash_name())))
            })
            .when(can_reveal, |d| d.child(fact("Drive", self.drive_of(&it.path), t)))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .text_size(px(13.5))
                    .child(action_row("a-sel", if r.selected { "Deselect".into() } else { "Select".into() }, &["Space"], t).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(r) = this.rows.get_mut(ix) {
                            r.selected = !r.selected;
                        }
                        cx.notify();
                    })))
                    .child(action_row("a-keep", if kept { "Stop keeping this project".into() } else { "Keep this project".into() }, &[MOD, "K"], t).on_click(
                        cx.listener(move |this, _, _, cx| this.toggle_keep(ix, cx)),
                    ))
                    .when(can_reveal, |d| {
                        d.child(action_row("a-reveal", format!("Reveal in {}", file_manager()), &[MOD, "R"], t).on_click(move |_, _, cx| cx.reveal_path(&path_reveal)))
                    }),
            )
    }

    fn footer(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let (n, bytes) = self.selected();
        let hidden = self.rows.iter().filter(|r| r.selected).count() - n;
        let permanent = self.mode == DeleteMode::Permanent;
        let can_clear = n > 0 && self.busy.is_none() && !self.scanning;
        let label = self.busy.clone().unwrap_or_else(|| format!("Clear {}", fmt_bytes(bytes)));
        div()
            .h(px(56.))
            .flex_shrink_0()
            .px_6()
            .flex()
            .items_center()
            .gap_4()
            .border_t_1()
            .border_color(t.line)
            .child(div().text_size(px(13.5)).child(format!("{n} selected")))
            .when(hidden > 0, |d| {
                d.child(div().text_size(px(12.5)).text_color(t.muted).child(format!("{hidden} more hidden by your filters won't be cleared")))
            })
            .child(div().flex_1())
            .child(div().text_size(px(12.5)).text_color(if permanent { t.red } else { t.muted }).child(if self.scanning {
                "You can clear when the scan finishes".to_string()
            } else if permanent {
                "Deletes permanently".to_string()
            } else {
                format!("Moves to the {}", trash_name())
            }))
            .child(
                button("clear", label, true, can_clear, t)
                    .min_w(px(130.))
                    .when(permanent, |b| b.bg(t.red).text_color(c(0xffffff)))
                    .when(can_clear, |b| b.on_click(cx.listener(|this, _, window, cx| this.request_clear(window, cx)))),
            )
    }

    // ------------------------------------------------ auto-clean view

    fn settings_view(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let s = self.auto.clone();
        let on = self.scheduled.unwrap_or(s.enabled);
        let busy = self.auto_busy.clone();
        let can = busy.is_none();

        let section = |name: &'static str| div().mt_12().pb_3().border_b_2().border_color(t.line2).child(title(name, 24., t));
        let row = |label: &'static str, detail: Option<String>| {
            div()
                .py_3()
                .flex()
                .items_center()
                .justify_between()
                .gap_6()
                .border_b_1()
                .border_color(t.line)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w(px(0.))
                        .child(div().child(label))
                        .when_some(detail, |d, s| d.child(div().text_size(px(12.5)).text_color(t.muted).child(s))),
                )
        };
        let cat_row = |id: &'static str, label: &'static str, detail: &'static str, value: bool, f: fn(&mut Settings)| {
            row(label, Some(detail.into())).child(
                div().id(id).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.update_auto(f, cx))).child(switch(value, t)),
            )
        };

        let status = match (&busy, on) {
            (Some(b), _) if b.starts_with("Turning") => b.clone(),
            (_, true) => format!("On. Runs every day at {} in the background, even with TidyDeps closed.", schedule::RUN_TIME),
            (_, false) => "Off. Turn it on to clear unused folders on a schedule.".into(),
        };

        let mut content = div()
            .max_w(px(720.))
            .w_full()
            .px_8()
            .pt_8()
            .pb_12()
            .flex()
            .flex_col()
            .child(title("Settings", 34., t))
            .child(section("Appearance"))
            .child(
                row("Theme", Some("Catppuccin Latte and Mocha".into())).child(div().flex().gap_4().children([("light", "Light", false), ("dark", "Dark", true)].into_iter().map(
                    |(id, label, dark)| {
                        text_option(SharedString::from(format!("mode-{id}")), label, self.dark == dark, t)
                            .on_click(cx.listener(move |this, _, _, cx| this.update_auto(|s| s.mode = id.into(), cx)))
                    },
                ))),
            )
            .child(section("Drives"))
            .children(self.volumes.iter().enumerate().map(|(i, v)| {
                let on = self.include.get(i).copied().unwrap_or(true);
                row_owned(format!("{} {}", v.mount.display(), v.name), Some(format!("{} free of {}{}", fmt_bytes(v.free), fmt_bytes(v.total), if v.external { " · external" } else { "" })), t).child(
                    div()
                        .id(("vol", i))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(b) = this.include.get_mut(i) {
                                *b = !*b;
                            }
                            cx.notify();
                        }))
                        .child(switch(on, t)),
                )
            }))
            .child(
                row("Scan one folder", Some("Instead of whole drives".into())).child(button("folder", "Choose folder…", false, self.busy.is_none() && !self.scanning, t).on_click(
                    cx.listener(|_, _, _, cx| Self::pick_folders(cx, |this, paths, cx| this.start_scan(paths, false, cx))),
                )),
            )
            .child(section("Clearing"))
            .child(
                row("Send cleared items to", Some("Applies to the Clear button".into())).child(
                    div()
                        .flex()
                        .gap_4()
                        .child(text_option("m-trash", trash_name(), self.mode == DeleteMode::Trash, t).on_click(cx.listener(|this, _, _, cx| {
                            this.mode = DeleteMode::Trash;
                            cx.notify();
                        })))
                        .child(text_option("m-perm", "Permanent", self.mode == DeleteMode::Permanent, t).on_click(cx.listener(|this, _, _, cx| {
                            this.mode = DeleteMode::Permanent;
                            cx.notify();
                        }))),
                ),
            )
            .child(section(if MAC { "Menu bar" } else { "System tray" }))
            .child(
                row_owned(
                    if MAC { "Show in the menu bar".into() } else { "Show in the system tray".into() },
                    Some("Keeps TidyDeps running there when you close the window. Applies the next time TidyDeps opens.".into()),
                    t,
                )
                .child(
                    div()
                        .id("tray")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.update_auto(|s| s.tray = !s.tray, cx)))
                        .child(switch(self.auto.tray, t)),
                ),
            )
            .child(
                row("Warn when a drive is almost full", Some("A notification when an internal drive drops under 10% free, at most once a day. Needs the icon above.".into())).child(
                    div()
                        .id("disk-alerts")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.update_auto(|s| s.disk_alerts = !s.disk_alerts, cx)))
                        .child(switch(self.auto.disk_alerts, t)),
                ),
            )
            .child(section("Auto-clean"))
            .child(
                div()
                    .id("master")
                    .mt_3()
                    .p_4()
                    .flex()
                    .items_center()
                    .gap_4()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(t.line2)
                    .bg(t.card)
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_schedule(cx)))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().text_size(px(15.)).font_weight(FontWeight::MEDIUM).child("Clean automatically")),
                            )
                            .child(div().text_size(px(13.)).text_color(if on { t.green } else { t.muted }).child(status)),
                    )
                    .child(switch(on, t)),
            )
            .child(subhead("Rules", t))
            .child(
                row("Clear items unused for", Some("Counted from the last change to the project itself".into())).child(div().flex().gap_4().children(
                    auto::DAY_CHOICES.iter().map(|&(d, label)| {
                        text_option(("days", d as usize), label, s.days == d, t).on_click(cx.listener(move |this, _, _, cx| this.update_auto(|s| s.days = d, cx)))
                    }),
                )),
            )
            .child(cat_switch_row(cat_row, &s))
            .child(
                row("Send to", Some("Folders marked \u{201c}check before clearing\u{201d} are never auto-cleared".into())).child(
                    div()
                        .flex()
                        .gap_4()
                        .child(text_option("a-trash", trash_name(), !s.permanent, t).on_click(cx.listener(|this, _, _, cx| this.update_auto(|s| s.permanent = false, cx))))
                        .child(text_option("a-perm", "Permanent", s.permanent, t).on_click(cx.listener(|this, _, _, cx| this.update_auto(|s| s.permanent = true, cx)))),
                ),
            )
            .child(subhead("Where", t))
            .child(
                row("Look in", Some(if s.folders.is_empty() { "Every drive, including external ones".into() } else { format!("{} chosen folders", s.folders.len()) })).child(
                    button("add-folder", "Add folder…", false, true, t).on_click(cx.listener(|_, _, _, cx| {
                        Self::pick_folders(cx, |this, paths, cx| {
                            this.update_auto(
                                |s| {
                                    for p in paths {
                                        if !s.folders.contains(&p) {
                                            s.folders.push(p);
                                        }
                                    }
                                },
                                cx,
                            )
                        })
                    })),
                ),
            );
        for (i, f) in s.folders.iter().enumerate() {
            content = content.child(
                div()
                    .py_2()
                    .flex()
                    .border_b_1()
                    .border_color(t.line)
                    .child(div().flex_1().font_family(MONO).text_size(px(12.5)).child(self.short(f)))
                    .child(link(("rm-f", i), "Remove", t).text_color(t.muted).on_click(cx.listener(move |this, _, _, cx| {
                        this.update_auto(
                            |s| {
                                s.folders.remove(i);
                            },
                            cx,
                        )
                    }))),
            );
        }

        content = content.child(subhead("Never clean", t));
        if s.keep.is_empty() {
            content = content.child(
                div().py_3().text_size(px(13.)).text_color(t.muted).child(format!("Nothing protected yet. Pick an item in the list and press {MOD} K to keep its project.")),
            );
        }
        for (i, k) in s.keep.iter().enumerate() {
            content = content.child(
                div()
                    .py_2()
                    .flex()
                    .border_b_1()
                    .border_color(t.line)
                    .child(div().flex_1().font_family(MONO).text_size(px(12.5)).child(self.short(k)))
                    .child(link(("rm-k", i), "Remove", t).text_color(t.muted).on_click(cx.listener(move |this, _, _, cx| {
                        this.update_auto(
                            |s| {
                                s.keep.remove(i);
                            },
                            cx,
                        )
                    }))),
            );
        }

        content = content.child(subhead("Preview", t)).child(
            row(
                "What your rules match right now",
                Some(match (&busy, &self.preview) {
                    (Some(b), _) if !b.starts_with("Turning") => b.clone(),
                    (_, Some(p)) => format!("{} items · {}", p.len(), fmt_bytes(p.iter().map(|i| i.bytes).sum())),
                    _ => "Nothing is removed by a preview".into(),
                }),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(button("preview", "Preview", false, can, t).when(can, |b| b.on_click(cx.listener(|this, _, _, cx| this.auto_preview(cx)))))
                    .child(button("run-now", "Run now", true, can, t).when(can, |b| b.on_click(cx.listener(|this, _, window, cx| this.auto_run_now(window, cx))))),
            ),
        );
        if let Some(p) = &self.preview {
            for it in p.iter().take(8) {
                let (name, folder) = Self::names(it);
                content = content.child(
                    div()
                        .py(px(7.))
                        .flex()
                        .items_end()
                        .text_size(px(13.5))
                        .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).child(name))
                        .child(div().flex_shrink_0().ml_2().text_color(t.ink2).child(folder))
                        .child(div().flex_shrink_0().ml_2().text_size(px(12.5)).text_color(t.muted).child(ago(it.idle_days)))
                        .child(leader(t))
                        .child(div().font_family(MONO).text_size(px(12.5)).child(fmt_bytes(it.bytes))),
                );
            }
            if p.len() > 8 {
                content = content.child(div().py_1().text_size(px(12.5)).text_color(t.muted).child(format!("and {} more", p.len() - 8)));
            }
        }

        content = content.child(subhead("How it runs in the background", t)).child(div().pt_3().flex().flex_col().gap_2().children(
            schedule::how_it_works().iter().map(|step| div().relative().pl_4().text_size(px(13.5)).text_color(t.ink2).child(
                div().absolute().left(px(2.)).top(px(10.)).w(px(6.)).h(px(1.)).bg(t.muted),
            ).child(*step)),
        ));

        content = content.child(subhead("History", t));
        if self.history.is_empty() {
            content = content.child(div().py_3().text_size(px(13.)).text_color(t.muted).child("No runs yet."));
        }
        for r in self.history.iter().take(8) {
            content = content.child(fact(
                format!("{} · {}", fmt_date(r.at), if r.scheduled { "scheduled" } else { "manual" }),
                div().text_color(if r.note.is_some() { t.amber } else { t.ink }).child(match &r.note {
                    Some(n) => n.clone(),
                    None => format!("{} items · {}{}", r.items, fmt_bytes(r.bytes), if r.failed > 0 { format!(" · {} failed", r.failed) } else { String::new() }),
                }),
                t,
            ));
        }

        // Freed so far: the running total.
        content = content.child(section("Freed so far"));
        content = if self.totals.bytes == 0 {
            content.child(row("Nothing cleared yet", Some("Your running total shows up here after the first clear.".into())))
        } else {
            let tot = self.totals.clone();
            let since = if tot.since > 0 { format!(" since {}", fmt_date(tot.since).split(" · ").next().unwrap_or_default()) } else { String::new() };
            content.child(
                row_owned(
                    format!("{} freed", auto::rounded_size(tot.bytes)),
                    Some(format!("{} items{since}, by hand and by auto-clean", commas(tot.items))),
                    t,
                )
            )
        };

        // About: the version and its updates.
        let build = cfg!(debug_assertions).then(|| "Development build".to_string());
        content = content.child(section("About")).child(row_owned(format!("TidyDeps {}", env!("CARGO_PKG_VERSION")), build, t));
        let (update_detail, update_control) = match &self.update {
            UpdateState::Checking => ("Checking…".to_string(), None),
            UpdateState::Installing(v) => (format!("Installing {v}…"), None),
            UpdateState::Available(u) => (
                format!("Version {} is available.", u.version),
                Some(button("about-update", if update::can_install() { "Update and restart" } else { "Download" }, true, true, t).on_click(cx.listener(|this, _, _, cx| this.install_update(cx)))),
            ),
            UpdateState::UpToDate => ("You have the latest version.".into(), Some(button("about-check", "Check again", false, true, t).on_click(cx.listener(|this, _, _, cx| this.check_for_update(cx))))),
            UpdateState::Failed(e) => (e.clone(), Some(button("about-check", "Try again", false, true, t).on_click(cx.listener(|this, _, _, cx| this.check_for_update(cx))))),
            UpdateState::Idle => ("Updates are signed and checked before they're installed.".into(), Some(button("about-check", "Check for updates", false, true, t).on_click(cx.listener(|this, _, _, cx| this.check_for_update(cx))))),
        };
        content = content
            .child(row_owned("Updates".into(), Some(update_detail), t).children(update_control))
            .child(
                row_owned("Check automatically".into(), Some("Look for a new version when TidyDeps opens.".into()), t).child(
                    div()
                        .id("auto-update")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.update_auto(|s| s.check_updates = !s.check_updates, cx)))
                        .child(switch(self.auto.check_updates, t)),
                ),
            );

        div()
            .id("auto-scroll")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .child(div().flex().justify_center().child(content))
            .into_any_element()
    }
}

fn row_owned(label: String, detail: Option<String>, t: Theme) -> Div {
    div()
        .py_3()
        .flex()
        .items_center()
        .justify_between()
        .gap_6()
        .border_b_1()
        .border_color(t.line)
        .child(
            div()
                .flex()
                .flex_col()
                .min_w(px(0.))
                .child(div().child(label))
                .when_some(detail, |d, s| d.child(div().text_size(px(12.5)).text_color(t.muted).child(s))),
        )
}

/// The four category switches, as one block.
fn cat_switch_row(mk: impl Fn(&'static str, &'static str, &'static str, bool, fn(&mut Settings)) -> Div, s: &Settings) -> Div {
    div()
        .flex()
        .flex_col()
        .child(mk("c-deps", "Dependencies", "node_modules, vendor, Pods and other installs", s.deps, |s| s.deps = !s.deps))
        .child(mk("c-builds", "Build output", "target, build, .next, DerivedData, bin and obj", s.builds, |s| s.builds = !s.builds))
        .child(mk("c-caches", "Project caches", "__pycache__, .gradle, .dart_tool and similar", s.caches, |s| s.caches = !s.caches))
        .child(mk("c-inst", "Old installers", ".dmg, .pkg, .msi and .exe files in Downloads and Desktop", s.installers, |s| s.installers = !s.installers))
}

// ---------------------------------------------------------------- app

/// The main window, while it's open (the tray reopens it after it's closed).
struct MainWindow(Option<WindowHandle<TidyDeps>>);
impl Global for MainWindow {}

/// Bring the main window forward, or open a new one if it was closed.
fn show_main(cx: &mut App, folders: Vec<PathBuf>, scan_all: bool) {
    if let Some(h) = cx.try_global::<MainWindow>().and_then(|m| m.0) {
        let shown = h.update(cx, |view, window, cx| {
            window.activate_window();
            if scan_all && !view.scanning {
                view.page = Page::Results;
                view.scan_all(cx);
            }
        });
        if shown.is_ok() {
            cx.activate(true);
            return;
        }
    }
    let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
    let handle = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.), px(580.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("TidyDeps".into()),
                    appears_transparent: MAC,
                    traffic_light_position: MAC.then(|| point(px(18.), px(22.))),
                }),
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| {
                    cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
                    let mut app = TidyDeps::new(cx);
                    if let (Some(p), Some(folder)) = (dev_page().filter(|p| p.starts_with("storage")), folders.first()) {
                        app.storage_tab_named(p.split(':').nth(1).unwrap_or_default());
                        app.analyze(folder.clone(), cx);
                    } else if !folders.is_empty() {
                        app.start_scan(folders, false, cx);
                    } else if scan_all {
                        app.scan_all(cx);
                    }
                    app
                });
                let focus = view.read(cx).focus.clone();
                window.focus(&focus, cx);
                view
            },
        );
    cx.spawn(async move |cx| match handle.await {
        Ok(h) => cx.update(|cx| cx.set_global(MainWindow(Some(h)))),
        Err(e) => eprintln!("couldn't open the window: {e}"),
    })
    .detach();
    cx.activate(true);
}

pub fn run(initial_folders: Vec<PathBuf>) {
    let app = application();
    // macOS: clicking the Dock icon with no window open brings one back.
    app.on_reopen(|cx| show_main(cx, Vec::new(), false));
    app.run(|cx: &mut App| {
        load_fonts(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([KeyBinding::new(if MAC { "cmd-q" } else { "ctrl-q" }, Quit, None)]);
        cx.set_menus(vec![Menu::new("TidyDeps").items([MenuItem::action("Quit TidyDeps", Quit)])]);

        show_main(cx, initial_folders, false);
        // With the tray on, closing the window keeps TidyDeps running there; otherwise it quits.
        let in_tray = start_tray(cx);
        // GPUI quits on Windows when the last window closes; with the tray we decide instead.
        cx.set_quit_mode(QuitMode::Explicit);
        cx.on_window_closed(move |cx, _| {
            if !in_tray {
                cx.quit();
            }
        })
        .detach();
    });
}

/// Start the menu bar / tray icon and its low-disk checks. Returns whether it's running.
#[cfg(any(windows, target_os = "macos"))]
fn start_tray(cx: &mut App) -> bool {
    let settings = auto::load();
    if !settings.tray {
        return false;
    }
    let Some(mut tray) = crate::tray::Tray::new(settings.disk_alerts) else { return false };
    cx.spawn(async move |cx| {
        // Free space is checked shortly after launch, then every 15 minutes.
        let mut next_disk_check = Instant::now() + Duration::from_secs(5);
        loop {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            for action in tray.poll() {
                match action {
                    crate::tray::Action::Open => cx.update(|cx| show_main(cx, Vec::new(), false)),
                    crate::tray::Action::ScanAll => cx.update(|cx| show_main(cx, Vec::new(), true)),
                    crate::tray::Action::Alerts(on) => {
                        let mut s = auto::load();
                        s.disk_alerts = on;
                        auto::save(&s);
                    }
                    crate::tray::Action::Quit => {
                        cx.update(|cx| cx.quit());
                        return;
                    }
                }
            }
            if Instant::now() >= next_disk_check {
                next_disk_check = Instant::now() + Duration::from_secs(15 * 60);
                let vols = cx.background_executor().spawn(async { scanner::volumes() }).await;
                tray.update_disks(&vols);
            }
        }
    })
    .detach();
    true
}

#[cfg(not(any(windows, target_os = "macos")))]
fn start_tray(_: &mut App) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(path: &str, bytes: u64, selected: bool) -> Row {
        let path = PathBuf::from(path);
        Row {
            item: Item {
                label: path.file_name().unwrap().to_string_lossy().to_string(),
                path,
                ecosystem: "Node.js",
                category: Category::Dependencies,
                risk: Risk::Safe,
                bytes,
                files: 1,
                idle_days: Some(60),
                suggested: selected,
                reason: String::new(),
                cleaner: Default::default(),
                uncommitted: false,
            },
            selected,
        }
    }

    #[test]
    fn clear_never_touches_rows_the_filters_hide() {
        let mut rows = vec![row("/w/shop/node_modules", 5, true), row("/w/blog/node_modules", 7, true), row("/w/blog/dist", 9, false)];
        assert_eq!(to_clear(&rows, &[]), [0, 1]);
        assert_eq!(to_clear(&rows, &[Filter::Project("blog".into())]), [1]);
        assert_eq!(to_clear(&rows, &[Filter::Project("gone".into())]), [] as [usize; 0]);
        // Taking the filter away brings the earlier choice back.
        rows[1].selected = false;
        assert_eq!(to_clear(&rows, &[]), [0]);
    }

    #[test]
    fn settings_leaves_the_hidden_list_alone() {
        for key in ["backspace", "a", "k", "r"] {
            assert!(list_only(key, true), "{key}");
        }
        assert!(list_only("backspace", false), "it would drop a filter you can't see");
        assert!(!list_only("f", true) && !list_only("escape", false) && !list_only("a", false));
    }

    #[test]
    fn a_kept_project_does_not_block_a_groups_checkbox() {
        let rows = vec![row("/w/shop/node_modules", 5, true), row("/w/kept/node_modules", 7, false)];
        let keep = [PathBuf::from("/w/kept")];
        assert_eq!(group_state(&rows, &[0, 1], &keep), Some(true), "everything that can be ticked is ticked");
        assert_eq!(group_state(&rows, &[0, 1], &[]), None);
        assert_eq!(group_state(&rows, &[1], &keep), Some(false));
    }

    #[test]
    fn the_search_panel_never_says_scan_first_during_a_scan() {
        assert!(no_suggestions(0, false, false).starts_with("Scan first"));
        assert!(no_suggestions(0, true, false).contains("Scanning"));
    }

    #[test]
    fn suggestions_count_what_each_filter_would_show() {
        let rows = vec![row("/w/shop/node_modules", 5 << 20, true), row("/w/blog/node_modules", 7 << 20, false), row("/w/blog/dist", 9 << 20, false)];
        let find = |s: &[(Filter, usize, u64)], f: Filter| s.iter().find(|x| x.0 == f).map(|x| (x.1, x.2 >> 20));
        let blog = || Filter::Project("blog".into());
        let shop = || Filter::Project("shop".into());
        let all = suggest(&rows, &[], None, "", &[]);
        assert_eq!(find(&all, blog()), Some((2, 16)));
        assert_eq!(find(&all, Filter::Lang("Node.js")), Some((3, 21)));
        // Two of the same kind widen, different kinds narrow.
        let more = suggest(&rows, &[blog()], None, "", &[]);
        assert_eq!(find(&more, shop()), Some((3, 21)));
        assert_eq!(find(&more, Filter::Section(Group::Suggested)), None);
        assert_eq!(find(&more, Filter::Lang("Node.js")), Some((2, 16)));
        // Text narrows, also on top of other text.
        let typed = suggest(&rows, &[Filter::Text("blog".into())], None, "dist", &[]);
        assert_eq!((typed[0].0.clone(), typed[0].1), (Filter::Text("dist".into()), 1));
        // Replacing a filter starts from the others only.
        let swap = suggest(&rows, &[blog()], Some(0), "", &[]);
        assert_eq!((swap[0].0.clone(), swap[0].1), (blog(), 2));
        assert_eq!(find(&swap, shop()), Some((1, 5)));
    }

    /// The panel is recounted several times a second during a scan.
    #[test]
    fn suggestions_stay_fast_with_many_projects() {
        let rows: Vec<Row> = (0..3000).map(|i| row(&format!("/w/project-{i}/node_modules"), 1 << 20, false)).collect();
        let started = Instant::now();
        assert!(suggest(&rows, &[], None, "", &[]).len() > 3000);
        let took = started.elapsed();
        assert!(took < Duration::from_millis(if cfg!(debug_assertions) { 1000 } else { 100 }), "{took:?}");
    }

    #[cfg(windows)]
    #[test]
    fn drive_filter_ignores_letter_case() {
        assert!(Filter::Drive("D:\\".into()).matches(&row("d:\\w\\shop\\node_modules", 5, false).item));
    }
}
