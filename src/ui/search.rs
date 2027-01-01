//! The suggestion panel under the search box.

use super::*;

const SUG_H: f32 = 48.;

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
        let bar = div().h(px(46.)).flex_shrink_0().px_5().flex().items_center().gap_5().border_b_1().border_color(t.line).text_size(px(13.5)).text_color(t.muted);
        let bar = if let Some(e) = self.editing {
            bar.child(format!("Choose another {}", self.filters.get(e).map_or("", |f| f.kind()).to_lowercase())).child(div().flex_1()).child(
                link("sug-remove", "Remove filter", t).text_color(t.red).on_click(cx.listener(move |this, _, _, cx| {
                    if e < this.filters.len() {
                        this.filters.remove(e);
                    }
                    this.close_panel();
                    cx.notify();
                })),
            )
        } else {
            bar.child(if self.scanning { "Add a filter. The scan is still running." } else { "Add a filter" })
                .child(div().flex_1())
                .when(!self.filters.is_empty(), |d| {
                    d.child(link("sug-clear", "Clear filters", t).text_color(t.ink2).on_click(cx.listener(|this, _, _, cx| {
                        this.filters.clear();
                        cx.notify();
                    })))
                })
                .child(link("sug-done", "Show results", t).tooltip(tip(format!("{MOD} ↵ adds a filter and closes this"), "", t)).font_weight(FontWeight::MEDIUM).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.close_panel();
                        cx.notify();
                    },
                )))
        };
        let list_h = if self.sugs.is_empty() { 96. } else { (self.sugs.len() as f32 * SUG_H + 16.).min(352.) };
        card(t)
            .w_full()
            .min_h(px(0.))
            .rounded(px(6.))
            .border_color(t.line2)
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(bar)
            .child(div().h(px(list_h)).min_h(px(0.)).flex().flex_col().child(self.sug_list(t, cx)))
            .into_any_element()
    }

    /// The suggestions, under the search box. The page closes them on a click outside.
    pub(super) fn suggest_overlay(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        div()
            .absolute()
            .top(px(SEARCH_BOTTOM + 6.))
            .left_0()
            .right_0()
            .bottom_0()
            .px_8()
            .pb_4()
            .flex()
            .flex_col()
            .occlude()
            .child(self.suggest_panel(t, cx))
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
            .h(px(SUG_H))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .rounded(px(6.))
            .cursor_pointer()
            .when(cur, |d| d.bg(t.sel))
            .when(!cur, |d| d.hover(|s| s.bg(t.hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.pick_suggestion(i, true);
                cx.notify();
            }))
            .child(div().min_w(px(0.)).truncate().font_weight(FontWeight::MEDIUM).child(f.title()))
            .child(div().flex_shrink_0().text_size(px(13.5)).text_color(t.muted).child(f.kind()))
            .when(current, |d| d.child(div().text_size(px(12.5)).text_color(t.muted).child("current")))
            .child(div().flex_1())
            .child(div().flex_shrink_0().text_size(px(13.5)).text_color(t.muted).child(match n {
                0 => "no matches".to_string(),
                1 => "1 item".to_string(),
                n => format!("{n} items"),
            }))
            .child(div().w(px(90.)).flex_shrink_0().flex().justify_end().child(if *n > 0 { fmt_bytes(*bytes) } else { String::new() }))
            .into_any_element()
    }
}
