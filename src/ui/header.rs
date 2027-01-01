//! The bar at the top of the window, the search boxes, notices and the update bar.

use super::*;

/// Logo and button sit in equal columns, so the page names stay in the middle.
const SIDE: f32 = 216.;

impl TidyDeps {
    pub(super) fn header(&self, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let can_scan = !self.scanning && self.busy.is_none();
        div()
            .id("header")
            .h(px(64.))
            .flex_shrink_0()
            .px_8()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(t.line)
            .when(MAC, |d| {
                d.on_click(|e: &ClickEvent, window, _| {
                    if e.click_count() == 2 {
                        window.titlebar_double_click();
                    }
                })
            })
            .child(
                div()
                    .w(px(SIDE))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when(MAC, |d| d.pl(px(56.)))
                    .child(img(app_icon()).size(px(24.)).flex_shrink_0())
                    .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child("TidyDeps")),
            )
            .child(self.nav(t, cx))
            .child(
                div()
                    .w(px(SIDE))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .items_center()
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

    /// The pages, by name. The open one is highlighted.
    fn nav(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        div().flex_1().min_w(px(0.)).flex().justify_center().gap_2().children(
            [(Page::Results, "Clean up", "1"), (Page::Storage, "Storage", "2"), (Page::Ports, "Ports", "3"), (Page::Settings, "Settings", ",")].into_iter().map(|(page, label, key)| {
                let on = self.page == page;
                div()
                    .id(label)
                    .px_2()
                    .py(px(8.))
                    .cursor_pointer()
                    .font_family(MONO)
                    .text_size(px(14.5))
                    .text_color(if on { t.on_marker } else { t.ink2 })
                    .hover(|s| if on { s } else { s.text_color(t.ink) })
                    .tooltip(tip(format!("{MOD} {key}"), "", t))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.go(page);
                        cx.notify();
                    }))
                    .child(div().px(px(5.)).py(px(1.)).rounded(px(3.)).when(on, |d| d.bg(t.marker)).child(label))
            }),
        )
    }

    /// An empty search box, to put the query in.
    fn search_box(&self, t: Theme) -> Div {
        div()
            .w_full()
            .h(px(48.))
            .pl_4()
            .pr_3()
            .flex()
            .items_center()
            .gap_2()
            .overflow_hidden()
            .rounded(px(6.))
            .border_1()
            .border_color(t.line2)
            .bg(t.card)
            .child(div().mr_1().child(icon("search", 18., t.muted)))
    }

    /// The search box of the Clean up page, with its filters.
    pub(super) fn search(&self, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = self.suggest_open;
        self.search_box(t)
            .id("search")
            .when(open, |d| d.border_color(t.ink))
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
            .children(self.filters.iter().enumerate().map(|(i, f)| {
                let editing = self.editing == Some(i);
                let typed = editing && !self.query.is_empty();
                div()
                    .id(("chip", i))
                    .flex_shrink_0()
                    .h(px(34.))
                    .pl(px(9.))
                    .pr(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(7.))
                    .bg(t.violet.opacity(0.10))
                    .border_1()
                    .border_color(if editing { t.violet } else { t.violet.opacity(0.) })
                    .cursor_pointer()
                    .hover(|s| s.border_color(t.violet.opacity(0.4)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.edit_chip(i);
                        cx.notify();
                    }))
                    .child(if typed {
                        div()
                            .flex()
                            .items_center()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.query.clone())
                            .child(div().ml(px(1.)).w(px(1.5)).h(px(16.)).bg(t.ink))
                    } else {
                        div()
                            .px(px(1.))
                            .rounded(px(3.))
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .when(editing, |d| d.bg(t.violet.opacity(0.25)))
                            .child(f.title())
                    })
                    .child(div().text_size(px(12.5)).text_color(t.muted).child(f.kind()))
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
                div().text_color(t.muted).child("Search…")
            } else if self.query.is_empty() && self.filters.is_empty() {
                div()
                    .flex()
                    .items_center()
                    .child(div().w(px(1.5)).h(px(18.)).bg(t.ink))
                    .child(div().ml(px(6.)).text_color(t.muted).child("Search by project, language, age or size"))
            } else {
                div().flex().items_center().child(self.query.clone()).child(div().ml(px(1.)).w(px(1.5)).h(px(18.)).bg(t.ink))
            })
            .child(div().flex_1())
            .when(!open && self.filters.is_empty(), |d| d.child(kbd(format!("{MOD} F"), t)))
            .when(!open && !self.filters.is_empty(), |d| {
                d.child(link("clear-filters", "Clear filters", t).text_size(px(13.5)).text_color(t.ink2).on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.filters.clear();
                    cx.notify();
                })))
            })
            .when(open, |d| d.child(kbd("Esc", t)))
    }

    /// The search box of the Storage and Ports pages.
    pub(super) fn tool_search(&self, t: Theme) -> Div {
        let hint = if self.page == Page::Ports { "Search by port, project or process" } else { "Search this list" };
        let caret = || div().w(px(1.5)).h(px(18.)).bg(t.ink);
        self.search_box(t)
            .child(if self.tool_query.is_empty() {
                div().flex().items_center().child(caret()).child(div().ml(px(6.)).text_color(t.muted).child(hint))
            } else {
                div().flex().items_center().child(self.tool_query.clone()).child(caret().ml(px(1.)))
            })
            .child(div().flex_1())
            .when(!self.tool_query.is_empty(), |d| d.child(kbd("Esc", t)))
    }

    pub(super) fn notice_bar(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        self.notice.clone().map(|(text, err)| {
            let col = if err { t.red } else { t.green };
            div()
                .px_8()
                .py(px(9.))
                .flex()
                .items_center()
                .gap_2()
                .border_b_1()
                .border_color(t.line)
                .bg(col.opacity(0.09))
                .text_size(px(14.))
                .child(div().flex_1().min_w(px(0.)).text_color(if err { col } else { t.ink }).child(text))
                .child(close_button("notice-close", t).on_click(cx.listener(|this, _, _, cx| {
                    this.notice = None;
                    cx.notify();
                })))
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
                .px_8()
                .py(px(8.))
                .flex()
                .items_center()
                .gap_4()
                .border_b_1()
                .border_color(t.line)
                .bg(t.sel)
                .text_size(px(14.))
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
