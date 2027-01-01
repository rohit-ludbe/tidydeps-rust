//! Small building blocks every page uses.

use super::*;

/// The app icon for small sizes (two rings instead of three), decoded once.
pub(super) fn app_icon() -> Arc<Image> {
    static ICON: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../assets/icon-small.png").to_vec()))).clone()
}

pub(super) fn title(text: impl Into<SharedString>, size_px: f32, t: Theme) -> Div {
    div().font_family(SERIF).text_size(px(size_px)).line_height(relative(1.15)).text_color(t.ink).child(text.into())
}

pub(super) fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, filled: bool, enabled: bool, t: Theme) -> Stateful<Div> {
    div()
        .id(id.into())
        .h(px(34.))
        .px(px(14.))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .text_size(px(13.5))
        .font_weight(FontWeight::MEDIUM)
        .when(filled, |d| d.bg(t.ink).text_color(t.paper))
        .when(!filled, |d| d.border_1().border_color(t.line2).text_color(t.ink))
        .child(label.into())
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled && filled, |d| d.cursor_pointer().hover(|s| s.opacity(0.85)))
        .when(enabled && !filled, |d| d.cursor_pointer().hover(|s| s.bg(t.hover)))
}

pub(super) fn kbd(text: impl Into<SharedString>, t: Theme) -> Div {
    div()
        .flex_shrink_0()
        .px(px(5.))
        .rounded(px(4.))
        .border_1()
        .border_b_2()
        .border_color(t.line2)
        .font_family(MONO)
        .text_size(px(11.))
        .text_color(t.ink2)
        .child(text.into())
}

pub(super) fn checkbox(on: bool, t: Theme) -> Div {
    checkbox_state(Some(on), t)
}

/// `None` is the mixed state: some of a section is selected.
pub(super) fn checkbox_state(state: Option<bool>, t: Theme) -> Div {
    let on = state != Some(false);
    div()
        .size(px(15.))
        .flex_shrink_0()
        .rounded(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .when(on, |d| d.bg(t.ink).text_color(t.paper).child(if state.is_none() { "–" } else { "✓" }))
        .when(!on, |d| d.border_1().border_color(t.line2))
}

pub(super) fn switch(on: bool, t: Theme) -> Div {
    div()
        .w(px(34.))
        .h(px(20.))
        .flex_shrink_0()
        .rounded_full()
        .p(px(2.))
        .flex()
        .bg(if on { t.ink } else { t.line2 })
        .when(on, |d| d.justify_end())
        .child(div().size(px(16.)).rounded_full().bg(t.paper))
}

/// Small uppercase label that sits between a serif section title and its rows.
pub(super) fn subhead(text: &str, t: Theme) -> Div {
    div()
        .mt_8()
        .mb_1()
        .flex()
        .items_center()
        .gap_3()
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.ink2)
        .child(text.to_uppercase())
        .child(div().flex_1().h(px(1.)).bg(t.line))
}

pub(super) fn leader(t: Theme) -> Div {
    div().flex_1().min_w(px(12.)).mx_2().mb(px(4.)).border_b_1().border_dashed().border_color(t.line2)
}

/// "label ........ value" row.
pub(super) fn fact(label: impl Into<SharedString>, value: impl IntoElement, t: Theme) -> Div {
    div()
        .flex()
        .items_end()
        .py(px(5.))
        .text_size(px(13.5))
        .child(div().flex_shrink_0().text_color(t.muted).child(label.into()))
        .child(leader(t))
        .child(div().flex_shrink_0().child(value))
}

pub(super) fn text_option(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool, t: Theme) -> Stateful<Div> {
    div()
        .id(id.into())
        .cursor_pointer()
        .text_color(if active { t.ink } else { t.muted })
        .when(active, |d| d.underline().font_weight(FontWeight::MEDIUM))
        .hover(|s| s.text_color(t.ink))
        .child(label.into())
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

/// A clickable line in a preview pane, with its shortcut.
pub(super) fn action_row(id: &'static str, label: String, keys: &[&'static str], t: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1()
        .py(px(5.))
        .px_2()
        .mx(px(-8.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(t.hover))
        .child(div().flex_1().child(label))
        .children(keys.iter().map(|k| kbd(*k, t)))
}

/// Tinted group header, one row tall, for the Storage and Ports lists.
pub(super) fn group_band(label: &str, note: String, right: String, green: bool, t: Theme) -> AnyElement {
    let band = div()
        .w_full()
        .h(px(32.))
        .px_3()
        .flex()
        .items_center()
        .gap_3()
        .rounded(px(8.))
        .bg(if green { t.green.opacity(0.10) } else { t.hover })
        .text_size(px(12.5))
        .child(div().min_w(px(0.)).truncate().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(if green { t.green } else { t.ink2 }).child(label.to_uppercase()))
        .child(div().flex_shrink_0().text_color(t.muted).child(note))
        .child(div().flex_1())
        .child(div().flex_shrink_0().text_color(t.ink2).child(right));
    div().w_full().h(px(ROW_H)).flex().items_end().child(band).into_any_element()
}

pub(super) fn row_owned(label: String, detail: Option<String>, t: Theme) -> Div {
    div()
        .py_3()
        .flex()
        .items_center()
        .justify_between()
        .gap_6()
        .border_b_1()
        .border_color(t.line)
        .child(
            div()
                .flex()
                .flex_col()
                .min_w(px(0.))
                .child(div().child(label))
                .when_some(detail, |d, s| d.child(div().text_size(px(12.5)).text_color(t.muted).child(s))),
        )
}
