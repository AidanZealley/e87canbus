//! The button pad as it looks, whether that is a real one or a profile for one.

use cancraft_core::action::Style;
use cancraft_core::module::{Definition, Kind, Setting};
use cancraft_engine::State;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _, Toggle, ToggleGroup};
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Rgba, SharedString, Styled as _, Window, actions, div, px,
};

use crate::look::{Look as _, Palette};
use crate::shell::dot;
use crate::shortcut;

actions!(buttons, [Up, Down, Left, Right]);

const CONTEXT: &str = "Buttons";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        shortcut("up", Up, Some(CONTEXT), cx),
        shortcut("down", Down, Some(CONTEXT), cx),
        shortcut("left", Left, Some(CONTEXT), cx),
        shortcut("right", Right, Some(CONTEXT), cx),
    ]);
}

/// The pad is four by four, with button 1 in the top left.
const ACROSS: u16 = 4;

/// Colours the lights make well, which are not the app's own.
pub const COLOURS: [(&str, [u8; 3]); 8] = [
    ("White", [255, 255, 255]),
    ("Red", [255, 0, 0]),
    ("Orange", [255, 80, 0]),
    ("Yellow", [255, 180, 0]),
    ("Green", [0, 255, 0]),
    ("Cyan", [0, 200, 255]),
    ("Blue", [0, 0, 255]),
    ("Purple", [160, 0, 255]),
];

const STYLES: [(&str, Style); 3] = [
    ("Steady", Style::Solid),
    ("Blink", Style::Blink),
    ("Breathe", Style::Breathe),
];

/// How many buttons a pad has.
pub fn count(state: &State) -> u16 {
    let pad = state.definitions.iter().find_map(buttons);
    pad.map_or(0, |it| it.count)
}

/// The setting that holds what each button does, when a module has any.
pub fn buttons(definition: &Definition) -> Option<&Setting> {
    let mut settings = definition.settings.iter();
    settings.find(|it| matches!(it.kind, Kind::Button))
}

/// Where a page's pad has got to. Each page with one gives it these.
pub trait Pad: Sized + 'static {
    /// How many buttons it has, and the one being looked at. Both count from 1.
    fn chosen(&self, cx: &App) -> (u16, u16);
    fn choose(&mut self, number: u16, cx: &mut Context<Self>);
    /// The pad is one stop for the Tab key, and the arrows go round it.
    fn pad_focus(&self) -> &FocusHandle;
}

/// What is drawn on one button.
pub struct Key {
    pub does: Does,
    /// A restart would bring back something else.
    pub unsaved: bool,
    /// What a pad has here instead, in words.
    pub on_pad: Option<String>,
    /// Nothing happens when it is pressed.
    pub held_back: bool,
}

