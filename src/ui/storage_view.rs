//! Storage page: pick a drive, then see its folders (map + list), largest projects,
//! copies of the same project and virtual disks.

use super::*;
use crate::inspect::storage::{self, Entry, Handle, Report};

const MAP_H: f32 = 230.;
/// Tiles thinner than this can't be read or clicked.
const MIN_TILE: f32 = 4.;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Tab {
    #[default]
    Folders,
    Projects,
    Copies,
    Disks,
}

impl Tab {
    const ALL: [Tab; 4] = [Tab::Folders, Tab::Projects, Tab::Copies, Tab::Disks];
    fn label(self) -> &'static str {
        match self {
            Tab::Folders => "Folders",
            Tab::Projects => "Largest projects",
            Tab::Copies => "Duplicate projects",
            Tab::Disks => "Virtual disks",
        }
    }
}

#[derive(Default)]
pub(super) struct StorageState {
    handle: Option<Handle>,
    seen: storage::Progress,
    root: Option<PathBuf>,
    report: Option<Arc<Report>>,
    tab: Tab,
    /// Open folder in the Folders tab.
    here: u32,
    lines: Vec<StoreLine>,
    cursor: usize,
    scroll: UniformListScrollHandle,
}

enum StoreLine {
    Head { label: String, note: String, right: String },
    Row(StoreRow),
}

struct StoreRow {
    /// None: a sum of small files, with nothing to open.
    path: Option<PathBuf>,
    /// Folder in the report, for rows that can be opened in the Folders tab.
    node: Option<u32>,
    name: String,
    detail: String,
    /// Shown in green: what clearing would give back.
    green: String,
    bytes: u64,
    /// Share of the open folder, for the bar.
    share: Option<f32>,
}

/// What an entry of a folder is called in the map and the list.
fn entry_name(r: &Report, e: &Entry) -> String {
    match *e {
        Entry::Dir(n) => r.nodes[n as usize].name.to_string(),
        Entry::File(f) => r.files[f as usize].name.to_string(),
        Entry::Rest(1, _) => "1 small file".into(),
        Entry::Rest(n, _) => format!("{} small files", commas(n)),
    }
}

/// Tooltip of a map block: its name, then its size and what a click does.
fn tile_tip(r: &Report, e: &Entry, bytes: u64, folder: u64) -> (String, String) {
    let mut note = format!("{} · {} of this folder", fmt_bytes(bytes), percent(bytes as f32 / folder.max(1) as f32));
    if let Entry::Dir(n) = *e {
        let node = &r.nodes[n as usize];
        note += &format!(" · {} file{}", commas(node.files), if node.files == 1 { "" } else { "s" });
        note += if node.junk { " · can be cleared · Click to open" } else { " · Click to open" };
    }
    (entry_name(r, e), note)
}

fn percent(share: f32) -> String {
    if share < 0.001 { "<0.1%".into() } else { format!("{:.1}%", share * 100.) }
}

/// Does `name` contain every word of the (lower-case) search?
fn hit(query: &str, name: &str) -> bool {
    let name = name.to_lowercase();
    query.split_whitespace().all(|w| name.contains(w))
}

impl TidyDeps {
    pub(super) fn storage_busy(&self) -> bool {
        self.storage.handle.is_some()
    }

    pub(super) fn storage_ready(&self) -> bool {
        self.storage.report.is_some()
    }

    pub(super) fn analyze(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.stop_storage();
        self.page = Page::Storage;
        self.tool_query.clear();
        self.notice = None;
        self.storage = StorageState { handle: Some(storage::start(root.clone())), root: Some(root), tab: self.storage.tab, ..Default::default() };
        cx.notify();
    }

    pub(super) fn stop_storage(&mut self) {
        if let Some(h) = self.storage.handle.take() {
            h.stop();
        }
    }

