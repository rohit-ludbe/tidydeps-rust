//! Clean up page: scan, pick and clear.

use super::*;

pub(super) const ROW_H: f32 = 40.;

#[derive(Clone, Copy)]
pub(super) enum Line {
    Head(Group, usize, u64),
    Item(usize),
}

impl TidyDeps {
    pub(super) fn start_scan(&mut self, roots: Vec<PathBuf>, system_wide: bool, cx: &mut Context<Self>) {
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

    pub(super) fn scan_all(&mut self, cx: &mut Context<Self>) {
        let fresh = scanner::volumes();
        if fresh.len() != self.volumes.len() {
            self.include = vec![true; fresh.len()];
        }
        self.volumes = fresh;
        let roots = self.volumes.iter().zip(&self.include).filter(|(_, on)| **on).map(|(v, _)| v.mount.clone()).collect();
        self.start_scan(roots, true, cx);
    }

    pub(super) fn pick_folders(cx: &mut Context<Self>, then: impl FnOnce(&mut Self, Vec<PathBuf>, &mut Context<Self>) + 'static) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some("Choose".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |this, cx| then(this, paths, cx));
            }
        })
        .detach();
    }

    /// What "Clear" would clear now: how many items, and their size.
    pub(super) fn selected(&self) -> (usize, u64) {
        to_clear(&self.rows, &self.filters).into_iter().fold((0, 0), |(n, b), i| (n + 1, b + self.rows[i].item.bytes))
    }

    pub(super) fn request_clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn clear(&mut self, targets: Vec<Item>, cx: &mut Context<Self>) {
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

    pub(super) fn toggle_keep(&mut self, ix: usize, cx: &mut Context<Self>) {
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

    pub(super) fn rebuild_lines(&mut self) {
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

    pub(super) fn shown_items(&self) -> Vec<usize> {
        self.lines.iter().filter_map(|l| if let Line::Item(i) = l { Some(*i) } else { None }).collect()
    }

    pub(super) fn move_cursor(&mut self, delta: isize) {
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

    pub(super) fn welcome(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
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
    pub(super) fn all_clean(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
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

    pub(super) fn results(&mut self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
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

    pub(super) fn render_line(&self, li: usize, t: Theme, cx: &mut Context<Self>) -> AnyElement {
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

    pub(super) fn preview_pane(&self, t: Theme, cx: &mut Context<Self>) -> Div {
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
                    Some(why) if !it.category.is_project() || crate::clean::rules::app_owned(&it.path) => format!("Check before clearing: {why}."),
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

    pub(super) fn footer(&self, t: Theme, cx: &mut Context<Self>) -> Div {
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
}
