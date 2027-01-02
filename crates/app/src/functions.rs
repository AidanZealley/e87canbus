//! What a button can do, in words. The code calls these actions, and the app calls them functions.

use cancraft_core::action::Action;
use cancraft_core::catalogue::{CarAction, Confidence};
use cancraft_engine::State;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::v_flex;
use gpui_kit::{InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div};

use crate::look::Palette;

pub fn find(state: &State, key: &str) -> Option<Action> {
    state.button_actions().find(|it| it.key == key)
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
