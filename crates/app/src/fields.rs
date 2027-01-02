//! Parts of the forms for writing down what is known.

use cancraft_core::catalogue::Confidence;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Toggle, ToggleGroup};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::{AppContext as _, Context, Entity, SharedString, Window};

const LEVELS: [Confidence; 3] = [
    Confidence::Reported,
    Confidence::Likely,
    Confidence::Confirmed,
];

pub fn label(confidence: Confidence) -> &'static str {
    match confidence {
        Confidence::Reported => "Reported",
        Confidence::Likely => "Likely",
        Confidence::Confirmed => "Confirmed",
    }
}

/// A choice of how sure we are. What each level means depends on what it is about.
pub fn how_sure<T: 'static>(
    now: Confidence,
    choose: impl Fn(&mut T, Confidence) + 'static,
    cx: &mut Context<T>,
) -> ToggleGroup {
    ToggleGroup::new("confidence")
        .segmented()
        .single()
        .small()
        .accessibility_label("How sure")
        .children(LEVELS.map(|level| {
            Toggle::new(SharedString::from(label(level)))
                .label(label(level))
                .checked(level == now)
        }))
        .on_click(cx.listener(move |this, checked: &Vec<bool>, _, cx| {
            // Clicking the chosen one again leaves it chosen.
            if let Some(index) = checked.iter().position(|it| *it) {
                choose(this, LEVELS[index]);
            }
            cx.notify();
        }))
}

/// Whoever owns it is drawn again at every keystroke, so that mistakes show at once.
pub fn one_line<T: 'static>(
    text: &str,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<InputState> {
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(text.to_owned())
    });
    cx.subscribe(&input, |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    })
    .detach();
    input
}

pub fn lines<T: 'static>(
    text: &str,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<TextareaState> {
    let input = cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(1, 6)
            .placeholder(placeholder)
            .default_value(text.to_owned())
    });
    cx.subscribe(&input, |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    })
    .detach();
    input
}
