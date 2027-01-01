//! Line icons, built into the app.

use super::*;
use gpui::{svg, AssetSource, Svg};

pub(super) struct Icons;

macro_rules! icons {
    ($($name:literal),+ $(,)?) => {
        const ALL: &[(&str, &[u8])] = &[$(($name, include_bytes!(concat!("../../assets/icons/", $name, ".svg")))),+];
    };
}

icons!["search", "box", "layers", "refresh", "globe", "download", "server", "phone", "terminal", "disk", "folder", "file", "code", "database", "chevron"];

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ALL.iter().find(|(name, _)| *name == path).map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ALL.iter().map(|(name, _)| (*name).into()).collect())
    }
}

pub(super) fn icon(name: &'static str, side: f32, color: Hsla) -> Svg {
    svg().path(name).size(px(side)).flex_shrink_0().text_color(color)
}

/// Background and icon colour of a tile.
#[derive(Clone, Copy)]
pub(super) struct Tone(u32, u32);

pub(super) const ORANGE: Tone = Tone(0xffedd4, 0xca3500);
pub(super) const INDIGO: Tone = Tone(0xe0e7ff, 0x432dd7);
pub(super) const EMERALD: Tone = Tone(0xd0fae5, 0x007a55);
pub(super) const SKY: Tone = Tone(0xdff2fe, 0x0069a8);
pub(super) const PINK: Tone = Tone(0xfce7f3, 0xc6005c);
pub(super) const PURPLE: Tone = Tone(0xf3e8ff, 0x8200db);
pub(super) const STONE: Tone = Tone(0xe7e5e4, 0x44403b);

/// A rounded square with an icon, at the start of a row.
pub(super) fn tile(name: &'static str, tone: Tone) -> Div {
    div().size(px(34.)).flex_shrink_0().flex().items_center().justify_center().rounded(px(8.)).bg(c(tone.0)).child(icon(name, 18., c(tone.1)))
}

pub(super) fn category_tile(cat: Category) -> Div {
    let (name, tone) = match cat {
        Category::Dependencies => ("box", ORANGE),
        Category::BuildOutput => ("layers", INDIGO),
        Category::Cache => ("refresh", EMERALD),
        Category::GlobalCache => ("globe", SKY),
        Category::Installer => ("download", PINK),
        Category::Docker => ("server", SKY),
        Category::Emulator => ("phone", PURPLE),
        Category::Toolchain => ("terminal", STONE),
    };
    tile(name, tone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_has_a_built_in_icon() {
        for name in ["box", "layers", "refresh", "globe", "download", "server", "phone", "terminal"] {
            assert!(Icons.load(name).unwrap().is_some(), "{name}");
        }
    }
}
