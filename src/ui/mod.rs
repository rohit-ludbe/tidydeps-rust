//! TidyDeps GPUI interface: the "Command" design.
//!
//! Search first and keyboard first. A search field on top, results grouped
//! below (suggested / check first / active / shared caches), and a preview
//! pane for the item under the cursor. Palette: ink on warm paper.
//! Type: IBM Plex Serif for titles only, Geist for everything else, Geist Mono
//! for sizes and commands. Fonts are bundled, so it looks the same on macOS.

use crate::system::update::{self, Update};
use crate::clean::auto::{self, Run, Settings};
use crate::clean::rules::{Category, Risk};
use crate::clean::scanner::{self, fmt_bytes, DeleteMode, Item, ScanHandle, Volume};
use crate::system::schedule;
use crate::system::time;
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

mod filters;
mod format;
mod header;
mod keys;
mod ports_view;
mod results;
mod search;
mod settings;
mod storage_view;
mod theme;
mod widgets;
mod window;

pub use window::run;

use filters::*;
use format::*;
use results::*;
use theme::*;
use widgets::*;

actions!(tidydeps, [Quit]);

const MAC: bool = cfg!(target_os = "macos");

const MOD: &str = if MAC { "⌘" } else { "Ctrl" };

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Results,
    Storage,
    Ports,
    Settings,
}

enum Event {
    Deleted { ok: Vec<PathBuf>, failed: Vec<(PathBuf, String)>, freed: u64 },
    Scheduled(Result<bool, String>),
    ScheduleState(bool),
    Preview(Vec<Item>),
    AutoRan(Run),
    UpdateChecked { result: Result<Option<Update>, String>, manual: bool },
    UpdateInstalled(Result<(), String>),
    Ports(Result<Vec<crate::inspect::ports::Port>, String>),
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

/// Debug builds can open on a page: TIDYDEPS_DEV_PAGE=auto | ports | storage[:projects|duplicates|disks].
fn dev_page() -> Option<String> {
    if cfg!(debug_assertions) { std::env::var("TIDYDEPS_DEV_PAGE").ok() } else { None }
}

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
