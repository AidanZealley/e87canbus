//! Every colour, size and font in the app.
//!
//! Views take colours from [`Palette`] and the components get the same ones through their theme, so
//! nothing else names a colour. Colour means something here: a bus, something to worry about, or a light on
//! the car.

use std::borrow::Cow;
use std::rc::Rc;

use cancraft_core::can::Bus;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::theme::{ThemeConfig, ThemeConfigColors, ThemeMode};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme};
use gpui_kit::{App, ElementId, Entity, Hsla, Pixels, Rgba, SharedString, Styled as _, px};

/// Names inside the font files in `fonts/`, which are built in so every computer looks the same.
const FONT: &str = "Geist";
const MONO: &str = "JetBrains Mono";

/// Ordinary text.
const TEXT: Pixels = px(13.);
/// Hex.
pub const MONO_TEXT: Pixels = px(11.5);
/// A page's or an item's own title.
pub const TITLE: Pixels = px(15.);

/// The strip with the tabs: one is this far from the next, and from the page below it.
pub const TAB_GAP: Pixels = px(6.);
pub const TITLE_BAR: Pixels = px(42.);
/// The heading of a page.
pub const BAR: Pixels = px(44.);
pub const FOOTER: Pixels = px(42.);
/// A row of filters.
pub const TOOLBAR: Pixels = px(40.);
pub const SIDEBAR: Pixels = px(216.);
/// Between the page and the edge of the window.
pub const GUTTER: Pixels = px(8.);
/// The closer look at one thing, beside the page.
pub const INSPECTOR: Pixels = px(304.);
pub const TAB: Pixels = px(28.);
pub const TAB_WIDTH: Pixels = px(176.);
pub const BUTTON: Pixels = px(26.);
pub const DOT: Pixels = px(6.);

/// The search box, and how far down the window it opens.
pub const SEARCH: Pixels = px(600.);
pub const SEARCH_TOP: Pixels = px(92.);

/// Long text is set larger, and no wider than is easy to read.
pub const ARTICLE: Pixels = px(704.);
pub const ARTICLE_TEXT: Pixels = px(14.5);
pub const ARTICLE_LINE: Pixels = px(25.);

pub fn heading(level: u8) -> Pixels {
    match level {
        1 => px(25.),
        2 => px(17.),
        _ => ARTICLE_TEXT,
    }
}

pub struct Palette {
    /// Behind everything.
    pub window: Rgba,
    /// The page.
    pub panel: Rgba,
    /// Above the page, such as a menu.
    pub raised: Rgba,
    pub hover: Rgba,
    pub selected: Rgba,
    pub line: Rgba,
    /// Around things that can be pressed.
    pub strong_line: Rgba,
    /// Text in four strengths.
    pub ink: Rgba,
    pub text: Rgba,
    pub quiet: Rgba,
    pub faint: Rgba,
    /// The one button that matters most, and the text on it.
    pub button: Rgba,
    pub on_button: Rgba,
    /// Around whatever has the keyboard.
    pub focus: Rgba,
    pub warning: Rgba,
    pub good: Rgba,
    kcan: Rgba,
    ptcan: Rgba,
    fcan: Rgba,
    lamps: [Rgba; 3],
}

/// The colour of a light on a car.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lamp {
    White,
    Amber,
    Red,
}

static DARK: Palette = Palette {
    window: rgba(0x090909ff),
    panel: rgba(0x101011ff),
    raised: rgba(0x1a1a1dff),
    hover: rgba(0xffffff09),
    selected: rgba(0xffffff10),
    line: rgba(0xffffff12),
    strong_line: rgba(0xffffff24),
    ink: rgba(0xf2f2f3ff),
    text: rgba(0xb4b5b9ff),
    quiet: rgba(0x85868cff),
    faint: rgba(0x5b5c62ff),
    button: rgba(0xe9e9eaff),
    on_button: rgba(0x131315ff),
    focus: rgba(0x7c8cf0ff),
    warning: rgba(0xf0845cff),
    good: rgba(0x6fb58aff),
    kcan: rgba(0xdba95cff),
    ptcan: rgba(0x7f9ff5ff),
    fcan: rgba(0x67bf9bff),
    lamps: [rgba(0xfff6dcff), rgba(0xf0a63cff), rgba(0xf0584aff)],
};

static LIGHT: Palette = Palette {
    window: rgba(0xf6f6f6ff),
    panel: rgba(0xffffffff),
    raised: rgba(0xffffffff),
    hover: rgba(0x00000007),
    selected: rgba(0x0000000d),
    line: rgba(0x00000014),
    strong_line: rgba(0x0000002b),
    ink: rgba(0x1a1b1dff),
    text: rgba(0x4b4d52ff),
    quiet: rgba(0x6e7077ff),
    faint: rgba(0xa0a2a8ff),
    button: rgba(0x1f2023ff),
    on_button: rgba(0xffffffff),
    focus: rgba(0x7c8cf0ff),
    warning: rgba(0xc9501fff),
    good: rgba(0x2f8a55ff),
    kcan: rgba(0xc0862aff),
    ptcan: rgba(0x4a70ddff),
    fcan: rgba(0x2f9a70ff),
    lamps: [rgba(0xffd75eff), rgba(0xe08a00ff), rgba(0xd2291bff)],
};

impl Palette {
    /// Each bus keeps one colour throughout the app.
    pub fn bus(&self, bus: Bus) -> Rgba {
        match bus {
            Bus::Kcan => self.kcan,
            Bus::Ptcan => self.ptcan,
            Bus::Fcan => self.fcan,
        }
    }

