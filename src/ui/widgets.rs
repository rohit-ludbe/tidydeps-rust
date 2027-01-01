//! Small building blocks every page uses.

use super::*;

/// The app icon for small sizes (two rings instead of three), decoded once.
pub(super) fn app_icon() -> Arc<Image> {
    static ICON: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../assets/icon-small.png").to_vec()))).clone()
}

pub(super) fn title(text: impl Into<SharedString>, size_px: f32, t: Theme) -> Div {
    div().font_family(MONO).font_weight(FontWeight::MEDIUM).text_size(px(size_px)).line_height(relative(1.3)).text_color(t.ink).child(text.into())
}

/// A page's headline. Its end gets the highlighter.
pub(super) fn headline(plain: impl Into<SharedString>, marked: impl Into<SharedString>, size_px: f32, t: Theme) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(size_px * 0.42))
        .gap_y(px(4.))
        .child(title(plain, size_px, t))
        .child(title(marked, size_px, t).text_color(t.on_marker).bg(t.marker).px(px(size_px * 0.16)).mx(px(size_px * -0.04)).rounded(px(4.)))
}

pub(super) fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, filled: bool, enabled: bool, t: Theme) -> Stateful<Div> {
    div()
        .id(id.into())
        .h(px(38.))
        .px_4()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .font_family(MONO)
        .text_size(px(13.5))
        .font_weight(FontWeight::MEDIUM)
        .when(filled, |d| d.bg(t.ink).text_color(t.paper))
        .when(!filled, |d| d.bg(t.card).border_1().border_color(t.line2).text_color(t.ink))
        .child(label.into())
        .when(!enabled, |d| d.opacity(0.45))
        .when(enabled && filled, |d| d.cursor_pointer().hover(|s| s.opacity(0.85)))
        .when(enabled && !filled, |d| d.cursor_pointer().hover(|s| s.bg(t.sel)))
}

pub(super) fn kbd(text: impl Into<SharedString>, t: Theme) -> Div {
    div().flex_shrink_0().px(px(6.)).py(px(1.)).rounded(px(4.)).bg(t.sel).font_family(MONO).text_size(px(12.)).text_color(t.muted).child(text.into())
}

pub(super) fn checkbox(on: bool, t: Theme) -> Div {
    checkbox_state(Some(on), t)
}

/// `None` is the mixed state: some of a section is selected.
pub(super) fn checkbox_state(state: Option<bool>, t: Theme) -> Div {
    let on = state != Some(false);
    div()
        .size(px(18.))
        .flex_shrink_0()
        .rounded(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.))
        .font_weight(FontWeight::BOLD)
        .when(on, |d| d.bg(t.ink).text_color(t.paper).child(if state.is_none() { "–" } else { "✓" }))
        .when(!on, |d| d.bg(t.card).border_1().border_color(t.muted))
}

pub(super) fn switch(on: bool, t: Theme) -> Div {
    div()
        .w(px(34.))
        .h(px(20.))
        .flex_shrink_0()
        .rounded_full()
        .p(px(2.))
        .flex()
        .bg(if on { t.ink } else { t.muted })
        .when(on, |d| d.justify_end())
        .child(div().size(px(16.)).rounded_full().bg(t.paper))
}

/// Title of a group of rows inside a card.
pub(super) fn subhead(text: &str, t: Theme) -> Div {
    title(text.to_string(), 16., t).px_6().pt_8().pb_2()
}

/// A label and its value, inside a card.
pub(super) fn fact(label: impl Into<SharedString>, value: impl IntoElement, t: Theme) -> Div {
    div()
        .px_6()
        .py(px(10.))
        .flex()
        .justify_between()
        .gap_6()
        .border_b_1()
        .border_color(t.line)
        .text_size(px(14.))
        .child(div().flex_shrink_0().text_color(t.ink2).child(label.into()))
        .child(div().min_w(px(0.)).child(value))
}

/// One choice out of a few, side by side. Fill it with [`segment`]s.
pub(super) fn segmented(t: Theme) -> Div {
    div().flex().flex_shrink_0().p(px(3.)).gap(px(2.)).rounded(px(8.)).border_1().border_color(t.line2).bg(t.card)
}

