//! Ports page: what listens on this computer, and a way to stop it.

use super::*;
use crate::inspect::ports::{self, Kind, Port};

const REFRESH: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct PortsState {
    pub list: Vec<Port>,
    lines: Vec<PortLine>,
    /// (port, pid) under the cursor, so it survives a refresh.
    cursor: Option<(u16, u32)>,
    loading: bool,
    loaded_at: Option<Instant>,
    error: Option<String>,
    stopping: Option<(u16, u32)>,
    /// When the query is a port number nothing is listed for: whether it can be used.
    free: Option<(u16, bool)>,
    scroll: UniformListScrollHandle,
}

enum PortLine {
    Head(&'static str, usize),
    /// Index into `list`.
    Row(usize),
}

fn matches(p: &Port, q: &str) -> bool {
    let project = p.project.as_ref().and_then(|x| x.file_name()).map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let hay = format!("{} {} {project}", p.name, p.what).to_lowercase();
    q.to_lowercase().split_whitespace().all(|w| {
        let w = w.trim_start_matches(':');
        // Numbers are ports (by prefix) or an exact process id.
        if w.bytes().all(|b| b.is_ascii_digit()) { p.port.to_string().starts_with(w) || p.pid.to_string() == w } else { hay.contains(w) }
    })
}

/// The address to open or copy. Databases don't speak HTTP, so theirs has no scheme.
fn address(p: &Port) -> String {
    if is_web(p) { format!("http://localhost:{}", p.port) } else { format!("localhost:{}", p.port) }
}

fn is_web(p: &Port) -> bool {
    const DATABASES: &[&str] = &["PostgreSQL", "MySQL", "MariaDB", "MongoDB", "Redis", "Memurai", "SQL Server", "Memcached"];
    p.kind != Kind::System && !DATABASES.contains(&p.what.as_str())
}

fn duration(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86_399 => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
        _ => format!("{}d {}h", secs / 86_400, secs % 86_400 / 3600),
    }
}

impl TidyDeps {
    pub(super) fn refresh_ports(&mut self) {
        if self.ports.loading {
            return;
        }
        self.ports.loading = true;
        let ev = self.events.clone();
        std::thread::spawn(move || {
            let r = ports::list();
            ev.lock().unwrap().push(Event::Ports(r));
        });
    }

    /// Keeps the list live while the page is open.
    pub(super) fn ports_tick(&mut self) {
        if self.page == Page::Ports && self.ports.loaded_at.is_none_or(|t| t.elapsed() >= REFRESH) {
            self.refresh_ports();
        }
    }

    /// Returns whether anything on screen changed.
    pub(super) fn ports_loaded(&mut self, r: Result<Vec<Port>, String>) {
        let s = &mut self.ports;
        s.loading = false;
        s.loaded_at = Some(Instant::now());
        match r {
            Ok(list) => {
                s.list = list;
                s.error = None;
            }
            Err(e) => s.error = Some(e),
        }
        self.rebuild_ports();
    }

    pub(super) fn port_stopped(&mut self, port: u16, name: String, r: Result<(), String>) {
        self.ports.stopping = None;
        self.notice = Some(match r {
            Ok(()) => (format!("Stopped {name}. Port {port} is free."), false),
            Err(e) => (format!("Couldn't stop {name} on port {port}: {e}."), true),
        });
        // A restarted server (nodemon, a service manager) may hold the port again.
        if let Some((_, false)) = &self.notice {
            if !ports::is_free(port) {
                self.notice = Some((format!("Stopped {name}, but port {port} is in use again. Something may be restarting it."), true));
            }
        }
        self.refresh_ports();
    }

