//! Writing down something a button can do, or correcting it.

use cancraft_core::action::{
    Action, MAX_STEPS, Rule, Sequence, Step, Trigger, WHILE_STABILITY_CONTROL_WORKS,
};
use cancraft_core::can::CanId;
use cancraft_core::catalogue::{CarAction, Confidence};
use cancraft_engine::Command;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::form::{field, v_form};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div, rems,
};

use super::meaning;
use crate::fields::{how_sure, lines, one_line};
use crate::live::{Live, sentence};
use crate::look::Look as _;

/// Where a new one begins.
pub struct Draft {
    pub name: String,
    pub description: String,
    pub confidence: Confidence,
    pub evidence: Vec<String>,
    /// One on each line, as [`lines_of`] writes them.
    pub steps: String,
    /// What to know about the messages: where they were copied from, or why they were not.
    pub about: Option<String>,
}

impl Draft {
    pub fn new() -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            confidence: Confidence::Reported,
            evidence: Vec::new(),
            steps: String::new(),
            about: None,
        }
    }
}

/// A draft of one function. What buttons can do only changes when this is saved.
pub struct Editor {
    live: Entity<Live>,
    /// What is being corrected. Whatever has no field here stays as it is.
    original: Option<CarAction>,
    name: Entity<InputState>,
    description: Entity<TextareaState>,
    steps: Entity<TextareaState>,
    about: Option<String>,
    /// Whether the pad is to check stability control first, where that is not already a must.
    checks: bool,
    confidence: Confidence,
    /// One on each line.
    evidence: Entity<TextareaState>,
}

/// Opens the form for something new.
pub fn make(live: Entity<Live>, draft: Draft, window: &mut Window, cx: &mut App) {
    open("New function", live, None, draft, window, cx);
}

/// Opens the form on one that exists.
pub fn edit(live: Entity<Live>, action: CarAction, window: &mut Window, cx: &mut App) {
    let draft = Draft {
        name: action.action.name.clone(),
        description: action.action.description.clone(),
        confidence: action.confidence,
        evidence: action.evidence.clone(),
        steps: lines_of(&action.action.sequence.steps),
        about: None,
    };
    open("Edit function", live, Some(action), draft, window, cx);
}

/// Forgets one, unless a profile still uses it.
pub fn confirm_delete(live: Entity<Live>, action: CarAction, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let (live, key) = (live.clone(), action.key().to_owned());
        dialog
            .title(format!("Delete {}?", action.action.name))
            .description("A pad that already has it keeps it.")
            .confirm()
            .ok_text("Delete")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, window, cx| {
                let key = key.clone();
                live.update(cx, |live, cx| {
                    live.attempt(Command::RemoveAction { key }, window, cx);
                });
                true
            })
    });
}

fn open(
    title: &'static str,
    live: Entity<Live>,
    original: Option<CarAction>,
    draft: Draft,
    window: &mut Window,
    cx: &mut App,
) {
    let editor = cx.new(|cx| Editor::new(live, original, draft, window, cx));
    window.open_dialog(cx, move |dialog, window, cx| {
        let ready = editor.read(cx).action(cx).is_ok();
        let saved = editor.clone();
        dialog
            .w(rems(32.).to_pixels(window.rem_size()))
            .title(title)
            .child(editor.clone())
            .on_ok(move |_, window, cx| {
                saved.update(cx, |editor, cx| editor.save(window, cx));
                // It closes once it is saved.
                false
            })
            .footer(
                DialogFooter::new()
                    .gap_2()
                    .child(
                        DialogClose::new().child(Button::new("cancel").outline().label("Cancel")),
                    )
                    .child(
                        DialogAction::new().child(
                            Button::new("save-function")
                                .primary()
                                .disabled(!ready)
                                .label("Save"),
                        ),
                    ),
            )
    });
}

impl Editor {
    fn new(
        live: Entity<Live>,
        original: Option<CarAction>,
        draft: Draft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let checks = original
            .as_ref()
            .is_none_or(|it| it.action.sequence.blocked_when == Some(CHECK));
        let name = one_line(&draft.name, "What the button does", window, cx);
        name.update(cx, |name, cx| name.focus(window, cx));
        Self {
            live,
            original,
            name,
            description: lines(&draft.description, "", window, cx),
            steps: lines(&draft.steps, "0x316 FDFF 100", window, cx),
            about: draft.about,
            checks,
            confidence: draft.confidence,
            evidence: lines(
                &draft.evidence.join("\n"),
                "Links and investigations, one on each line",
                window,
                cx,
            ),
        }
    }

    /// What is written so far, or what is wrong with it.
    fn action(&self, cx: &App) -> Result<CarAction, String> {
        let name = self.name.read(cx).value().trim().to_owned();
        let steps = steps(&self.steps.read(cx).value())?;
        let before = self.original.as_ref().map(|it| &it.action);
        let sequence = Sequence {
            steps,
            ..before.map_or_else(pressed_once, |it| it.sequence.clone())
        };
        let checks = self.checks || sequence.may_weaken_stability_control();
        let other = sequence.blocked_when.filter(|rule| *rule != CHECK);
        let evidence = self.evidence.read(cx).value();
        let evidence = evidence.lines().map(str::trim).filter(|it| !it.is_empty());
        let action = CarAction {
            confidence: self.confidence,
            evidence: evidence.map(str::to_owned).collect(),
            action: Action {
                key: match before {
                    Some(before) => before.key.clone(),
                    None => self.live.read(cx).state().actions.free_key(&name),
                },
                name,
                description: self.description.read(cx).value().trim().to_owned(),
                sequence: Sequence {
                    blocked_when: if checks { Some(CHECK) } else { other },
                    ..sequence
                },
            },
        };
        action.validate().map_err(|error| error.to_string())?;
        Ok(action)
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(action) = self.action(cx) else {
            return;
        };
        let task = self.live.read(cx).run(Command::SaveAction { action }, cx);
        cx.spawn_in(window, async move |_, cx| {
            let result = task.await;
            let _ = cx.update(|window, cx| match result {
                Ok(_) => window.close_dialog(cx),
                Err(error) => {
                    let text = format!("Not saved. {}", sentence(&error));
                    window.push_notification(Notification::error(text), cx);
                }
            });
        })
        .detach();
    }
}

