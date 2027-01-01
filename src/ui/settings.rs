//! Settings page: preferences, auto-clean and updates.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsTab {
    General,
    Scanning,
    AutoClean,
    About,
}

impl SettingsTab {
    const ALL: [SettingsTab; 4] = [SettingsTab::General, SettingsTab::Scanning, SettingsTab::AutoClean, SettingsTab::About];

    fn label(self) -> &'static str {
        match self {
            SettingsTab::General => "General",
            SettingsTab::Scanning => "Scanning",
            SettingsTab::AutoClean => "Auto-clean",
            SettingsTab::About => "About",
        }
    }
}

impl TidyDeps {
    pub(super) fn update_auto(&mut self, f: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        f(&mut self.auto);
        auto::save(&self.auto);
        self.preview = None;
        cx.notify();
    }

    pub(super) fn toggle_schedule(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn auto_preview(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn auto_run_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn check_for_update(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn install_update(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn settings_view(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.settings_tab;
        let content = match tab {
            SettingsTab::General => self.settings_general(t, cx),
            SettingsTab::Scanning => self.settings_scanning(t, cx),
            SettingsTab::AutoClean => self.settings_auto(t, cx),
            SettingsTab::About => self.settings_about(t, cx),
        };
        let tabs = SettingsTab::ALL.map(|it| {
            strip_tab(it.label(), it.label(), it == tab, t).on_click(cx.listener(move |this, _, _, cx| {
                this.settings_tab = it;
                cx.notify();
            }))
        });
        // One id per tab, so each opens at its top.
        div()
            .id(("settings-scroll", tab as usize))
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .child(
                div().flex().justify_center().child(
                    div()
                        .w_full()
                        .max_w(px(860.))
                        .px_8()
                        .pt_10()
                        .pb_12()
                        .flex()
                        .flex_col()
                        .child(title("Settings", 34., t))
                        .child(card(t).mt_6().child(tab_strip(t).children(tabs)).child(content.mb(px(-1.)))),
                ),
            )
            .into_any_element()
    }

    fn settings_general(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .child(
                row_owned(
                    if MAC { "Show in the menu bar".into() } else { "Show in the system tray".into() },
                    Some("Keeps TidyDeps running there when you close the window. Applies the next time TidyDeps opens.".into()),
                    t,
                )
                .child(toggle("tray", self.auto.tray, t).on_click(cx.listener(|this, _, _, cx| this.update_auto(|s| s.tray = !s.tray, cx)))),
            )
            .child(
                row_owned(
                    "Warn when a drive is almost full".into(),
                    Some(format!(
                        "A notification when an internal drive drops under 10% free, at most once a day. Needs the {} icon.",
                        if MAC { "menu bar" } else { "tray" }
                    )),
                    t,
                )
                .child(toggle("disk-alerts", self.auto.disk_alerts, t).on_click(cx.listener(|this, _, _, cx| this.update_auto(|s| s.disk_alerts = !s.disk_alerts, cx)))),
            )
    }

    fn settings_scanning(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .child(subhead("Drives to scan", t))
            .children(self.volumes.iter().enumerate().map(|(i, v)| {
                let on = self.include.get(i).copied().unwrap_or(true);
                let free = format!("{} free of {}{}", fmt_bytes(v.free), fmt_bytes(v.total), if v.external { " · external" } else { "" });
                let (name, detail) = if v.name.is_empty() { (v.mount.display().to_string(), free) } else { (v.name.clone(), format!("{free} · {}", v.mount.display())) };
                row_owned(name, Some(detail), t).child(
                    toggle(("vol", i), on, t).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(b) = this.include.get_mut(i) {
                            *b = !*b;
                        }
                        cx.notify();
                    })),
                )
            }))
            .child(
                row_owned("Scan one folder".into(), Some("Instead of whole drives".into()), t).child(
                    button("folder", "Choose folder…", false, self.busy.is_none() && !self.scanning, t)
                        .on_click(cx.listener(|_, _, _, cx| Self::pick_folders(cx, |this, paths, cx| this.start_scan(paths, false, cx)))),
                ),
            )
            .child(subhead("Clearing", t))
            .child(
                row_owned("Send cleared items to".into(), Some(format!("Applies to the Clear button. Goes back to {} when you reopen TidyDeps.", trash_name())), t).child(
                    segmented(t)
                        .child(segment("m-trash", trash_name(), self.mode == DeleteMode::Trash, t).on_click(cx.listener(|this, _, _, cx| {
                            this.mode = DeleteMode::Trash;
                            cx.notify();
                        })))
                        .child(segment("m-perm", "Delete permanently", self.mode == DeleteMode::Permanent, t).on_click(cx.listener(|this, _, _, cx| {
                            this.mode = DeleteMode::Permanent;
                            cx.notify();
                        }))),
                ),
            )
    }

    fn settings_auto(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let s = self.auto.clone();
        let on = self.scheduled.unwrap_or(s.enabled);
        let busy = self.auto_busy.clone();
        let can = busy.is_none();
        let cat_row = |id: &'static str, label: &'static str, detail: &'static str, value: bool, f: fn(&mut Settings)| {
            row_owned(label.into(), Some(detail.into()), t).child(toggle(id, value, t).on_click(cx.listener(move |this, _, _, cx| this.update_auto(f, cx))))
        };
        let status = match (&busy, on) {
            (Some(b), _) if b.starts_with("Turning") => b.clone(),
            (_, true) => format!("On. Runs every day at {} in the background, even with TidyDeps closed.", schedule::RUN_TIME),
            (_, false) => "Off. Turn it on to clear unused folders on a schedule.".into(),
        };
        let mut content = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("master")
                    .px_6()
                    .py_5()
                    .flex()
                    .items_center()
                    .gap_8()
                    .border_b_1()
                    .border_color(t.line)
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
                                    .child(div().font_family(MONO).text_size(px(17.)).font_weight(FontWeight::MEDIUM).child("Clean automatically")),
                            )
                            .child(div().mt_1().text_size(px(14.)).text_color(if on { t.green } else { t.muted }).child(status)),
                    )
                    .child(switch(on, t)),
            )
            .child(subhead("Rules", t))
            .child(
                row_owned("Clear items unused for".into(), Some("Counted from the last change to the project itself".into()), t).child(segmented(t).children(
                    auto::DAY_CHOICES.iter().map(|&(d, label)| {
                        segment(("days", d as usize), label, s.days == d, t).on_click(cx.listener(move |this, _, _, cx| this.update_auto(|s| s.days = d, cx)))
                    }),
                )),
            )
            .child(cat_switch_row(cat_row, &s))
            .child(
                row_owned("Send to".into(), Some("Folders marked \u{201c}check before clearing\u{201d} are never auto-cleared".into()), t).child(
                    segmented(t)
                        .child(segment("a-trash", trash_name(), !s.permanent, t).on_click(cx.listener(|this, _, _, cx| this.update_auto(|s| s.permanent = false, cx))))
                        .child(segment("a-perm", "Delete permanently", s.permanent, t).on_click(cx.listener(|this, _, _, cx| this.update_auto(|s| s.permanent = true, cx)))),
                ),
            )
            .child(subhead("Where", t))
            .child(
                row_owned("Look in".into(), Some(if s.folders.is_empty() { "Every drive, including external ones".into() } else { format!("{} chosen folders", s.folders.len()) }), t).child(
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
                    .px_6()
                    .py_3()
                    .flex()
                    .items_center()
                    .gap_4()
                    .border_b_1()
                    .border_color(t.line)
                    .child(div().flex_1().min_w(px(0.)).truncate().text_size(px(14.)).child(self.short(f)))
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
                div().px_6().pb_4().text_size(px(14.)).text_color(t.muted).child(format!("Nothing protected yet. Pick an item in the list and press {MOD} K to keep its project.")),
            );
        }
        for (i, k) in s.keep.iter().enumerate() {
            content = content.child(
                div()
                    .px_6()
                    .py_3()
                    .flex()
                    .items_center()
                    .gap_4()
                    .border_b_1()
                    .border_color(t.line)
                    .child(div().flex_1().min_w(px(0.)).truncate().text_size(px(14.)).child(self.short(k)))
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
            row_owned(
                "What your rules match right now".into(),
                Some(match (&busy, &self.preview) {
                    (Some(b), _) if !b.starts_with("Turning") => b.clone(),
                    (_, Some(p)) => format!("{} items · {}", p.len(), fmt_bytes(p.iter().map(|i| i.bytes).sum())),
                    _ => "Nothing is removed by a preview".into(),
                }),
                t,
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
                        .px_6()
                        .py(px(9.))
                        .flex()
                        .gap_2()
                        .text_size(px(14.))
                        .child(div().min_w(px(0.)).truncate().font_weight(FontWeight::MEDIUM).child(name))
                        .child(div().flex_shrink_0().text_color(t.muted).child(format!("{folder} · {}", ago(it.idle_days))))
                        .child(div().flex_1())
                        .child(div().flex_shrink_0().child(fmt_bytes(it.bytes))),
                );
            }
            if p.len() > 8 {
                content = content.child(div().px_6().py_2().text_size(px(14.)).text_color(t.muted).child(format!("and {} more", p.len() - 8)));
            }
        }

        content = content.child(subhead("How it runs in the background", t)).child(div().px_6().pb_2().flex().flex_col().gap_2().children(
            schedule::how_it_works().iter().map(|step| div().relative().pl_4().text_size(px(14.)).text_color(t.ink2).child(
                div().absolute().left(px(2.)).top(px(11.)).w(px(6.)).h(px(1.)).bg(t.muted),
            ).child(*step)),
        ));

        content = content.child(subhead("History", t));
        if self.history.is_empty() {
            content = content.child(div().px_6().pb_4().text_size(px(14.)).text_color(t.muted).child("No runs yet."));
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
        content
    }

    fn settings_about(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let build = cfg!(debug_assertions).then(|| "Development build".to_string());
        let (update_detail, update_control) = match &self.update {
            UpdateState::Checking => ("Checking…".to_string(), None),
            UpdateState::Installing(v) => (format!("Installing {v}…"), None),
            UpdateState::Available(u) => (
                format!("Version {} is available.", u.version),
                Some(button("about-update", if update::can_install() { "Update and restart" } else { "Download" }, true, true, t).on_click(cx.listener(|this, _, _, cx| this.install_update(cx)))),
            ),
            UpdateState::UpToDate => ("You have the latest version.".into(), Some(button("about-check", "Check again", false, true, t).on_click(cx.listener(|this, _, _, cx| this.check_for_update(cx))))),
            UpdateState::Failed(e) => (e.clone(), Some(button("about-check", "Try again", false, true, t).on_click(cx.listener(|this, _, _, cx| this.check_for_update(cx))))),
            UpdateState::Idle => ("Every download is checked before it's installed.".into(), Some(button("about-check", "Check for updates", false, true, t).on_click(cx.listener(|this, _, _, cx| this.check_for_update(cx))))),
        };
        let freed = if self.totals.bytes == 0 {
            row_owned("Nothing cleared yet".into(), Some("Your running total shows up here after the first clear.".into()), t)
        } else {
            let since = if self.totals.since > 0 { format!(" since {}", fmt_date(self.totals.since).split(" · ").next().unwrap_or_default()) } else { String::new() };
            row_owned(
                format!("{} freed", auto::rounded_size(self.totals.bytes)),
                Some(format!("{} items{since}, by hand and by auto-clean", commas(self.totals.items))),
                t,
            )
        };
        div()
            .flex()
            .flex_col()
            .child(row_owned(format!("TidyDeps {}", env!("CARGO_PKG_VERSION")), build, t))
            .child(row_owned("Updates".into(), Some(update_detail), t).children(update_control))
            .child(
                row_owned("Check automatically".into(), Some("Look for a new version when TidyDeps opens.".into()), t)
                    .child(toggle("auto-update", self.auto.check_updates, t).on_click(cx.listener(|this, _, _, cx| this.update_auto(|s| s.check_updates = !s.check_updates, cx)))),
            )
            .child(subhead("Freed so far", t))
            .child(freed)
    }
}

/// The four category switches, as one block.
pub(super) fn cat_switch_row(mk: impl Fn(&'static str, &'static str, &'static str, bool, fn(&mut Settings)) -> Div, s: &Settings) -> Div {
    div()
        .flex()
        .flex_col()
        .child(mk("c-deps", "Dependencies", "node_modules, vendor, Pods and other installs", s.deps, |s| s.deps = !s.deps))
        .child(mk("c-builds", "Build output", "target, build, .next, DerivedData, bin and obj", s.builds, |s| s.builds = !s.builds))
        .child(mk("c-caches", "Project caches", "__pycache__, .gradle, .dart_tool and similar", s.caches, |s| s.caches = !s.caches))
        .child(mk("c-inst", "Old installers", ".dmg, .pkg, .msi and .exe files in Downloads and Desktop", s.installers, |s| s.installers = !s.installers))
}
