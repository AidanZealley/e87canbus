//! Pieces that pages share, most of them for the panel beside one, which looks closely at one thing.

use cancraft_core::can::Payload;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    App, Div, InteractiveElement as _, IntoElement, ParentElement, SharedString, Styled as _, div,
};

use crate::look::{self, Palette};
use crate::shell::dot;

/// What is being looked at.
pub fn title(name: impl IntoElement) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_size(look::TITLE)
        .font_semibold()
        .child(name)
}

pub fn block(palette: &Palette) -> Div {
    v_flex()
        .flex_none()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(palette.line)
}

pub fn section(title: &'static str, palette: &Palette) -> Div {
    block(palette).gap_2().child(
        div()
            .text_xs()
            .font_medium()
            .text_color(palette.quiet)
            .child(title),
    )
}

/// A named value. Add the value as a child.
pub fn fact(name: &'static str, palette: &Palette) -> Div {
    h_flex().gap_2().child(
        div()
            .flex_none()
            .w_20()
            .text_color(palette.quiet)
            .child(name),
    )
}

/// What a restart would bring back, where that is not what is in use.
pub fn saved_as(value: String, palette: &Palette) -> Div {
    h_flex()
        .gap_2()
        .text_color(palette.quiet)
        .child(dot(palette.quiet))
        .child(div().min_w_0().child(format!("Saved: {value}")))
}

/// A line across the top of a page about something to know first. Add a button as a child.
pub fn notice(
    id: &'static str,
    text: String,
    palette: &Palette,
) -> impl IntoElement + ParentElement + use<> {
    h_flex()
        .id(id)
        .test_support()
        .flex_none()
        .gap_3()
        .px_4()
        .py_2()
        .border_b_1()
        .border_color(palette.line)
        .child(dot(palette.warning))
        .child(div().flex_1().min_w_0().child(text))
}

pub fn mono(cx: &App) -> Div {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(look::MONO_TEXT)
}

pub fn spaced(data: &Payload) -> SharedString {
    let bytes = data.as_slice().iter().map(|byte| format!("{byte:02X}"));
    bytes.collect::<Vec<_>>().join(" ").into()
}