const CHECK: Rule = WHILE_STABILITY_CONTROL_WORKS;

fn pressed_once() -> Sequence {
    Sequence {
        trigger: Trigger::Press,
        repeat: 1,
        steps: Vec::new(),
        blocked_when: None,
        lit_when: None,
    }
}

/// Each message as it is typed: its ID, its data and how long to wait after it.
pub fn lines_of(steps: &[Step]) -> String {
    let line = |step: &Step| format!("{} {} {}", step.id, step.data, step.wait_ms);
    steps.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// Reads what [`lines_of`] writes. The wait can be left out.
fn steps(text: &str) -> Result<Vec<Step>, String> {
    let written = text.lines().filter(|line| !line.trim().is_empty());
    let steps = written.map(|line| {
        let mut words = line.split_whitespace();
        let (Some(id), Some(data), wait, None) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            return Err(format!("{line:?} needs an ID, its data and a wait"));
        };
        let wait = wait.map(|it| it.parse().map_err(|_| format!("{it:?} is not a wait")));
        Ok(Step {
            id: id.parse::<CanId>().map_err(|error| error.to_string())?,
            data: data
                .parse()
                .map_err(|error: cancraft_core::can::CanError| error.to_string())?,
            wait_ms: wait.transpose()?.unwrap_or(0),
        })
    });
    steps.collect()
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let written = steps(&self.steps.read(cx).value());
        let must_check = written
            .iter()
            .flatten()
            .any(Step::may_weaken_stability_control);
        let wrong = match &written {
            Ok(steps) if steps.len() > MAX_STEPS => {
                Some(format!("A button sends at most {MAX_STEPS} messages"))
            }
            // Nothing is wrong with what has not been written yet.
            Ok(_) => None,
            Err(wrong) => Some(wrong.clone()),
        };
        let why = if must_check {
            "This could turn stability control off, so the pad always checks. It sends nothing \
             while stability control is intervening, or when it cannot tell."
        } else {
            "It then sends nothing while stability control is intervening, or when it cannot tell. \
             Leave this on unless you are sure what these messages do."
        };
        let others = self.original.as_ref().map(|it| &it.action.sequence);
        let others = others.and_then(also);
        v_flex().id("function-editor").test_support().child(
            v_form()
                .child(field().label("Name").child(Input::new(&self.name)))
                .child(
                    field()
                        .label("What to know")
                        .child(Textarea::new(&self.description)),
                )
                .child(
                    field()
                        .label("Sends on K-CAN")
                        .description(
                            "One message on each line: its ID, its data, and how many \
                                 milliseconds to wait after it.",
                        )
                        .when_some(wrong, |field, wrong| field.error(wrong))
                        .child(
                            v_flex()
                                .gap_2()
                                .children(self.about.clone().map(|about| {
                                    div()
                                        .id("copied")
                                        .test_support()
                                        .text_sm()
                                        .text_color(palette.quiet)
                                        .child(about)
                                }))
                                .child(
                                    Textarea::new(&self.steps)
                                        .font_family(cx.theme().mono_font_family.clone()),
                                )
                                .children(
                                    others.map(|it| {
                                        div().text_sm().text_color(palette.quiet).child(it)
                                    }),
                                ),
                        ),
                )
                .child(
                    field().description(why).child(
                        Checkbox::new("check-stability")
                            .label("Check stability control first")
                            .checked(self.checks || must_check)
                            .disabled(must_check)
                            .on_click(cx.listener(|this, checks: &bool, _, cx| {
                                this.checks = *checks;
                                cx.notify();
                            })),
                    ),
                )
                .child(
                    field()
                        .label("How sure")
                        .description(meaning(self.confidence))
                        .child(how_sure(
                            self.confidence,
                            |this: &mut Self, level| this.confidence = level,
                            cx,
                        )),
                )
                .child(
                    field()
                        .label("Where it came from")
                        .child(Textarea::new(&self.evidence)),
                ),
        )
    }
}

/// How it is sent, where that is not just once for each press.
pub fn also(sequence: &Sequence) -> Option<String> {
    match (sequence.trigger, sequence.repeat) {
        (Trigger::WhileHeld, _) => Some("Sent again and again while the button is held.".into()),
        (Trigger::Press, 1) => None,
        (Trigger::Press, times) => Some(format!("Sent {times} times for each press.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_written_as_they_are_read() {
        let text = "0x316 FDFF 100\n0x316 FCFF 0";
        assert_eq!(lines_of(&steps(text).unwrap()), text);
        assert_eq!(steps("\n 316 fdff\n").unwrap()[0].wait_ms, 0);
        for wrong in ["0x316", "0x316 FDF", "0x316 FDFF soon", "0x316 FD FF 100"] {
            assert!(steps(wrong).is_err(), "{wrong}");
        }
    }
}
