//! What a button can do, in words. The code calls these actions, and the app calls them functions.

mod editor;

use cancraft_core::action::{Action, Button as PadButton, Sequence};
use cancraft_core::can::Access;
use cancraft_core::catalogue::{CarAction, Confidence};
use cancraft_engine::State;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::v_flex;
use gpui_kit::{App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div};

use crate::inspector::mono;
use crate::look::{Look as _, Palette};

use editor::also;
pub use editor::{Draft, confirm_delete, edit, lines_of, make};

pub fn find(state: &State, key: &str) -> Option<Action> {
    state.button_actions().find(|it| it.key == key)
}

/// The one a button was pointed at, as the pad itself keeps only what to send.
pub fn action(state: &State, button: &PadButton) -> Option<Action> {
    let mut actions = state.button_actions();
    actions.find(|action| action.sequence == button.sequence)
}

/// What a button does, by name if it has one.
pub fn does(state: &State, button: &PadButton) -> String {
    match action(state, button) {
        Some(action) => action.name,
        None => match button.sequence.steps.as_slice() {
            [step] => format!("Sends {}", step.id),
            steps => format!("Sends {} messages", steps.len()),
        },
    }
}

/// Whether pressing it would do nothing, because the module itself may not send that.
pub fn is_held_back(sequence: &Sequence, access: Access) -> bool {
    let mut steps = sequence.steps.iter();
    steps.any(|step| !access.permits(step.id))
}

/// How sure anyone is that a button doing this works on this car.
fn meaning(confidence: Confidence) -> &'static str {
    match confidence {
        Confidence::Reported => "Published for a related car. Not yet tried on this one.",
        Confidence::Likely => "Found on this car. Not yet tried from a button.",
        Confidence::Confirmed => "Works on this car from a button.",
    }
}

/// Where it came from, each on a line of its own.
fn sources(action: &CarAction) -> impl Iterator<Item = String> {
    let evidence = action.evidence.iter();
    evidence.map(|it| it.trim_start_matches("https://").to_owned())
}

/// What an agent would have a button do, for a person to decide on.
pub fn render_proposed(action: &CarAction, cx: &App) -> impl IntoElement + use<> {
    let palette = cx.palette();
    let Action {
        name,
        description,
        sequence,
        ..
    } = &action.action;
    let messages = sequence.steps.iter().map(|step| {
        let wait = Some(step.wait_ms).filter(|ms| *ms > 0);
        let wait = wait.map(|ms| format!(", wait {ms} ms")).unwrap_or_default();
        let line = format!("{} {}{wait}", step.id, step.data);
        mono(cx).text_color(palette.text).child(line)
    });
    let sources = sources(action).map(|it| div().truncate().child(it));
    v_flex()
        .id("proposed")
        .test_support()
        .gap_1()
        .min_w_0()
        .text_color(palette.quiet)
        .child(div().text_color(palette.ink).child(name.clone()))
        .children(Some(description.clone()).filter(|it| !it.is_empty()))
        .children(messages)
        .children(also(sequence))
        .child(meaning(action.confidence))
        .children(sources)
        .child(
            "Saving lets you choose it for a button. Nothing is sent, and no pad changes. The pad \
             will check stability control first.",
        )
}

/// What to know before giving it to a button.
pub fn render_about(state: &State, action: &Action, palette: &Palette) -> impl IntoElement + use<> {
    let about = Some(action.description.clone()).filter(|it| !it.is_empty());
    let known = state.actions.get(&action.key).map(|it| {
        let sources = sources(it).map(|it| div().truncate().child(it));
        v_flex()
            .id("how-sure")
            .test_support()
            .min_w_0()
            .child(meaning(it.confidence))
            .children(sources)
    });
    let checks = action.sequence.blocked_when.map(|_| {
        "The pad checks the car first. It sends nothing when it should not, or when it cannot tell."
    });
    v_flex()
        .gap_2()
        .min_w_0()
        .text_color(palette.quiet)
        .children(about)
        .children(known)
        .children(checks)
}
