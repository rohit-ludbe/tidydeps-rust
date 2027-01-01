//! The suggestion panel under the search box.

use super::*;

impl TidyDeps {
    /// Filters worth offering for the current query, with what each would show.
    pub(super) fn rebuild_suggestions(&mut self) {
        let drives: Vec<PathBuf> = self.volumes.iter().map(|v| v.mount.clone()).collect();
        self.sugs = suggest(&self.rows, &self.filters, self.editing, &self.query, &drives);
        self.sug_cursor = self.sug_cursor.filter(|_| !self.sugs.is_empty()).map(|c| c.min(self.sugs.len() - 1));
    }

    pub(super) fn pick_suggestion(&mut self, i: usize, close: bool) {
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

    pub(super) fn edit_chip(&mut self, i: usize) {
        self.page = Page::Results;
        self.editing = Some(i);
        self.suggest_open = true;
        self.query.clear();
        self.sug_cursor = None;
        self.sug_scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub(super) fn close_panel(&mut self) {
        self.suggest_open = false;
        self.editing = None;
        self.query.clear();
    }

    pub(super) fn move_sug(&mut self, delta: isize) {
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

    pub(super) fn suggest_panel(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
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
    pub(super) fn panel_box(&self, hints: Div, t: Theme, cx: &mut Context<Self>) -> AnyElement {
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
    pub(super) fn suggest_overlay(&self, t: Theme, cx: &mut Context<Self>) -> Div {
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

    pub(super) fn sug_list(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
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

    pub(super) fn render_sug(&self, i: usize, t: Theme, cx: &mut Context<Self>) -> AnyElement {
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
}