pub(super) fn segment(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool, t: Theme) -> Stateful<Div> {
    div()
        .id(id.into())
        .h(px(30.))
        .px_3()
        .flex()
        .items_center()
        .rounded(px(5.))
        .cursor_pointer()
        .text_size(px(13.5))
        .when(active, |d| d.bg(t.ink).text_color(t.paper).font_weight(FontWeight::MEDIUM))
        .when(!active, |d| d.text_color(t.ink2).hover(|s| s.text_color(t.ink).bg(t.sel)))
        .child(label.into())
}

/// Tabs across the top edge of a card. Fill it with [`strip_tab`]s.
pub(super) fn tab_strip(t: Theme) -> Div {
    div().w_full().h(px(48.)).flex_shrink_0().flex().bg(t.line).gap(px(1.))
}

pub(super) fn strip_tab(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool, t: Theme) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .px_2()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .font_family(MONO)
        .text_size(px(14.))
        .when(active, |d| d.bg(t.card).text_color(t.ink).font_weight(FontWeight::MEDIUM))
        .when(!active, |d| d.bg(t.sel).border_b_1().border_color(t.line).text_color(t.ink2).hover(|s| s.text_color(t.ink).bg(t.hover)))
        .child(div().truncate().child(label.into()))
}

/// An on/off switch to click.
pub(super) fn toggle(id: impl Into<ElementId>, on: bool, t: Theme) -> Stateful<Div> {
    div().id(id.into()).p_1().mr(px(-4.)).cursor_pointer().child(switch(on, t))
}

/// A small square button with a cross, to close or remove something.
pub(super) fn close_button(id: impl Into<ElementId>, t: Theme) -> Stateful<Div> {
    div()
        .id(id.into())
        .size(px(24.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .text_size(px(16.))
        .text_color(t.ink2)
        .hover(|s| s.bg(t.line2).text_color(t.ink))
        .child("×")
}

/// A thin bar filled to `share` (0 to 1).
pub(super) fn meter(share: f32, fill: Hsla, t: Theme) -> Div {
    div().w_full().h(px(4.)).rounded_full().bg(t.line).child(div().h_full().w(relative(share.clamp(0.01, 1.))).rounded_full().bg(fill))
}

/// A white sheet with a thin border, holding a list or a form.
pub(super) fn card(t: Theme) -> Div {
    div().flex().flex_col().overflow_hidden().border_1().border_color(t.line).bg(t.card)
}

/// Top of the details: what it is, where it lives, and the one number that matters.
pub(super) fn detail_head(name: impl Into<SharedString>, place: impl Into<SharedString>, value: impl Into<SharedString>, t: Theme) -> Div {
    div()
        .pb_5()
        .flex()
        .flex_col()
        .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(name.into()))
        .child(div().mt_1().truncate().text_size(px(13.5)).text_color(t.muted).child(place.into()))
        .child(title(value, 28., t).mt_4())
}

pub(super) fn detail_row(label: impl Into<SharedString>, value: impl Into<SharedString>, t: Theme) -> Div {
    div()
        .py(px(10.))
        .flex()
        .justify_between()
        .gap_4()
        .border_t_1()
        .border_color(t.line)
        .text_size(px(14.))
        .child(div().flex_shrink_0().text_color(t.ink2).child(label.into()))
        .child(div().min_w(px(0.)).text_right().child(value.into()))
}

/// A sentence under the details.
pub(super) fn detail_note(text: impl Into<SharedString>, color: Hsla) -> Div {
    div().mt_3().text_size(px(14.)).text_color(color).child(text.into())
}

/// Nothing chosen yet.
pub(super) fn detail_empty(text: impl Into<SharedString>, t: Theme) -> Div {
    div().pt_16().px_4().text_center().text_color(t.muted).child(text.into())
}

/// The side of a list page: details of the item under the cursor, and what you can do with it.
pub(super) fn side_pane(id: &'static str, details: Div, actions: Option<Div>, t: Theme) -> Div {
    div()
        .w(px(340.))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .border_l_1()
        .border_color(t.line)
        .bg(t.card)
        .child(div().id(id).flex_1().min_h(px(0.)).overflow_y_scroll().child(details.px_6().py_6().flex().flex_col()))
        .children(actions.map(|a| a.flex_shrink_0().px_3().py_3().flex().flex_col().border_t_1().border_color(t.line)))
}

/// Where the search box ends, measured from the top of a list page.
pub(super) const SEARCH_BOTTOM: f32 = 164.;

/// Headline, one quiet line and the search box. Fixed heights, so the suggestions know where to open.
pub(super) fn page_top(head: Div, line: impl Into<SharedString>, search: impl IntoElement, t: Theme) -> Div {
    div()
        .flex_shrink_0()
        .px_8()
        .h(px(SEARCH_BOTTOM))
        .pt(px(28.))
        .flex()
        .flex_col()
        .child(div().h(px(42.)).overflow_hidden().child(head.flex_nowrap()))
        .child(div().mt(px(6.)).h(px(22.)).truncate().text_color(t.ink2).child(line.into()))
        .child(div().mt(px(18.)).h(px(48.)).child(search))
}

pub(super) fn link(id: impl Into<ElementId>, label: impl Into<SharedString>, t: Theme) -> Stateful<Div> {
    div().id(id.into()).flex_shrink_0().cursor_pointer().text_color(t.ink).hover(|s| s.underline()).child(label.into())
}

/// Tooltip: a line of text and, under it, a quieter one.
pub(super) struct Tip {
    text: SharedString,
    note: SharedString,
    t: Theme,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.t;
        // Padding keeps the card clear of the pointer.
        div().pl_2().pt_2().child(
            div()
                .max_w(px(520.))
                .px_3()
                .py(px(7.))
                .rounded(px(8.))
                .border_1()
                .border_color(t.line2)
                .bg(t.card)
                .shadow_md()
                .font_family(SANS)
                .text_color(t.ink)
                .text_size(px(13.))
                .child(self.text.clone())
                .when(!self.note.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(t.ink2).child(self.note.clone()))),
        )
    }
}

