//! Clean up page: scan, pick and clear.

use super::*;

/// Two lines of text and room around them.
pub(super) const ROW_H: f32 = 64.;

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
        self.opening(
            ("Find what your builds", "left behind."),
            "Old dependencies, build output, caches and installers, on every drive. Nothing is removed until you say so.".into(),
            t,
            cx,
        )
    }

    /// A scan finished and found nothing worth clearing.
    pub(super) fn all_clean(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let scope = if self.system_wide {
            let n = self.include.iter().filter(|b| **b).count();
            if n == 1 { "1 drive".to_string() } else { format!("{n} drives") }
        } else {
            "the folder you chose".to_string()
        };
        let took = self.elapsed.map(|e| format!(" in {:.1}s", e.as_secs_f32())).unwrap_or_default();
        self.opening(("Nothing", "to clean up."), format!("TidyDeps checked {scope}{took}. Try another folder, or scan again after your next build. Drives are turned on and off in Settings."), t, cx)
    }

    /// The page before there's a list: a headline, two ways to start, and your drives.
    fn opening(&self, head: (&'static str, &'static str), line: String, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let can_scan = self.busy.is_none();
        let drives = self.volumes.iter().take(5).map(|v| {
            let share = if v.total > 0 { v.total.saturating_sub(v.free) as f32 / v.total as f32 } else { 0. };
            div()
                .px_5()
                .py_4()
                .flex()
                .flex_col()
                .gap(px(10.))
                .border_t_1()
                .border_color(t.line)
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .gap_4()
                        .child(div().min_w(px(0.)).truncate().font_weight(FontWeight::MEDIUM).child(if v.name.is_empty() { v.mount.display().to_string() } else { v.name.clone() }))
                        .child(div().flex_shrink_0().text_color(t.ink2).child(format!("{} free", fmt_bytes(v.free)))),
                )
                .child(meter(share, t.violet, t))
        });
        div()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .child(
                div().flex_1().min_w(px(0.)).px_12().flex().flex_col().justify_center().child(headline(head.0, head.1, 34., t)).child(
                    div().mt_5().max_w(px(460.)).text_size(px(16.)).line_height(relative(1.5)).text_color(t.ink2).child(line),
                ).child(
                    div()
                        .mt_8()
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        .child(button("w-scan", "Scan all drives", true, can_scan, t).h(px(46.)).px_6().on_click(cx.listener(|this, _, _, cx| this.scan_all(cx))))
                        .child(button("w-folder", "Choose a folder…", false, can_scan, t).h(px(46.)).px_5().on_click(cx.listener(|_, _, _, cx| {
                            Self::pick_folders(cx, |this, paths, cx| this.start_scan(paths, false, cx))
                        }))),
                ),
            )
            .child(
                div()
                    .w(relative(0.42))
                    .flex_shrink_0()
                    .pr_12()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(card(t).rounded(px(8.)).child(title("Your drives", 15., t).px_5().py_4()).children(drives)),
            )
            .into_any_element()
    }

    pub(super) fn results(&mut self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let (_, picked) = self.selected();
        let all: u64 = self.rows.iter().map(|r| r.item.bytes).sum();
        let things = if self.rows.len() == 1 { "1 item".to_string() } else { format!("{} items", commas(self.rows.len() as u64)) };
        let (head, line) = if self.scanning {
            let at = self.short(Path::new(&self.current));
            (headline("Looking for things", "to clear.", 28., t), format!("{} folders checked{}{at}", commas(self.dirs_seen), if at.is_empty() { "" } else { " · " }))
        } else if self.rows.is_empty() {
            (headline("Nothing scanned", "yet.", 28., t), "Filters you add now apply to the next scan.".into())
        } else if !self.filters.is_empty() {
            let shown = self.shown_items();
            let bytes = shown.iter().map(|&i| self.rows[i].item.bytes).sum();
            (headline(fmt_bytes(bytes), if shown.len() == 1 { "in 1 match." } else { "in these matches." }, 28., t), format!("{} of {things} match your filters.", commas(shown.len() as u64)))
        } else {
            let took = self.elapsed.map(|e| format!(", found in {:.1}s", e.as_secs_f32())).unwrap_or_default();
            let line = format!("{} in {things}{took}.", fmt_bytes(all));
            if picked > 0 { (headline(fmt_bytes(picked), "ready to clear.", 28., t), line) } else { (headline("Pick what", "to clear.", 28., t), line) }
        };

        let list: AnyElement = if self.lines.is_empty() {
            let middle = div().flex_1().flex().flex_col().items_center().justify_center().gap_4().px_8().text_color(t.muted);
            if self.scanning {
                middle.child("What it finds shows up here.")
            } else if !self.filters.is_empty() && !self.rows.is_empty() {
                middle.child("Nothing matches these filters.").child(button("clear-all-filters", "Clear filters", false, true, t).on_click(cx.listener(|this, _, _, cx| {
                    this.filters.clear();
                    cx.notify();
                })))
            } else {
                middle.child("Nothing to clear here.")
            }
            .into_any_element()
        } else {
            uniform_list(
                "lines",
                self.lines.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| range.map(|li| this.render_line(li, t, cx)).collect::<Vec<_>>()),
            )
            .track_scroll(&self.list_scroll)
            .flex_1()
            .into_any_element()
        };
        let left = div()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .child(page_top(head, line, div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(self.search(t, cx)), t))
            .child(card(t).mx_8().mt_5().mb_6().flex_1().min_h(px(0.)).child(list))
            .when(self.suggest_open, |d| d.child(self.suggest_overlay(t, cx)));
        div()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .when(self.suggest_open, |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.close_panel();
                        this.focus.focus(window, cx);
                        cx.notify();
                    }),
                )
            })
            .child(left)
            .child(self.preview_pane(t, cx))
            .into_any_element()
    }

    pub(super) fn render_line(&self, li: usize, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        match self.lines[li] {
            Line::Head(g, n, bytes) => {
                let members: Vec<usize> =
                    self.lines[li + 1..].iter().map_while(|l| if let Line::Item(i) = l { Some(*i) } else { None }).collect();
                let state = group_state(&self.rows, &members, &self.auto.keep);
                div()
                    .w_full()
                    .h(px(ROW_H))
                    .pl_3()
                    .pr_5()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(t.line)
                    .bg(t.hover)
                    .child(
                        div()
                            .id(("head-cb", li))
                            .p_2()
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
                    .child(title(g.label(), 15., t).min_w(px(0.)).truncate())
                    .child(div().ml_1().flex_shrink_0().text_size(px(14.)).text_color(t.muted).child(n.to_string()))
                    .child(div().flex_1())
                    .child(div().flex_shrink_0().text_color(t.ink2).child(fmt_bytes(bytes)))
                    .into_any_element()
            }
            Line::Item(ix) => {
                let r = &self.rows[ix];
                let it = &r.item;
                let (name, folder) = Self::names(it);
                let cur = self.cursor == Some(ix);
                let kept = auto::is_kept(&it.path, &self.auto.keep);
                let about: Vec<String> = [folder, ago(it.idle_days), if kept { "kept".into() } else { String::new() }].into_iter().filter(|s| !s.is_empty()).collect();
                let about = if about.is_empty() { cat_name(it.category).to_string() } else { about.join(" · ") };
                div()
                    .id(("row", ix))
                    .w_full()
                    .h(px(ROW_H))
                    .pl_3()
                    .pr_5()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(t.line)
                    .cursor_pointer()
                    .when(cur, |d| d.bg(t.sel))
                    .when(!cur, |d| d.hover(|s| s.bg(t.hover)))
                    // Many rows share a name ("app node_modules"): the path tells them apart.
                    .when(it.command_text().is_none(), |d| d.tooltip(tip(self.short(&it.path), String::new(), t)))
                    // One click only looks; the checkbox, Space or a double-click selects.
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        if e.click_count() == 2 {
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
                            .p_2()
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
                    .child(category_tile(it.category))
                    .child(
                        div()
                            .ml_2()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name))
                            .child(div().truncate().text_size(px(13.5)).text_color(t.muted).child(about)),
                    )
                    .child(div().flex_shrink_0().child(fmt_bytes(it.bytes)))
                    .into_any_element()
            }
        }
    }

    /// Details of the item under the cursor.
    pub(super) fn preview_pane(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let Some(ix) = self.cursor.filter(|&i| i < self.rows.len()) else {
            let text = if self.scanning { "Details of what it finds show up here." } else { "Choose an item to see its details." };
            return side_pane("details", detail_empty(text, t), None, t);
        };
        let r = &self.rows[ix];
        let it = &r.item;
        let (name, folder) = Self::names(it);
        let kept = auto::is_kept(&it.path, &self.auto.keep);
        let path_reveal = it.path.clone();
        let can_reveal = it.path.exists();
        // Where it lives: the project folder, or the tool for things that aren't folders (Docker).
        let place = if it.category == Category::GlobalCache {
            self.short(&it.path)
        } else if can_reveal {
            it.path.parent().map(|p| self.short(p)).unwrap_or_default()
        } else {
            "managed by the tool".into()
        };
        let details = div()
            .child(detail_head(name, place, fmt_bytes(it.bytes), t))
            .when(!folder.is_empty(), |d| d.child(detail_row("Folder", folder, t)))
            .child(detail_row("Made by", it.ecosystem.to_string(), t))
            .when(it.idle_days.is_some(), |d| d.child(detail_row("Last change", ago(it.idle_days), t)))
            .when(can_reveal, |d| d.child(detail_row("Drive", self.drive_of(&it.path), t)))
            .child(detail_row("Get it back", regen(it), t))
            .when_some(it.command_text(), |d, cmd| d.child(detail_row("Cleared with", cmd, t)))
            .when(it.suggested, |d| d.child(detail_note(format!("Suggested. {}.", it.reason.trim_end_matches('.')), t.green)))
            .when(it.risk == Risk::Review && !it.suggested, |d| {
                // Tools explain their own risk; project folders get the general warning.
                let text = match it.reason.strip_prefix("Review: ") {
                    Some(why) if !it.category.is_project() || crate::clean::rules::app_owned(&it.path) => format!("Check before clearing: {why}."),
                    _ => "Check before clearing: this can hold things you made.".into(),
                };
                d.child(detail_note(text, t.amber))
            })
            .when(it.uncommitted, |d| d.child(detail_note("This repo has uncommitted changes, so it isn't pre-selected or auto-cleaned.", t.ink2)))
            .when(it.command_text().is_some(), |d| {
                d.child(detail_note(format!("Runs the tool's own cleanup, so it can't be restored from the {}.", trash_name()), t.ink2))
            });
        let actions = div()
            .child(action_row("a-sel", if r.selected { "Deselect".into() } else { "Select".into() }, &["Space"], t).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(r) = this.rows.get_mut(ix) {
                    r.selected = !r.selected;
                }
                cx.notify();
            })))
            .child(
                action_row("a-keep", if kept { "Stop keeping this project".into() } else { "Keep this project".into() }, &[MOD, "K"], t)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_keep(ix, cx))),
            )
            .when(can_reveal, |d| {
                d.child(action_row("a-reveal", format!("Reveal in {}", file_manager()), &[MOD, "R"], t).on_click(move |_, _, cx| cx.reveal_path(&path_reveal)))
            });
        side_pane("details", details, Some(actions), t)
    }

    pub(super) fn footer(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let (n, bytes) = self.selected();
        let ticked = self.rows.iter().filter(|r| r.selected).count();
        let hidden = ticked - n;
        let shown = self.shown_items();
        let permanent = self.mode == DeleteMode::Permanent;
        let can_clear = n > 0 && self.busy.is_none() && !self.scanning;
        let label = self.busy.clone().unwrap_or_else(|| if n == 0 { "Clear".into() } else { format!("Clear {}", fmt_bytes(bytes)) });
        let more_suggested = shown.iter().any(|&i| self.can_suggest(i) && !self.rows[i].selected);
        div()
            .h(px(68.))
            .flex_shrink_0()
            .px_8()
            .flex()
            .items_center()
            .gap_5()
            .border_t_1()
            .border_color(t.line)
            .bg(t.card)
            .text_size(px(14.))
            .when(!shown.is_empty(), |d| {
                d.child(div().font_weight(FontWeight::MEDIUM).child(format!("{} of {} selected", commas(n as u64), commas(shown.len() as u64))))
            })
            .when(more_suggested, |d| {
                d.child(link("select-suggested", "Select suggested", t).text_color(t.ink2).on_click(cx.listener(|this, _, _, cx| {
                    for i in this.shown_items() {
                        if this.can_suggest(i) {
                            this.rows[i].selected = true;
                        }
                    }
                    cx.notify();
                })))
            })
            .when(ticked > 0, |d| {
                d.child(link("deselect-all", "Deselect all", t).text_color(t.ink2).on_click(cx.listener(|this, _, _, cx| {
                    for r in &mut this.rows {
                        r.selected = false;
                    }
                    cx.notify();
                })))
            })
            .when(hidden > 0, |d| d.child(div().min_w(px(0.)).truncate().text_color(t.muted).child(format!("{hidden} more hidden by your filters won't be cleared"))))
            .child(div().flex_1())
            .child(div().flex_shrink_0().text_color(if permanent { t.red } else { t.muted }).child(if self.scanning {
                "You can clear when the scan finishes".to_string()
            } else if permanent {
                "Deletes permanently".to_string()
            } else {
                format!("Moves to the {}", trash_name())
            }))
            .child(
                button("clear", label, true, can_clear, t)
                    .h(px(42.))
                    .px_6()
                    .when(permanent, |b| b.bg(t.red).text_color(t.paper))
                    .when(can_clear, |b| b.on_click(cx.listener(|this, _, window, cx| this.request_clear(window, cx)))),
            )
    }

    /// Suggested, and not in a project you asked to keep.
    fn can_suggest(&self, ix: usize) -> bool {
        let it = &self.rows[ix].item;
        it.suggested && !auto::is_kept(&it.path, &self.auto.keep)
    }
}
