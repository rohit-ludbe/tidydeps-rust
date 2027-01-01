//! The top of the window: search box, page tabs, notices and the update bar.

use super::*;

impl TidyDeps {
    pub(super) fn header(&self, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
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

    /// Page switcher under the header.
    pub(super) fn nav(&self, t: Theme, cx: &mut Context<Self>) -> Div {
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

    /// The header's search box on the Storage and Ports pages.
    pub(super) fn tool_search(&self, t: Theme) -> Div {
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

    pub(super) fn notice_bar(&self, t: Theme) -> Option<Div> {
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

    pub(super) fn update_bar(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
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
}