    pub fn lamp(&self, lamp: Lamp) -> Rgba {
        self.lamps[lamp as usize]
    }

    /// Behind words that were searched for.
    pub fn found(&self) -> Hsla {
        Hsla::from(self.kcan).opacity(0.3)
    }

    /// The same colours for the components to use.
    fn theme(&self, name: &'static str, mode: ThemeMode) -> Rc<ThemeConfig> {
        let css = |colour: Rgba| Some(SharedString::from(css(colour)));
        let clear = || Some(SharedString::from("#00000000"));
        let mut colors = ThemeConfigColors::default();
        colors.background = css(self.panel);
        colors.foreground = css(self.ink);
        colors.border = css(self.line);
        colors.input = css(self.strong_line);
        colors.ring = css(self.focus);
        colors.caret = css(self.ink);
        colors.link = css(self.ink);
        colors.muted = css(self.selected);
        colors.muted_foreground = css(self.quiet);
        colors.accent = css(self.selected);
        colors.accent_foreground = css(self.ink);
        colors.primary = css(self.button);
        colors.primary_foreground = css(self.on_button);
        colors.button = clear();
        colors.button_hover = css(self.hover);
        colors.button_active = css(self.selected);
        colors.button_foreground = css(self.ink);
        colors.secondary = css(self.selected);
        colors.secondary_hover = css(self.strong_line);
        colors.secondary_foreground = css(self.ink);
        colors.popover = css(self.raised);
        colors.popover_foreground = css(self.ink);
        colors.danger = css(self.warning);
        colors.danger_foreground = css(self.on_button);
        colors.warning = css(self.warning);
        colors.warning_foreground = css(self.on_button);
        colors.success = css(self.good);
        colors.success_foreground = css(self.on_button);
        colors.list = clear();
        colors.list_hover = css(self.hover);
        colors.list_active = css(self.selected);
        colors.list_active_border = clear();
        colors.sidebar = css(self.window);
        colors.sidebar_foreground = css(self.text);
        colors.sidebar_border = clear();
        colors.sidebar_accent = css(self.selected);
        colors.sidebar_accent_foreground = css(self.ink);
        colors.table = clear();
        colors.table_head = css(self.panel);
        colors.table_head_foreground = css(self.quiet);
        colors.table_hover = css(self.hover);
        colors.table_active = css(self.selected);
        colors.table_active_border = clear();
        colors.table_row_border = css(self.line);
        colors.scrollbar = clear();
        colors.scrollbar_thumb = css(self.strong_line);
        colors.scrollbar_thumb_hover = css(self.faint);
        colors.title_bar = css(self.window);
        colors.title_bar_border = clear();
        colors.window_border = css(self.line);

        let mut theme = ThemeConfig::default();
        theme.name = name.into();
        theme.mode = mode;
        theme.font_family = Some(FONT.into());
        // Components set their text at 0.875 of this.
        theme.font_size = Some(TEXT.as_f32() / 0.875);
        theme.mono_font_family = Some(MONO.into());
        theme.mono_font_size = Some(MONO_TEXT.as_f32());
        theme.radius = Some(6);
        theme.radius_lg = Some(8);
        theme.shadow = Some(false);
        theme.colors = colors;
        Rc::new(theme)
    }
}

pub trait Look {
    fn palette(&self) -> &'static Palette;
}

impl Look for App {
    fn palette(&self) -> &'static Palette {
        if self.theme().is_dark() {
            &DARK
        } else {
            &LIGHT
        }
    }
}

/// Call once, before the first window.
pub fn init(cx: &mut App) {
    let fonts: [&'static [u8]; 5] = [
        include_bytes!("../fonts/Geist-Regular.ttf"),
        include_bytes!("../fonts/Geist-Italic.ttf"),
        include_bytes!("../fonts/Geist-Medium.ttf"),
        include_bytes!("../fonts/Geist-SemiBold.ttf"),
        include_bytes!("../fonts/JetBrainsMono-Regular.ttf"),
    ];
    cx.text_system()
        .add_fonts(fonts.map(Cow::Borrowed).into())
        .expect("the built-in fonts are sound");
    Theme::update(cx, |theme| {
        theme.light_theme = LIGHT.theme("Light", ThemeMode::Light);
        theme.dark_theme = DARK.theme("Dark", ThemeMode::Dark);
    });
    let mode = cx.theme().mode;
    Theme::change(mode, None, cx);
}

/// An ordinary button. Chain `.primary()` or `.ghost()` for another sort.
pub fn button(id: impl Into<ElementId>) -> Button {
    Button::new(id).small().h(BUTTON)
}

/// A field as tall as the buttons beside it.
pub fn input(state: &Entity<InputState>) -> Input {
    Input::new(state).small().min_h(BUTTON)
}

const fn rgba(hex: u32) -> Rgba {
    let [r, g, b, a] = hex.to_be_bytes();
    Rgba {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: a as f32 / 255.0,
    }
}

fn css(colour: Rgba) -> String {
    let part = |value: f32| (value * 255.0).round() as u8;
    let Rgba { r, g, b, a } = colour;
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        part(r),
        part(g),
        part(b),
        part(a)
    )
}

/// Part of the way from one colour to another.
pub fn between(from: Rgba, to: Rgba, share: f32) -> Hsla {
    let mix = |from: f32, to: f32| from + (to - from) * share;
    Rgba {
        r: mix(from.r, to.r),
        g: mix(from.g, to.g),
        b: mix(from.b, to.b),
        a: mix(from.a, to.a),
    }
    .into()
}
