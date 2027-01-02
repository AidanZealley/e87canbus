//! The pad as it looks, and what one of its buttons does.
//!
//! Every choice here is a finished change, so it is tried at once like any other setting.

use cancraft_core::action::{Action, Button as PadButton, Style};
use cancraft_core::can::Access;
use cancraft_core::module::{Kind, Setting, Value};
use cancraft_engine::{Module, State};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, StyledExt as _, h_flex};
use gpui_kit::{
    Anchor, App, Context, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, Window, div,
};

use super::settings::Edit;
use super::{ModulePage, definition};
use crate::functions::render_about;
use crate::inspector::{block, saved_as, title};
use crate::look::{Look as _, button};
use crate::pad::{self, COLOURS, Does, Key, Light, Pad};

impl Pad for ModulePage {
    fn chosen(&self, cx: &App) -> (u16, u16) {
        let setting = self.buttons(cx);
        (setting.map_or(0, |it| it.count), self.chosen)
    }

    fn choose(&mut self, number: u16, cx: &mut Context<Self>) {
        self.chosen = number;
        cx.notify();
    }

    fn pad_focus(&self) -> &FocusHandle {
        &self.pad
    }
}

impl ModulePage {
    /// The setting that holds what each button does, when it has any.
    fn buttons<'a>(&self, cx: &'a App) -> Option<&'a Setting> {
        let definition = definition(self.live.read(cx).state(), &self.address)?;
        let mut settings = definition.settings.iter();
        settings.find(|it| matches!(it.kind, Kind::Button))
    }

    pub(super) fn render_pad(
        &self,
        setting: &Setting,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let keys: Vec<_> = setting.ids().map(|id| self.key(id, cx)).collect();
        div().py_4().child(pad::render(self, keys, window, cx))
    }

    fn key(&self, id: u16, cx: &Context<Self>) -> Key {
        let state = self.live.read(cx).state();
        let access = self.access(state);
        let (does, held_back) = match self.shown(id, cx) {
            Some(Value::Button(Some(it))) => (
                Does::Something {
                    name: does(state, &it),
                    colour: it.colour,
                },
                held_back(&it, access).is_some(),
            ),
            Some(_) => (Does::Nothing, false),
            None => (Does::Unknown("Not read yet"), false),
        };
        Key {
            does,
            unsaved: self.saved_instead(id, cx).is_some(),
            held_back,
        }
    }

    /// What the module itself may send.
    fn access(&self, state: &State) -> Access {
        let module = state.modules.get(&self.address);
        let announced = module.and_then(Module::announcement);
        announced.map_or(Access::Listen, |it| it.access)
    }

    /// Changes part of a button, or gives it something to do for the first time.
    fn change_button(
        &mut self,
        id: u16,
        change: impl FnOnce(Option<PadButton>) -> Option<PadButton>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Value::Button(now)) = self.shown(id, cx) else {
            return;
        };
        self.finish(id, Some(Value::Button(change(now))), window, cx);
    }

    /// Beside the pad, for the button that was chosen.
    pub(super) fn render_chosen_button(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let id = self.buttons(cx)?.id + self.chosen - 1;
        let palette = cx.palette();
        let state = self.live.read(cx).state().clone();
        let now = match self.shown(id, cx)? {
            Value::Button(now) => now,
            _ => return None,
        };
        let disabled = !self.can_change(id, cx);
        let action = now.as_ref().and_then(|it| action(&state, it));
        let held_back = now
            .as_ref()
            .and_then(|it| held_back(it, self.access(&state)));
        let saved = self.saved_instead(id, cx).map(|saved| {
            let text = match (&saved, &now) {
                (Value::Button(Some(saved)), Some(now)) if saved.sequence == now.sequence => {
                    "the same, lit another way".into()
                }
                (Value::Button(Some(saved)), _) => does(&state, saved),
                _ => "nothing".into(),
            };
            saved_as(text, palette).id("saved-button").test_support()
        });
        let refused = match self.edits.get(&id) {
            Some(Edit::Refused(why)) => Some(why.clone()),
            _ => None,
        };
        let what = now
            .as_ref()
            .map_or_else(|| "Nothing".into(), |it| does(&state, it));

        let page = cx.entity().downgrade();
        let actions: Vec<_> = state.button_actions().collect();
        let doing = now.clone();
        let choose = button("button-action")
            .label(what)
            .dropdown_caret(true)
            .disabled(disabled)
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let item = |name: &str, checked: bool, action: Option<Action>| {
                    let page = page.clone();
                    PopupMenuItem::new(name.to_owned())
                        .checked(checked)
                        .on_click(move |_, window, cx| {
                            let action = action.clone();
                            let _ = page.update(cx, |this, cx| {
                                this.change_button(id, |now| pointed(now, action), window, cx);
                            });
                        })
                };
                let menu = menu
                    .item(item("Nothing", doing.is_none(), None))
                    .item(PopupMenuItem::separator());
                actions.iter().fold(menu, |menu, action| {
                    let same = doing.as_ref().map(|it| &it.sequence) == Some(&action.sequence);
                    menu.item(item(&action.name, same, Some(action.clone())))
                })
            });

        let light = now.map(|now| {
            let change = move |this: &mut Self,
                               (colour, style): Light,
                               window: &mut Window,
                               cx: &mut Context<Self>| {
                let lit = |now: Option<PadButton>| {
                    Some(PadButton {
                        colour,
                        style,
                        ..now?
                    })
                };
                this.change_button(id, lit, window, cx);
            };
            pad::render_light((now.colour, now.style), disabled, change, cx)
        });

        Some(
            block(palette)
                .gap_2()
                .id("chosen-button")
                .test_support()
                .child(title(format!("Button {}", self.chosen)))
                .child(h_flex().min_w_0().child(choose))
                .children(saved)
                .children(action.map(|it| render_about(&state, &it, palette)))
                .children(
                    [held_back, refused]
                        .into_iter()
                        .flatten()
                        .map(|why| div().text_color(palette.warning).font_medium().child(why)),
                )
                .children(light),
        )
    }
}