    /// Back to choosing a drive.
    pub(super) fn close_storage(&mut self) {
        self.stop_storage();
        self.storage = StorageState::default();
        self.tool_query.clear();
        self.volumes_now = scanner::volumes();
    }

    /// Returns whether anything on screen changed.
    pub(super) fn storage_tick(&mut self) -> bool {
        let Some(h) = &self.storage.handle else { return false };
        let now = h.progress.lock().unwrap().clone();
        let changed = now.files != self.storage.seen.files || now.comparing != self.storage.seen.comparing;
        if let Some(r) = now.report.clone() {
            self.storage.handle = None;
            self.storage.report = Some(r);
            self.storage.here = 0;
            self.rebuild_storage();
            return true;
        }
        self.storage.seen = now;
        changed && self.page == Page::Storage
    }

    pub(super) fn storage_tab(&mut self, tab: Tab) {
        self.storage.tab = tab;
        self.tool_query.clear();
        self.rebuild_storage();
    }

    /// Dev flag: open on a given tab.
    pub(super) fn storage_tab_named(&mut self, name: &str) {
        self.storage.tab = match name {
            "projects" => Tab::Projects,
            "duplicates" => Tab::Copies,
            "disks" => Tab::Disks,
            _ => Tab::Folders,
        };
    }

    fn open_folder(&mut self, node: u32) {
        self.storage.tab = Tab::Folders;
        self.storage.here = node;
        self.tool_query.clear();
        self.rebuild_storage();
    }