pub enum Does {
    Something { name: String, colour: [u8; 3] },
    Nothing,
    Unknown(&'static str),
}

/// The whole pad, starting from button 1.
pub fn render<T: Pad>(
    page: &T,
    keys: Vec<Key>,
    window: &Window,
    cx: &mut Context<T>,
) -> impl IntoElement + use<T> {
    let palette = cx.palette();
    let (_, chosen) = page.chosen(cx);
    let focused = page.pad_focus().is_focused(window);
    let keys: Vec<_> = (1..)
        .zip(keys)
        .map(|(number, key)| {
            let border = match number == chosen {
                true if focused => palette.focus,
                true => palette.quiet,
                false => palette.line,
            };
            render_key(number, key, border, cx)
        })
        .collect();
    div()
        .id("pad")
        .test_support()
        .track_focus(page.pad_focus())
        .key_context(CONTEXT)
        .on_action(cx.listener(|this, _: &Up, _, cx| step(this, 0, -1, cx)))
        .on_action(cx.listener(|this, _: &Down, _, cx| step(this, 0, 1, cx)))
        .on_action(cx.listener(|this, _: &Left, _, cx| step(this, -1, 0, cx)))
        .on_action(cx.listener(|this, _: &Right, _, cx| step(this, 1, 0, cx)))
        .grid()
        .grid_cols(ACROSS)
        .gap_2()
        .children(keys)
}

/// Stops at the edges, as the pad does.
fn step<T: Pad>(page: &mut T, across: i32, down: i32, cx: &mut Context<T>) {
    let (count, chosen) = page.chosen(cx);
    let (columns, count, index) = (i32::from(ACROSS), i32::from(count), i32::from(chosen) - 1);
    let (column, row) = (index % columns + across, index / columns + down);
    let next = row * columns + column;
    if (0..columns).contains(&column) && (0..count).contains(&next) {
        page.choose(next as u16 + 1, cx);
    }
}

fn render_key<T: Pad>(
    number: u16,
    key: Key,
    border: Rgba,
    cx: &mut Context<T>,
) -> impl IntoElement + use<T> {
    let palette = cx.palette();
    let Key {
        does,
        unsaved,
        on_pad,
        held_back,
    } = key;
    let (light, text, colour) = match does {
        Does::Something { name, colour } => (Some(lit(colour)), name, palette.ink),
        Does::Nothing => (None, "Nothing".into(), palette.faint),
        Does::Unknown(why) => (None, why.into(), palette.faint),
    };
    let mut label = format!("Button {number}, {text}");
    if held_back {
        label += ", does nothing yet";
    }
    if unsaved {
        label += ", not saved";
    }
    if let Some(now) = &on_pad {
        label += &format!(", and the pad has: {now}");
    }
    let mark = unsaved.then(|| {
        let id = format!("unsaved-button-{number}");
        dot(palette.quiet).id(SharedString::from(id)).test_support()
    });
    div().rounded(px(8.)).border_1().border_color(border).child(
        Button::new(SharedString::from(format!("button-{number}")))
            .ghost()
            .w_full()
            .h(px(84.))
            .p_2p5()
            .tab_stop(false)
            .accessibility_label(label)
            .child(
                v_flex()
                    .size_full()
                    .min_w_0()
                    .justify_between()
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .text_color(palette.quiet)
                            .child(h_flex().gap_2().child(number.to_string()).children(mark))
                            .child(
                                div()
                                    .w(px(20.))
                                    .h(px(5.))
                                    .rounded_full()
                                    .bg(light.unwrap_or(palette.selected))
                                    .border_1()
                                    .border_color(palette.line),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_left()
                                            .truncate()
                                            .text_color(colour)
                                            .child(text),
                                    )
                                    .children(held_back.then(|| {
                                        dot(palette.warning)
                                            .id(SharedString::from(format!("held-back-{number}")))
                                            .test_support()
                                    })),
                            )
                            .children(on_pad.map(|now| {
                                div()
                                    .id(SharedString::from(format!("differs-{number}")))
                                    .test_support()
                                    .w_full()
                                    .text_left()
                                    .truncate()
                                    .text_xs()
                                    .text_color(palette.quiet)
                                    .child(format!("Now: {now}"))
                            })),
                    ),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.choose(number, cx);
                let focus = this.pad_focus().clone();
                window.focus(&focus, cx);
            })),
    )
}

/// A button's colour and how it shows it.
pub type Light = ([u8; 3], Style);

/// How a button is lit.
pub fn render_light<T: 'static>(
    (colour, style): Light,
    disabled: bool,
    change: impl Fn(&mut T, Light, &mut Window, &mut Context<T>) + Copy + 'static,
    cx: &mut Context<T>,
) -> AnyElement {
    let palette: &Palette = cx.palette();
    let colours = COLOURS.map(|(name, other)| {
        let chosen = colour == other;
        div()
            .p_0p5()
            .rounded_full()
            .border_1()
            .border_color(if chosen { palette.ink } else { palette.panel })
            .child(
                Button::new(name)
                    .ghost()
                    .size(px(18.))
                    .p_0()
                    .rounded_full()
                    .bg(lit(other))
                    .border_1()
                    .border_color(palette.strong_line)
                    .disabled(disabled)
                    .accessibility_label(name)
                    .tooltip(name)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        change(this, (other, style), window, cx);
                    })),
            )
    });
    let styles = ToggleGroup::new("button-style")
        .segmented()
        .single()
        .small()
        .disabled(disabled)
        .accessibility_label("How it is lit")
        .children(STYLES.map(|(name, other)| Toggle::new(name).label(name).checked(style == other)))
        .on_click(cx.listener(move |this, checked: &Vec<bool>, window, cx| {
            // Clicking the chosen one again leaves it chosen.
            match checked.iter().position(|it| *it) {
                Some(index) => change(this, (colour, STYLES[index].1), window, cx),
                None => cx.notify(),
            }
        }));
    v_flex()
        .gap_3()
        .child(h_flex().gap_1().flex_wrap().children(colours))
        .child(h_flex().child(styles))
        .into_any_element()
}

fn lit([r, g, b]: [u8; 3]) -> Rgba {
    let part = |part| f32::from(part) / 255.;
    let (r, g, b) = (part(r), part(g), part(b));
    Rgba { r, g, b, a: 1. }
}
