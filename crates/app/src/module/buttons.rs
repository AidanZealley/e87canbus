//! The pad as it looks, and what one of its buttons does.
//!
//! Every choice here is a finished change, so it is tried at once like any other setting.

use cancraft_core::action::{Action, Button as PadButton, Style};
use cancraft_core::can::Access;
use cancraft_core::module::{Definition, Kind, Setting, Value};
use cancraft_engine::{Module, State};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _, Toggle, ToggleGroup};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    Anchor, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Rgba,
    SharedString, Styled as _, Window, actions, div, px,
};

use super::ModulePage;
use super::settings::Edit;
use crate::functions::{meaning, sources};
use crate::inspector::{block, saved_as, title};
use crate::look::{Look as _, button};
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
const COLOURS: [(&str, [u8; 3]); 8] = [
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

impl ModulePage {
    /// The button being looked at, which is the first until another is chosen.
    fn chosen_button(&self, setting: &Setting) -> u16 {
        let chosen = self.chosen.filter(|id| setting.ids().any(|it| it == *id));
        chosen.unwrap_or(setting.id)
    }

    fn step(&mut self, setting: &Setting, across: i32, down: i32, cx: &mut Context<Self>) {
        let index = i32::from(self.chosen_button(setting) - setting.id);
        let (columns, count) = (i32::from(ACROSS), i32::from(setting.count));
        let (column, row) = (index % columns + across, index / columns + down);
        let next = row * columns + column;
        // Stops at the edges, as the pad does.
        if (0..columns).contains(&column) && (0..count).contains(&next) {
            self.chosen = Some(setting.id + next as u16);
            cx.notify();
        }
    }

    pub(super) fn render_pad(
        &self,
        setting: &Setting,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let chosen = self.chosen_button(setting);
        let keys: Vec<_> = setting
            .ids()
            .enumerate()
            .map(|(index, id)| {
                let border = match id == chosen {
                    true if self.pad.is_focused(window) => palette.focus,
                    true => palette.quiet,
                    false => palette.line,
                };
                self.render_key(id, index + 1, border, cx)
            })
            .collect();
        let walk = |across, down| {
            let setting = setting.clone();
            move |this: &mut Self, cx: &mut Context<Self>| this.step(&setting, across, down, cx)
        };
        let (up, down, left, right) = (walk(0, -1), walk(0, 1), walk(-1, 0), walk(1, 0));
        div()
            .id("pad")
            .test_support()
            .track_focus(&self.pad)
            .key_context(CONTEXT)
            .on_action(cx.listener(move |this, _: &Up, _, cx| up(this, cx)))
            .on_action(cx.listener(move |this, _: &Down, _, cx| down(this, cx)))
            .on_action(cx.listener(move |this, _: &Left, _, cx| left(this, cx)))
            .on_action(cx.listener(move |this, _: &Right, _, cx| right(this, cx)))
            .grid()
            .grid_cols(ACROSS)
            .gap_2()
            .py_4()
            .children(keys)
    }

    fn render_key(
        &self,
        id: u16,
        number: usize,
        border: Rgba,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let state = self.live.read(cx).state();
        let access = self.access(state);
        let (light, text, colour, held_back) = match self.shown(id, cx) {
            Some(Value::Button(Some(it))) => {
                let held_back = held_back(&it, access).is_some();
                (
                    Some(lit(it.colour)),
                    does(state, &it),
                    palette.ink,
                    held_back,
                )
            }
            Some(_) => (None, "Nothing".into(), palette.faint, false),
            None => (None, "Not read yet".into(), palette.faint, false),
        };
        let unsaved = self.saved_instead(id, cx).is_some();
        let mut label = format!("Button {number}, {text}");
        if held_back {
            label += ", does nothing yet";
        }
        if unsaved {
            label += ", not saved";
        }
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
                                .child(h_flex().gap_2().child(number.to_string()).children(
                                    unsaved.then(|| {
                                        dot(palette.quiet)
                                            .id(SharedString::from(format!(
                                                "unsaved-button-{number}"
                                            )))
                                            .test_support()
                                    }),
                                ))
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
                        ),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.chosen = Some(id);
                    window.focus(&this.pad, cx);
                    cx.notify();
                })),
        )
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
        definition: &Definition,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let mut settings = definition.settings.iter();
        let setting = settings.find(|it| matches!(it.kind, Kind::Button))?;
        let id = self.chosen_button(setting);
        let palette = cx.palette();
        let state = self.live.read(cx).state().clone();
        let now = match self.shown(id, cx)? {
            Value::Button(now) => now,
            _ => return None,
        };
        let disabled = !self.can_change(id, cx);
        let action = now.as_ref().and_then(|it| action(&state, it));
        let about = action
            .as_ref()
            .map(|it| it.description.clone())
            .filter(|it| !it.is_empty());
        let known = action.and_then(|it| state.actions.get(&it.key));
        let known = known.map(|it| {
            let how_sure = div().child(meaning(it.confidence));
            let sources = sources(it).map(|it| div().truncate().child(it));
            v_flex()
                .id("how-sure")
                .test_support()
                .min_w_0()
                .text_color(palette.quiet)
                .child(how_sure)
                .children(sources)
        });
        let held_back = now
            .as_ref()
            .and_then(|it| held_back(it, self.access(&state)));
        let checks = now.as_ref().and_then(|it| it.sequence.blocked_when);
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
            let colours = COLOURS.map(|(name, colour)| {
                let chosen = now.colour == colour;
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
                            .bg(lit(colour))
                            .border_1()
                            .border_color(palette.strong_line)
                            .disabled(disabled)
                            .accessibility_label(name)
                            .tooltip(name)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let change = |now| Some(PadButton { colour, ..now? });
                                this.change_button(id, change, window, cx);
                            })),
                    )
            });
            let styles =
                ToggleGroup::new("button-style")
                    .segmented()
                    .single()
                    .small()
                    .disabled(disabled)
                    .accessibility_label("How it is lit")
                    .children(STYLES.map(|(name, style)| {
                        Toggle::new(name).label(name).checked(now.style == style)
                    }))
                    .on_click(cx.listener(move |this, checked: &Vec<bool>, window, cx| {
                        // Clicking the chosen one again leaves it chosen.
                        let Some(index) = checked.iter().position(|it| *it) else {
                            return cx.notify();
                        };
                        let style = STYLES[index].1;
                        let change = |now| Some(PadButton { style, ..now? });
                        this.change_button(id, change, window, cx);
                    }));
            v_flex()
                .gap_3()
                .child(h_flex().gap_1().flex_wrap().children(colours))
                .child(h_flex().child(styles))
        });

        Some(
            block(palette)
                .gap_2()
                .id("chosen-button")
                .test_support()
                .child(title(format!("Button {}", id - setting.id + 1)))
                .child(h_flex().min_w_0().child(choose))
                .children(saved)
                .children(about.map(|it| div().text_color(palette.quiet).child(it)))
                .children(known)
                .children(checks.map(|_| {
                    div().text_color(palette.quiet).child(
                        "The pad checks the car first. It sends nothing when it should not, or \
                         when it cannot tell.",
                    )
                }))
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

fn lit([r, g, b]: [u8; 3]) -> Rgba {
    let part = |part| f32::from(part) / 255.;
    let (r, g, b) = (part(r), part(g), part(b));
    Rgba { r, g, b, a: 1. }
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