    /// Refill the list for the current tab, folder and search text.
    pub(super) fn rebuild_storage(&mut self) {
        let Some(r) = self.storage.report.clone() else { return };
        let q = self.tool_query.trim().to_lowercase();
        let hit = |hay: &str| hit(&q, hay);
        let mut lines = Vec::new();
        let project = |i: usize, detail: String| {
            let p = &r.projects[i];
            StoreRow {
                name: p.path.file_name().map_or_else(|| p.path.display().to_string(), |n| n.to_string_lossy().to_string()),
                detail,
                green: if p.clearable >= 1 << 20 { format!("{} can be cleared", fmt_bytes(p.clearable)) } else { String::new() },
                bytes: p.bytes,
                share: None,
                node: Some(p.node),
                path: Some(p.path.clone()),
            }
        };
        let join = |parts: &[String]| parts.iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
        match self.storage.tab {
            Tab::Folders => {
                let here = self.storage.here;
                let total = r.nodes[here as usize].bytes.max(1);
                let dir = r.path(here);
                for (e, bytes) in r.entries(here) {
                    let name = entry_name(&r, &e);
                    let row = match e {
                        Entry::Dir(n) => {
                            let node = &r.nodes[n as usize];
                            StoreRow {
                                path: Some(dir.join(&*node.name)),
                                node: Some(n),
                                name,
                                detail: format!("{} file{}", commas(node.files), if node.files == 1 { "" } else { "s" }),
                                green: if node.junk { "can be cleared".into() } else { String::new() },
                                bytes,
                                share: Some(bytes as f32 / total as f32),
                            }
                        }
                        Entry::File(_) => {
                            StoreRow { path: Some(dir.join(&name)), node: None, name, detail: "file".into(), green: String::new(), bytes, share: Some(bytes as f32 / total as f32) }
                        }
                        Entry::Rest(..) => StoreRow {
                            path: None,
                            node: None,
                            name,
                            detail: "directly in this folder".into(),
                            green: String::new(),
                            bytes,
                            share: Some(bytes as f32 / total as f32),
                        },
                    };
                    if hit(&row.name) {
                        lines.push(StoreLine::Row(row));
                    }
                }
            }
            Tab::Projects => {
                for (i, p) in r.projects.iter().enumerate() {
                    if hit(&format!("{} {}", p.path.display(), p.kind)) {
                        let folder = p.path.parent().map(|d| self.short(d)).unwrap_or_default();
                        lines.push(StoreLine::Row(project(i, join(&[p.kind.into(), ago(p.idle_days), folder]))));
                    }
                }
            }
            Tab::Copies => {
                for c in &r.copies {
                    let paths = c.members.iter().map(|m| r.projects[m.0].path.display().to_string()).collect::<Vec<_>>().join(" ");
                    let label = c.remote.clone().unwrap_or_else(|| {
                        r.projects[c.members[0].0].path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
                    });
                    if !hit(&format!("{label} {paths}")) {
                        continue;
                    }
                    lines.push(StoreLine::Head {
                        note: format!("{} copies · {}", c.members.len(), if c.remote.is_some() { "same Git remote" } else { "matching files" }),
                        label,
                        right: format!("{} in extra copies", fmt_bytes(c.extra)),
                    });
                    for (n, &(i, same)) in c.members.iter().enumerate() {
                        let p = &r.projects[i];
                        let role = if n == 0 { "most recently used".to_string() } else { format!("{same}% of files match") };
                        let folder = p.path.parent().map(|d| self.short(d)).unwrap_or_default();
                        lines.push(StoreLine::Row(project(i, join(&[role, ago(p.idle_days), folder]))));
                    }
                }
            }
            Tab::Disks => {
                for d in &r.disks {
                    if hit(&format!("{} {}", d.path.display(), d.owner)) {
                        lines.push(StoreLine::Row(StoreRow {
                            name: d.owner.into(),
                            detail: self.short(&d.path),
                            green: String::new(),
                            bytes: d.bytes,
                            share: None,
                            node: None,
                            path: Some(d.path.clone()),
                        }));
                    }
                }
            }
        }
        self.storage.cursor = lines.iter().position(|l| matches!(l, StoreLine::Row(_))).unwrap_or(0);
        self.storage.lines = lines;
        self.storage.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// Highlight a file of the open folder in the list, after a click on its block.
    fn show_in_list(&mut self, name: &str) {
        if let Some(i) = self.storage.lines.iter().position(|l| matches!(l, StoreLine::Row(r) if r.node.is_none() && r.name == name)) {
            self.storage.cursor = i;
            self.storage.scroll.scroll_to_item(i, ScrollStrategy::Center);
        }
    }

    fn store_row(&self) -> Option<&StoreRow> {
        match self.storage.lines.get(self.storage.cursor) {
            Some(StoreLine::Row(r)) => Some(r),
            _ => None,
        }
    }

    fn move_store(&mut self, delta: isize) {
        let s = &mut self.storage;
        let mut i = s.cursor as isize + delta;
        while let Some(l) = usize::try_from(i).ok().and_then(|i| s.lines.get(i)) {
            if matches!(l, StoreLine::Row(_)) {
                s.cursor = i as usize;
                s.scroll.scroll_to_item(if delta < 0 { s.cursor.saturating_sub(1) } else { s.cursor }, ScrollStrategy::Nearest);
                return;
            }
            i += delta;
        }
    }

    /// Up one folder. False at the top, or outside the Folders tab.
    fn folder_up(&mut self) -> bool {
        let (Some(r), here) = (&self.storage.report, self.storage.here) else { return false };
        if self.storage.tab != Tab::Folders || here == 0 {
            return false;
        }
        let parent = r.nodes[here as usize].parent;
        self.open_folder(parent);
        // Land on the folder we came from.
        if let Some(i) = self.storage.lines.iter().position(|l| matches!(l, StoreLine::Row(r) if r.node == Some(here))) {
            self.storage.cursor = i;
            self.storage.scroll.scroll_to_item(i, ScrollStrategy::Center);
        }
        true
    }

    /// Returns false for keys this page doesn't use.
    pub(super) fn storage_key(&mut self, key: &str, cmd: bool, cx: &mut Context<Self>) -> bool {
        match key {
            "up" => self.move_store(-1),
            "down" => self.move_store(1),
            "enter" | "right" if !cmd => {
                if let Some(n) = self.store_row().and_then(|r| r.node) {
                    self.open_folder(n);
                }
            }
            "left" | "backspace" | "escape" if !cmd => return self.folder_up(),
            "r" if cmd => {
                if let Some(p) = self.store_row().and_then(|r| r.path.clone()) {
                    cx.reveal_path(&p);
                }
            }
            _ => return false,
        }
        true
    }

    // ------------------------------------------------ views

    pub(super) fn storage_view(&self, width: f32, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        match &self.storage.report {
            _ if self.storage_busy() => self.storage_progress(t),
            None => self.storage_start(t, cx),
            Some(r) => self.storage_report(r.clone(), width, t, cx),
        }
    }

    fn storage_start(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let drives = self.volumes_now.iter().enumerate().map(|(i, v)| {
            let used = v.total.saturating_sub(v.free);
            let share = if v.total > 0 { used as f32 / v.total as f32 } else { 0. };
            let mount = v.mount.clone();
            div()
                .id(("drive", i))
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .rounded(px(12.))
                .border_1()
                .border_color(t.line2)
                .bg(t.card)
                .cursor_pointer()
                .hover(|s| s.bg(t.hover))
                .on_click(cx.listener(move |this, _, _, cx| this.analyze(mount.clone(), cx)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().font_weight(FontWeight::MEDIUM).child(format!("{} {}", v.mount.display(), v.name)))
                        .when(v.external, |d| d.child(div().text_size(px(12.5)).text_color(t.muted).child("external")))
                        .child(div().flex_1())
                        .child(div().text_size(px(12.5)).text_color(t.muted).child(format!("{} free of {}", fmt_bytes(v.free), fmt_bytes(v.total)))),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(8.))
                        .rounded_full()
                        .bg(t.line)
                        .child(div().h_full().w(relative(share.clamp(0., 1.))).rounded_full().bg(if share > 0.9 { t.red } else if share > 0.75 { t.amber } else { t.green })),
                )
        });
        div()
            .id("storage-start")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .child(
                div().flex().justify_center().child(
                    div()
                        .w_full()
                        .max_w(px(640.))
                        .px_8()
                        .py_12()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(title("See what fills a drive", 34., t))
                        .child(
                            div()
                                .mb_3()
                                .text_size(px(15.))
                                .text_color(t.ink2)
                                .child("Folder sizes, your largest projects, copies of the same project, and Docker, WSL and virtual machine disks. This only looks; it never removes anything."),
                        )
                        .children(drives)
                        .child(
                            div().mt_2().flex().child(button("s-folder", "Choose a folder…", false, true, t).on_click(cx.listener(|_, _, _, cx| {
                                Self::pick_folders(cx, |this, mut paths, cx| {
                                    if !paths.is_empty() {
                                        this.analyze(paths.remove(0), cx)
                                    }
                                })
                            }))),
                        ),
                ),
            )
            .into_any_element()
    }

