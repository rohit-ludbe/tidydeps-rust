//! Colours and fonts: black ink on off-white paper, with one yellow highlighter.

use super::*;

/// Everything you read.
pub(super) const SANS: &str = "Geist";

/// Headings, buttons and navigation.
pub(super) const MONO: &str = "Geist Mono";

#[derive(Clone, Copy)]
pub(super) struct Theme {
    pub(super) paper: Hsla,
    pub(super) card: Hsla,
    pub(super) ink: Hsla,
    pub(super) ink2: Hsla,
    pub(super) muted: Hsla,
    pub(super) line: Hsla,
    pub(super) line2: Hsla,
    pub(super) hover: Hsla,
    pub(super) sel: Hsla,
    pub(super) green: Hsla,
    pub(super) amber: Hsla,
    pub(super) red: Hsla,
    /// Bars, and filters in the search box.
    pub(super) violet: Hsla,
    /// The highlighter: the end of a headline and the open page. Nothing else.
    pub(super) marker: Hsla,
    pub(super) on_marker: Hsla,
}

pub(super) fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Order: paper, card, ink, ink2, muted, line, line2, hover, sel, green, amber, red, violet.
const COLORS: [u32; 13] = [0xf9f9f8, 0xffffff, 0x0e1310, 0x47504a, 0x666f69, 0xe5e8e4, 0xd3d9d3, 0xf6f7f5, 0xf2f3f1, 0x1f7a4d, 0x973c00, 0xa8352b, 0x4f46e5];

const MARKER: u32 = 0xfde58a;

const ON_MARKER: u32 = 0x0e1310;

impl Theme {
    pub(super) fn new() -> Self {
        let p = COLORS;
        Theme {
            paper: c(p[0]),
            card: c(p[1]),
            ink: c(p[2]),
            ink2: c(p[3]),
            muted: c(p[4]),
            line: c(p[5]),
            line2: c(p[6]),
            hover: c(p[7]),
            sel: c(p[8]),
            green: c(p[9]),
            amber: c(p[10]),
            red: c(p[11]),
            violet: c(p[12]),
            marker: c(MARKER),
            on_marker: c(ON_MARKER),
        }
    }
}

pub(super) fn load_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../../assets/fonts/Geist-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Geist-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Geist-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/GeistMono-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/GeistMono-Medium.ttf")),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("could not load bundled fonts: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(hex: u32) -> f64 {
        let part = |shift: u32| {
            let v = ((hex >> shift) & 255) as f64 / 255.;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
    }

    /// WCAG AA: 4.5 to 1 for normal text, on every background text sits on.
    #[test]
    fn text_is_readable() {
        for text in [2, 3, 4, 9, 10, 11, 12] {
            for back in [0, 1, 7, 8] {
                let (a, b) = (luminance(COLORS[text]), luminance(COLORS[back]));
                let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(ratio >= 4.5, "colour {text} on {back} is only {ratio:.2} to 1");
            }
        }
    }
}
