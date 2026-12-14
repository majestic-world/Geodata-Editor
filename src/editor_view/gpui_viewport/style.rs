use std::borrow::Cow;

use gpui::{App, Div, Rgba, Svg, div, prelude::*, px, rgb, svg};

use crate::editor::EditorTheme;

pub(super) const MONO: &str = "JetBrains Mono";

pub(super) fn fonts(cx: &App) -> Result<(), String> {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!("../../../resources/fonts/Inter.ttf")),
            Cow::Borrowed(include_bytes!("../../../resources/fonts/JetBrainsMono.ttf")),
        ])
        .map_err(|error| format!("Não foi possível carregar as fontes: {error}"))
}

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub bg: Rgba,
    pub panel: Rgba,
    pub well: Rgba,
    pub line: Rgba,
    pub gold: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub hover: Rgba,
    pub selected: Rgba,
    pub good: Rgba,
    pub error: Rgba,
}

impl From<EditorTheme> for Palette {
    fn from(theme: EditorTheme) -> Self {
        let [
            bg,
            panel,
            well,
            line,
            gold,
            text,
            muted,
            hover,
            selected,
            good,
            error,
        ] = match theme {
            EditorTheme::Dark => [
                0x282828, 0x222222, 0x171717, 0x383838, 0xebc785, 0xe8e8e8, 0xa3a3a3, 0x333333,
                0x414141, 0x78d69b, 0xf28b82,
            ],
            EditorTheme::Light => [
                0xeae9e6, 0xf9f9f8, 0xffffff, 0xd4d3cf, 0x855908, 0x24231f, 0x615f5a, 0xe9e8e4,
                0xdcdad5, 0x13683e, 0xb52521,
            ],
        }
        .map(rgb);
        Self {
            bg,
            panel,
            well,
            line,
            gold,
            text,
            muted,
            hover,
            selected,
            good,
            error,
        }
    }
}

pub(super) fn row() -> Div {
    div().flex().items_center()
}
pub(super) fn column() -> Div {
    div().flex().flex_col()
}
pub(super) fn divider(p: Palette) -> Div {
    div().flex_none().w(px(1.)).h(px(20.)).mx_2().bg(p.line)
}

// All glyphs share a 24-unit grid, open strokes and rounded joins.
macro_rules! glyphs {
    ($($name:ident: $path:literal),* $(,)?) => {
        #[derive(Clone, Copy)]
        pub(super) enum Icon { $($name),* }
        impl Icon {
            pub(super) fn draw(self, size: f32) -> Svg {
                let bytes: &[u8] = match self { $(Self::$name => concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" d=""#, $path, r#""/></svg>"#).as_bytes()),* };
                svg().data(bytes).flex_none().size(px(size))
            }
        }
    }
}

glyphs! {
    Plus: "M4 12h16M12 4v16",
    Check: "M4 13l5 5L20 6", Right: "M9 6l6 6-6 6",
    Target: "M20 12a8 8 0 1 1-16 0 8 8 0 1 1 16 0M12 1v6M12 17v6M1 12h6M17 12h6M12 12h.1",
    Grid: "M3 3h18v18H3zM3 9h18M3 15h18M9 3v18M15 3v18",
    Eye: "M2 12Q12 -4 22 12 12 28 2 12M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0",
    Compass: "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M8 16l2-6 6-2-2 6z",
    File: "M5 2h9l5 5v15H5zM14 2v6h5M9 13h6M9 17h5",
    More: "M5 12h.5m6.5 0h.5m6.5 0h.5",
    Arrow: "M3 12h18m-7-7 7 7-7 7",
    Layers: "M2 7 12 2 22 7 12 12Z M2 12 12 17 22 12 M2 17 12 22 22 17",
    Down: "M6 9 12 15 18 9",
    Open: "M3 18V5h7l3 3h8v3M3 19l3-8h16l-3 8Z",
    Save: "M4 3h12l5 5v13H3V3zM8 3v6h7V3M7 21v-8h10v8",
    Undo: "M8 4 3 9l5 5M3 9h11a6 6 0 0 1 0 12h-3",
    Redo: "M16 4l5 5-5 5M21 9H10a6 6 0 0 0 0 12h3",
    Sun: "M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.5 1.5M17.5 17.5 19 19M19 5l-1.5 1.5M6.5 17.5 5 19",
    Moon: "M10 3a9 9 0 1 0 11 11A9 9 0 0 1 10 3Z",
    Min: "M4 12h16", Max: "M5 5h14v14H5z", Restore: "M4 8h12v12H4zM8 8V4h12v12h-4", Close: "M5 5l14 14M5 19 19 5",
    Help: "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0 M9 9a3 3 0 1 1 4 3l-1 2M12 17v.1",
    Cube: "M12 2 3 7v10l9 5 9-5V7ZM3 7l9 5 9-5M12 12v10",
}
