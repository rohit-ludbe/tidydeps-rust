//! Colours and fonts.

use super::*;

pub(super) const SERIF: &str = "IBM Plex Serif";

pub(super) const SANS: &str = "Geist";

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
}

pub(super) fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Catppuccin: Latte for light, Mocha for dark.
/// Order: paper, card, ink, ink2, muted, line, line2, hover, sel, green, amber, red.
pub(super) const LATTE: [u32; 12] = [0xeff1f5, 0xe6e9ef, 0x4c4f69, 0x5c5f77, 0x7c7f93, 0xdce0e8, 0xbcc0cc, 0xe6e9ef, 0xdce3f5, 0x40a02b, 0xdf8e1d, 0xd20f39];

pub(super) const MOCHA: [u32; 12] = [0x1e1e2e, 0x181825, 0xcdd6f4, 0xbac2de, 0x7f849c, 0x313244, 0x45475a, 0x262637, 0x2b2d45, 0xa6e3a1, 0xf9e2af, 0xf38ba8];

impl Theme {
    pub(super) fn from(p: [u32; 12]) -> Self {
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
        }
    }
    pub(super) fn pick(dark: bool) -> Self {
        Theme::from(if dark { MOCHA } else { LATTE })
    }
}

pub(super) fn load_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../../assets/fonts/IBMPlexSerif-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/IBMPlexSerif-Medium.ttf")),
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