    pub(super) fn rebuild_ports(&mut self) {
        let q = self.tool_query.trim().to_string();
        let s = &mut self.ports;
        s.lines.clear();
        for (kind, label) in [(Kind::Dev, "Development"), (Kind::Service, "Databases and services"), (Kind::App, "Other apps"), (Kind::System, "System")] {
            let rows: Vec<usize> = s.list.iter().enumerate().filter(|(_, p)| p.kind == kind && matches(p, &q)).map(|(i, _)| i).collect();
            if !rows.is_empty() {
                s.lines.push(PortLine::Head(label, rows.len()));
                s.lines.extend(rows.into_iter().map(PortLine::Row));
            }
        }
        let shown = |c: (u16, u32)| s.lines.iter().any(|l| matches!(l, PortLine::Row(i) if (s.list[*i].port, s.list[*i].pid) == c));
        if !s.cursor.is_some_and(shown) {
            s.cursor = s.lines.iter().find_map(|l| if let PortLine::Row(i) = l { Some((s.list[*i].port, s.list[*i].pid)) } else { None });
        }
        s.free = q.trim_start_matches(':').parse::<u16>().ok().filter(|n| *n > 0 && !s.list.iter().any(|p| p.port == *n)).map(|n| (n, ports::is_free(n)));
    }

    fn port_at_cursor(&self) -> Option<&Port> {
        let c = self.ports.cursor?;
        self.ports.list.iter().find(|p| (p.port, p.pid) == c)
    }

    fn move_port(&mut self, delta: isize) {
        let s = &mut self.ports;
        let rows: Vec<(usize, (u16, u32))> =
            s.lines.iter().enumerate().filter_map(|(li, l)| if let PortLine::Row(i) = l { Some((li, (s.list[*i].port, s.list[*i].pid))) } else { None }).collect();
        if rows.is_empty() {
            return;
        }
        let pos = rows.iter().position(|r| Some(r.1) == s.cursor).unwrap_or(0) as isize;
        let (li, key) = rows[(pos + delta).clamp(0, rows.len() as isize - 1) as usize];
        s.cursor = Some(key);
        s.scroll.scroll_to_item(if delta < 0 { li.saturating_sub(1) } else { li }, ScrollStrategy::Nearest);
    }