    fn storage_progress(&self, t: Theme) -> AnyElement {
        let p = &self.storage.seen;
        let root = self.storage.root.as_deref().map(|r| self.short(r)).unwrap_or_default();
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .px_8()
            .child(title(format!("Measuring {root}"), 34., t))
            .child(div().font_family(MONO).text_size(px(22.)).child(fmt_bytes(p.bytes)))
            .child(div().text_color(t.ink2).child(format!("{} files in {} folders", commas(p.files), commas(p.folders))))
            .child(div().max_w(px(620.)).truncate().text_size(px(12.5)).text_color(t.muted).child(if p.comparing { "Comparing projects…".to_string() } else { p.current.clone() }))
            .into_any_element()
    }

    fn storage_report(&self, r: Arc<Report>, width: f32, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.storage;
        let tabs = Tab::ALL.map(|tab| {
            let n = match tab {
                Tab::Folders => String::new(),
                Tab::Projects => format!(" {}", r.projects.len()),
                Tab::Copies => format!(" {}", r.copies.len()),
                Tab::Disks => format!(" {}", r.disks.len()),
            };
            text_option(tab.label(), format!("{}{n}", tab.label()), s.tab == tab, t).on_click(cx.listener(move |this, _, _, cx| {
                this.storage_tab(tab);
                cx.notify();
            }))
        });
        let mut facts = format!("{} in {} files · {:.1}s", fmt_bytes(r.nodes[0].bytes), commas(r.nodes[0].files), r.took.as_secs_f32());
        if r.denied > 0 {
            facts += &format!(" · {} folder{} not readable", commas(r.denied), if r.denied == 1 { "" } else { "s" });
        }
        let hint = match s.tab {
            Tab::Folders => None,
            Tab::Projects => Some("Every Git repo and every top-level project, with its dependencies and build output."),
            Tab::Copies => Some("Same Git remote, or at least 80% of source files with the same name and size. Check each copy for unpushed work before you remove it."),
            Tab::Disks => Some("These files grow as they're used and usually keep their size after you delete things inside. Prune or compact them with the tool that owns them; never delete the file itself unless you want to lose everything in it."),
        };
        let list: AnyElement = if s.lines.is_empty() {
            let text = match s.tab {
                _ if !self.tool_query.is_empty() => "Nothing here matches this.",
                Tab::Folders => "This folder is empty.",
                Tab::Projects => "No projects found here.",
                Tab::Copies => "No duplicate projects found here.",
                Tab::Disks => "No Docker, WSL or virtual machine disks found here.",
            };
            div().flex_1().flex().items_center().justify_center().text_color(t.muted).child(text).into_any_element()
        } else {
            uniform_list(
                "store",
                s.lines.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| range.map(|i| this.render_store(i, t, cx)).collect::<Vec<_>>()),
            )
            .track_scroll(&s.scroll)
            .flex_1()
            .px_5()
            .py_2()
            .into_any_element()
        };
        div()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .child(
                div()
                    .px_6()
                    .pt_3()
                    .pb_2()
                    .flex()
                    .items_center()
                    .gap_5()
                    .text_size(px(13.5))
                    .children(tabs)
                    .child(div().flex_1())
                    .child(div().text_size(px(12.5)).text_color(t.muted).child(facts)),
            )
            .children(hint.map(|h| div().px_6().pb_2().text_size(px(12.5)).text_color(t.muted).child(h)))
            .when(s.tab == Tab::Folders, |d| d.child(self.crumbs(&r, t, cx)).child(self.map(&r, width - 48., t, cx)).child(
                div()
                    .px_6()
                    .pt(px(6.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(t.muted)
                    .child("Click a block to open that folder and see its files. Point at a small one for its name and size.")
                    .child(div().ml_2().size(px(10.)).flex_shrink_0().rounded(px(3.)).bg(t.green.opacity(0.35)))
                    .child("can be cleared"),
            ))
            .child(list)
            .child(self.storage_footer(t, cx))
            .into_any_element()
    }

    fn crumbs(&self, r: &Report, t: Theme, cx: &mut Context<Self>) -> Div {
        let mut chain = vec![self.storage.here];
        while let Some(&n) = chain.last().filter(|n| **n != 0) {
            chain.push(r.nodes[n as usize].parent);
        }
        chain.reverse();
        let last = chain.len() - 1;
        // Deep paths keep the drive and the last few folders.
        let hidden = 1..chain.len().saturating_sub(4).max(1);
        let gap = hidden.clone();
        div()
            .px_6()
            .pb_2()
            .flex()
            .items_center()
            .gap_1()
            .overflow_hidden()
            .text_size(px(13.5))
            .children(chain.into_iter().enumerate().filter(move |(i, _)| !hidden.contains(i)).map(|(i, n)| {
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1()
                    .when(i > 0, |d| d.child(div().text_color(t.muted).child(if !gap.is_empty() && i == gap.end { "› … ›" } else { "›" })))
                    .child(
                        link(("crumb", i), r.nodes[n as usize].name.to_string(), t)
                            .text_color(if i == last { t.ink } else { t.ink2 })
                            .when(i == last, |d| d.font_weight(FontWeight::MEDIUM))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_folder(n);
                                cx.notify();
                            })),
                    )
            }))
            .child(div().flex_1())
            .child(div().flex_shrink_0().font_family(MONO).child(fmt_bytes(r.nodes[self.storage.here as usize].bytes)))
    }

    /// The open folder as a treemap. Click a folder to open it.
    fn map(&self, r: &Report, width: f32, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let entries: Vec<(Entry, u64)> = r.entries(self.storage.here).into_iter().take(80).collect();
        let sizes: Vec<u64> = entries.iter().map(|e| e.1).collect();
        let tiles = storage::treemap(&sizes, width, MAP_H);
        let total = r.nodes[self.storage.here as usize].bytes;
        let q = self.tool_query.trim().to_lowercase();
        div()
            .mx_6()
            .h(px(MAP_H))
            .flex_shrink_0()
            .relative()
            .overflow_hidden()
            .children(tiles.into_iter().zip(entries).enumerate().filter(|(_, (tile, _))| tile.w >= MIN_TILE && tile.h >= MIN_TILE).map(|(i, (tile, (e, bytes)))| {
                let (node, junk) = match e {
                    Entry::Dir(n) => (Some(n), r.nodes[n as usize].junk),
                    _ => (None, false),
                };
                let (name, note) = tile_tip(r, &e, bytes, total);
                let found = hit(&q, &name);
                let row = name.clone();
                let fill = if junk { t.green.opacity(0.22) } else if node.is_some() { t.sel } else { t.line };
                div()
                    .id(("tile", i))
                    .absolute()
                    .left(px(tile.x))
                    .top(px(tile.y))
                    .w(px(tile.w))
                    .h(px(tile.h))
                    .p(px(1.))
                    // Searching fades what the list below leaves out.
                    .when(!found, |d| d.opacity(0.2))
                    .cursor_pointer()
                    .hover(move |s| s.opacity(if found { 0.75 } else { 0.4 }))
                    .tooltip(tip(name.clone(), note, t))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match node {
                            Some(n) => this.open_folder(n),
                            None => this.show_in_list(&row),
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size_full()
                            .overflow_hidden()
                            .rounded(px(4.))
                            .bg(fill)
                            .when(tile.w > 64. && tile.h > 26., |d| {
                                d.px(px(6.))
                                    .py(px(4.))
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .child(div().truncate().child(name))
                                    .when(tile.h > 44., |d| d.child(div().truncate().font_family(MONO).text_size(px(11.)).text_color(t.ink2).child(fmt_bytes(bytes))))
                            }),
                    )
            }))
            .into_any_element()
    }

    fn render_store(&self, i: usize, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let r = match self.storage.lines.get(i) {
            Some(StoreLine::Head { label, note, right }) => return group_band(label, note.clone(), right.clone(), false, t),
            Some(StoreLine::Row(r)) => r,
            None => return div().into_any_element(),
        };
        let cur = self.storage.cursor == i;
        let node = r.node;
        div()
            .id(("store-row", i))
            .w_full()
            .h(px(ROW_H))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .rounded(px(8.))
            .cursor_pointer()
            .when(cur, |d| d.bg(t.sel))
            .when(!cur, |d| d.hover(|s| s.bg(t.hover)))
            .when_some(r.path.as_deref(), |d, p| d.tooltip(tip(self.short(p), if node.is_some() { "Double-click to open" } else { "" }, t)))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                this.storage.cursor = i;
                if let (Some(n), true) = (node, e.click_count() == 2) {
                    this.open_folder(n);
                }
                cx.notify();
            }))
            .when_some(r.share, |d, share| {
                d.child(
                    div()
                        .w(px(90.))
                        .h(px(6.))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(t.line)
                        .child(div().h_full().w(relative(share.clamp(0., 1.))).rounded_full().bg(if r.green.is_empty() { t.ink2 } else { t.green })),
                )
                .child(div().w(px(44.)).flex_shrink_0().font_family(MONO).text_size(px(12.)).text_color(t.muted).child(percent(share)))
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().max_w(relative(0.6)).flex_shrink_0().truncate().font_weight(FontWeight::MEDIUM).child(r.name.clone()))
                    .child(div().flex_1().min_w(px(0.)).truncate().text_size(px(12.5)).text_color(t.muted).child(r.detail.clone())),
            )
            .when(!r.green.is_empty(), |d| d.child(div().flex_shrink_0().text_size(px(12.5)).text_color(t.green).child(r.green.clone())))
            .child(div().w(px(90.)).flex_shrink_0().flex().justify_end().font_family(MONO).text_size(px(13.)).child(fmt_bytes(r.bytes)))
            .into_any_element()
    }

    /// Actions for the row under the cursor.
    fn storage_footer(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let row = self.store_row();
        let path = row.and_then(|r| r.path.clone());
        let folder = row.and_then(|r| r.node).and(path.clone());
        let label = path.as_deref().map(|p| self.short(p)).unwrap_or_default();
        let can_scan = folder.is_some() && self.busy.is_none() && !self.scanning;
        div()
            .h(px(56.))
            .flex_shrink_0()
            .px_6()
            .flex()
            .items_center()
            .gap_3()
            .border_t_1()
            .border_color(t.line)
            .child(div().flex_1().min_w(px(0.)).truncate().font_family(MONO).text_size(px(12.5)).text_color(t.ink2).child(label))
            .when_some(path, |d, p| d.child(button("s-reveal", format!("Reveal in {}", file_manager()), false, true, t).on_click(move |_, _, cx| cx.reveal_path(&p))))
            .when_some(folder, |d, p| {
                d.child(button("s-clean", "Find what can be cleared", true, can_scan, t).when(can_scan, |b| b.on_click(cx.listener(move |this, _, _, cx| {
                    this.filters.clear();
                    this.start_scan(vec![p.clone()], false, cx)
                }))))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_tooltips_say_what_the_block_is() {
        let root = std::env::temp_dir().join(format!("tidydeps-tip-{}", std::process::id()));
        std::fs::create_dir_all(root.join("photos")).unwrap();
        std::fs::write(root.join("photos").join("a.jpg"), vec![1u8; 9 << 20]).unwrap();
        std::fs::write(root.join("photos").join("b.jpg"), vec![1u8; 6 << 20]).unwrap();
        std::fs::write(root.join("movie.mp4"), vec![1u8; 5 << 20]).unwrap();
        std::fs::write(root.join("note.txt"), "x").unwrap();
        let h = storage::start(root.clone());
        let r = loop {
            if let Some(r) = h.progress.lock().unwrap().report.clone() {
                break r;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        std::fs::remove_dir_all(&root).unwrap();
        let total = r.nodes[0].bytes;
        let tips: Vec<(String, String)> = r.entries(0).iter().map(|(e, b)| tile_tip(&r, e, *b, total)).collect();
        assert_eq!(tips[0].0, "photos");
        assert!(tips[0].1.contains(&fmt_bytes(r.entries(0)[0].1)) && tips[0].1.contains("2 files") && tips[0].1.contains("75.0%"), "{tips:?}");
        assert!(tips[0].1.contains("Click to open"), "{tips:?}");
        assert_eq!(tips[1].0, "movie.mp4");
        assert!(tips[1].1.contains("25.0%") && !tips[1].1.contains("open"), "a file can't be opened: {tips:?}");
        assert_eq!(tips[2].0, "1 small file");
    }
}