/// The button pointed at an action. How it is lit stays the same.
fn pointed(now: Option<PadButton>, action: Option<Action>) -> Option<PadButton> {
    let sequence = action?.sequence;
    let (colour, style) = now.map_or((COLOURS[0].1, Style::Solid), |it| (it.colour, it.style));
    Some(PadButton {
        colour,
        style,
        sequence,
    })
}

/// The action it was pointed at, as the pad itself keeps only what to send.
fn action(state: &State, button: &PadButton) -> Option<Action> {
    let mut actions = state.button_actions();
    actions.find(|action| action.sequence == button.sequence)
}

fn does(state: &State, button: &PadButton) -> String {
    match action(state, button) {
        Some(action) => action.name,
        None => match button.sequence.steps.as_slice() {
            [step] => format!("Sends {}", step.id),
            steps => format!("Sends {} messages", steps.len()),
        },
    }
}

/// Why pressing it would do nothing.
fn held_back(button: &PadButton, access: Access) -> Option<String> {
    let mut steps = button.sequence.steps.iter();
    if steps.all(|step| access.permits(step.id)) {
        return None;
    }
    Some(
        match access {
            Access::Listen => "This does nothing while the module only listens.",
            Access::Modules | Access::Car => {
                "This does nothing until the module may command the car. You choose that below."
            }
        }
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use cancraft_core::catalogue::Actions;
    use cancraft_core::module::Definition;

    use super::*;

    fn actions() -> Vec<Action> {
        let file = include_str!("../../../../car/actions.toml");
        let steering = include_str!("../../../../modules/steering.toml");
        let state = State {
            actions: Actions::parse(file).unwrap(),
            definitions: vec![Definition::parse(steering).unwrap()],
            ..State::default()
        };
        state.button_actions().collect()
    }

    #[test]
    fn pointing_a_button_elsewhere_keeps_its_light() {
        let actions = actions();
        let first = pointed(None, Some(actions[0].clone())).unwrap();
        let blue = PadButton {
            colour: [0, 0, 255],
            style: Style::Blink,
            ..first
        };
        let next = pointed(Some(blue), Some(actions[1].clone())).unwrap();
        assert_eq!((next.colour, next.style), ([0, 0, 255], Style::Blink));
        // With everything that keeps it safe, such as when it must do nothing.
        assert_eq!(next.sequence, actions[1].sequence);
        assert_eq!(pointed(Some(next), None), None);
    }

    #[test]
    fn a_button_says_when_it_would_do_nothing() {
        let actions = actions();
        let find = |key: &str| actions.iter().find(|it| it.key == key).cloned();
        let car = pointed(None, find("dsc-off")).unwrap();
        let module = pointed(None, find("steering.curve-1")).unwrap();
        assert!(held_back(&car, Access::Modules).is_some());
        assert!(held_back(&car, Access::Car).is_none());
        assert!(held_back(&module, Access::Modules).is_none());
        assert!(held_back(&module, Access::Listen).is_some());
    }
}