    /// Returns false for keys this page doesn't use.
    pub(super) fn ports_key(&mut self, key: &str, cmd: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "up" => self.move_port(-1),
            "down" => self.move_port(1),
            "backspace" if cmd => self.request_stop(window, cx),
            "enter" if !cmd => {
                if let Some(p) = self.port_at_cursor().filter(|p| is_web(p)) {
                    cx.open_url(&address(p));
                }
            }
            "r" if cmd => {
                if let Some(p) = self.port_at_cursor() {
                    if let Some(path) = p.project.clone().or_else(|| (!p.exe.is_empty()).then(|| PathBuf::from(&p.exe))) {
                        cx.reveal_path(&path);
                    }
                }
            }
            _ => return false,
        }
        true
    }

    fn request_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.port_at_cursor().filter(|p| p.kind != Kind::System && self.ports.stopping.is_none()).cloned() else { return };
        let mut detail = format!("{} (process {})", p.name, p.pid);
        if let Some(dir) = &p.project {
            detail += &format!(", working in {}", self.short(dir));
        }
        detail += ". ";
        let others: Vec<String> = self.ports.list.iter().filter(|o| o.pid == p.pid && o.port != p.port).map(|o| o.port.to_string()).collect();
        if !others.is_empty() {
            detail += &format!("It also listens on {}. ", others.join(", "));
        }
        if !p.children.is_empty() {
            let mut names = p.children.clone();
            names.sort();
            names.dedup();
            let more = if names.len() > 4 { ", …" } else { "" };
            names.truncate(4);
            detail += &format!("{} it started will stop too: {}{more}. ", if p.children.len() == 1 { "1 process".into() } else { format!("{} processes", p.children.len()) }, names.join(", "));
        }
        detail += if cfg!(windows) { "It ends right away, so unsaved work in it is lost." } else { "It gets 3 seconds to shut down, then it's forced." };
        let rx = window.prompt(PromptLevel::Warning, &format!("Stop {} on port {}?", p.what, p.port), Some(&detail), &["Stop", "Cancel"], cx);
        cx.spawn(async move |this, cx| {
            if rx.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    this.ports.stopping = Some((p.port, p.pid));
                    this.notice = None;
                    let ev = this.events.clone();
                    std::thread::spawn(move || {
                        let result = ports::stop(p.pid, p.started);
                        ev.lock().unwrap().push(Event::PortStopped { port: p.port, name: p.what, result });
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn ports_view(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.ports;
        let list: AnyElement = if s.lines.is_empty() {
            let text = match (&s.error, s.free) {
                (Some(e), _) => e.clone(),
                (_, Some((n, true))) => format!("Port {n} is free."),
                (_, Some((n, false))) => format!("Port {n} is in use or reserved, but the system doesn't say by what. It may belong to another user."),
                _ if s.loaded_at.is_none() => "Looking for open ports…".into(),
                _ if !self.tool_query.is_empty() => "No port matches this.".into(),
                _ => "Nothing is listening on this computer.".into(),
            };
            div().flex_1().flex().items_center().justify_center().px_8().text_color(t.ink2).child(div().max_w(px(420.)).text_center().child(text)).into_any_element()
        } else {
            uniform_list(
                "ports",
                s.lines.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| range.map(|li| this.render_port(li, t, cx)).collect::<Vec<_>>()),
            )
            .track_scroll(&s.scroll)
            .flex_1()
            .into_any_element()
        };
        let n = s.list.len();
        let head = match n {
            0 if s.loaded_at.is_none() => headline("Looking for", "open ports.", 28., t),
            1 => headline("1 port", "in use.", 28., t),
            n => headline(format!("{n} ports"), "in use.", 28., t),
        };
        let left = div()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .child(page_top(head, "What listens on this computer, and a way to stop it.", self.tool_search(t), t))
            .child(card(t).mx_8().mt_5().mb_6().flex_1().min_h(px(0.)).child(list));
        div().flex_1().min_h(px(0.)).flex().child(left).child(self.port_pane(t, cx)).into_any_element()
    }

    fn render_port(&self, li: usize, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let i = match self.ports.lines.get(li) {
            Some(PortLine::Head(label, n)) => return group_band(label, n.to_string(), String::new(), ROW_H, t),
            Some(PortLine::Row(i)) => *i,
            None => return div().into_any_element(),
        };
        let p = &self.ports.list[i];
        let key = (p.port, p.pid);
        let cur = self.ports.cursor == Some(key);
        let project = p.project.as_ref().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().to_string());
        // The process is worth a line only when it isn't the name already.
        let about = match &project {
            Some(_) => p.what.clone(),
            None if p.name != p.what => p.name.clone(),
            None => format!("process {}", p.pid),
        };
        let (icon, tone) = match p.kind {
            Kind::Dev => ("code", INDIGO),
            Kind::Service => ("database", EMERALD),
            Kind::App => ("box", ORANGE),
            Kind::System => ("server", STONE),
        };
        div()
            .id(("port", li))
            .w_full()
            .h(px(ROW_H))
            .px_5()
            .flex()
            .items_center()
            .gap_4()
            .border_b_1()
            .border_color(t.line)
            .cursor_pointer()
            .when(cur, |d| d.bg(t.sel))
            .when(!cur, |d| d.hover(|s| s.bg(t.hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.ports.cursor = Some(key);
                cx.notify();
            }))
            .child(tile(icon, tone))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .child(div().truncate().font_weight(FontWeight::MEDIUM).child(project.unwrap_or_else(|| p.what.clone())))
                    .child(div().truncate().text_size(px(13.5)).text_color(t.muted).child(about)),
            )
            .when(self.ports.stopping == Some(key), |d| d.child(div().text_size(px(13.5)).text_color(t.muted).child("stopping…")))
            .child(div().flex_shrink_0().font_family(MONO).text_size(px(16.)).child(p.port.to_string()))
            .into_any_element()
    }

    /// Details of the port under the cursor.
    fn port_pane(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let Some(p) = self.port_at_cursor() else {
            return side_pane("port-details", detail_empty("Type a port number to see what uses it, or if it's free.", t), None, t);
        };
        let system = p.kind == Kind::System;
        let url = address(p);
        let web = is_web(p);
        let copy = url.clone();
        let place = p.project.clone().or_else(|| (!p.exe.is_empty()).then(|| PathBuf::from(&p.exe)));
        let uptime = (p.started > 0).then(|| duration(time::now_unix().saturating_sub(p.started)));
        // Long command lines keep their start; the full one can be copied.
        let mut command: String = p.command.chars().take(140).collect();
        if command.len() < p.command.len() {
            command.push('…');
        }
        let full = p.command.clone();
        let details = div()
            .child(detail_head(p.what.clone(), p.project.as_ref().map(|d| self.short(d)).unwrap_or_else(|| p.name.clone()), p.port.to_string(), t))
            .child(detail_row("Process", p.name.clone(), t))
            .child(detail_row("ID", p.pid.to_string(), t))
            .when_some(uptime, |d, u| d.child(detail_row("Running for", u, t)))
            .when(p.memory > 0, |d| d.child(detail_row("Memory", fmt_bytes(p.memory), t)))
            .child(detail_row("Open to", if p.exposed { "your network" } else { "this computer" }, t))
            .when(!p.parents.is_empty(), |d| d.child(detail_row("Started by", p.parents.iter().take(3).cloned().collect::<Vec<_>>().join(" ← "), t)))
            .when(system, |d| d.child(detail_note("Part of the operating system, so TidyDeps won't stop it.", t.ink2)))
            .when(p.exposed && !system, |d| d.child(detail_note("Other devices on your network can reach it if your firewall allows it.", t.amber)))
            .when(!command.is_empty(), |d| {
                d.child(
                    div()
                        .id("p-command")
                        .mt_4()
                        .p_2()
                        .rounded(px(4.))
                        .bg(t.sel)
                        .overflow_hidden()
                        .cursor_pointer()
                        .hover(|s| s.bg(t.line))
                        .font_family(MONO)
                        .text_size(px(12.))
                        .text_color(t.ink2)
                        .tooltip(tip("Copy the command", "", t))
                        .child(command)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(full.clone()));
                            this.notice = Some(("Command copied.".into(), false));
                            cx.notify();
                        })),
                )
            });
        let actions = div()
            .when(web, |d| d.child(action_row("p-open", "Open in browser".into(), &["↵"], t).on_click(move |_, _, cx| cx.open_url(&url))))
            .child(action_row("p-copy", "Copy address".into(), &[], t).on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                this.notice = Some((format!("Copied {copy}."), false));
                cx.notify();
            })))
            .when_some(place, |d, path| {
                d.child(action_row("p-reveal", format!("Reveal in {}", file_manager()), &[MOD, "R"], t).on_click(move |_, _, cx| cx.reveal_path(&path)))
            })
            .when(!system, |d| {
                d.child(
                    action_row("p-stop", "Stop process".into(), &[MOD, if MAC { "⌫" } else { "Backspace" }], t)
                        .text_color(t.red)
                        .on_click(cx.listener(|this, _, window, cx| this.request_stop(window, cx))),
                )
            });
        side_pane("port-details", details, Some(actions), t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_search() {
        let p = Port {
            port: 3000,
            pid: 4242,
            name: "node.exe".into(),
            what: "Next.js".into(),
            kind: Kind::Dev,
            exe: String::new(),
            command: String::new(),
            project: Some(PathBuf::from("/code/shop")),
            exposed: false,
            memory: 0,
            started: 0,
            parents: Vec::new(),
            children: Vec::new(),
        };
        assert!(["", "30", ":3000", "4242", "shop next", "NODE"].iter().all(|q| matches(&p, q)));
        assert!(["000", "424", "vite", "shop 80"].iter().all(|q| !matches(&p, q)));
        assert_eq!(duration(59), "59s");
        assert_eq!(duration(90_000), "1d 1h");
    }
}