pub(super) fn tip(text: impl Into<SharedString>, note: impl Into<SharedString>, t: Theme) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (text, note) = (text.into(), note.into());
    move |_, cx| cx.new(|_| Tip { text: text.clone(), note: note.clone(), t }).into()
}

/// A clickable line under the details, with its shortcut.
pub(super) fn action_row(id: &'static str, label: String, keys: &[&'static str], t: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(38.))
        .px_3()
        .flex()
        .items_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(t.sel))
        .child(div().flex_1().child(label))
        .when(!keys.is_empty(), |d| d.child(kbd(keys.join(" "), t)))
}

/// Title of a group in the Storage and Ports lists, one row tall.
pub(super) fn group_band(label: &str, note: String, right: String, height: f32, t: Theme) -> AnyElement {
    div()
        .w_full()
        .h(px(height))
        .px_5()
        .flex()
        .items_center()
        .gap_3()
        .border_b_1()
        .border_color(t.line)
        .bg(t.hover)
        .child(title(label.to_string(), 15., t).min_w(px(0.)).truncate())
        .child(div().flex_shrink_0().text_size(px(13.)).text_color(t.muted).child(note))
        .child(div().flex_1())
        .child(div().flex_shrink_0().text_size(px(13.)).text_color(t.ink2).child(right))
        .into_any_element()
}

/// A setting: what it is on the left, its control (added by the caller) on the right.
pub(super) fn row_owned(label: String, detail: Option<String>, t: Theme) -> Div {
    div()
        .px_6()
        .py(px(18.))
        .flex()
        .items_center()
        .justify_between()
        .gap_8()
        .border_b_1()
        .border_color(t.line)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w(px(0.))
                .child(div().font_weight(FontWeight::MEDIUM).child(label))
                .when_some(detail, |d, s| d.child(div().text_size(px(13.5)).text_color(t.muted).child(s))),
        )
}
