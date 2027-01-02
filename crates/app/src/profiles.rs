//! Named layouts of the button pad, made with nothing plugged in.
//!
//! The engine owns the profiles and saves every change as it is made. All this page knows by itself
//! is which profile and which button are being looked at.

mod fitting;
mod inspector;

use std::rc::Rc;

use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::profile::{Placed, Profile};
use cancraft_engine::{CarKind, Command, State};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{
    Button, ButtonVariant, ButtonVariants as _, Toggle, ToggleGroup,
};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::form::{field, v_form};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    Anchor, App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, rems,
};

pub use fitting::OpenModule;
use fitting::{Comparing, Side};

use crate::functions::find;
use crate::inspector::notice;
use crate::live::{Live, sentence};
use crate::look::{self, Look as _, button};
use crate::pad::{self, Does, Key, Pad};

pub struct ProfilesPage {
    live: Entity<Live>,
    /// The name of the one being looked at, which is the first until another is chosen.
    shown: Option<String>,
    /// The button being looked at, from 1.
    chosen: u16,
    pad: FocusHandle,
    /// The pad to compare with, once a person has chosen between several.
    beside: Option<ModuleAddress>,
    /// Whether a profile is on its way to a pad.
    putting: bool,
    _live_changed: Subscription,
}

impl ProfilesPage {
    pub fn new(live: Entity<Live>, cx: &mut Context<Self>) -> Self {
        Self {
            _live_changed: cx.observe(&live, |_, _, cx| cx.notify()),
            live,
            shown: None,
            chosen: 1,
            pad: cx.focus_handle().tab_stop(true),
            beside: None,
            putting: false,
        }
    }

    pub fn show(&mut self, name: String, cx: &mut Context<Self>) {
        self.shown = Some(name);
        cx.notify();
    }

    fn profile<'a>(&self, state: &'a State) -> Option<&'a Profile> {
        let shown = self.shown.as_ref();
        let shown = shown.and_then(|name| state.profiles.get(name));
        shown.or(state.profiles.profiles.first())
    }

    /// Changes part of the chosen button, or gives it something to do for the first time.
    fn change_button(
        &self,
        change: impl FnOnce(Option<Placed>) -> Option<Placed>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.live.read(cx).state();
        let Some(profile) = self.profile(state) else {
            return;
        };
        let (profile, number) = (profile.name.clone(), self.chosen);
        let now = state
            .profiles
            .get(&profile)
            .and_then(|it| it.button(number));
        let command = match change(now.cloned()) {
            Some(button) => Command::SetProfileButton { profile, button },
            None => Command::ClearProfileButton { profile, number },
        };
        self.live
            .update(cx, |live, cx| live.attempt(command, window, cx));
    }

    /// Looks at this profile once the command has made it what it is.
    fn run_and_show(
        &self,
        command: Command,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = self.live.read(cx).run(command, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(_) => this.show(name, cx),
                Err(error) => {
                    window.push_notification(Notification::error(sentence(&error)), cx);
                }
            });
        })
        .detach();
    }

    fn create(&self, window: &mut Window, cx: &mut Context<Self>) {
        let make = |this: &mut Self, name: String, window: &mut Window, cx: &mut Context<Self>| {
            let profile = Profile {
                name: name.clone(),
                buttons: Vec::new(),
            };
            this.run_and_show(Command::AddProfile { profile }, name, window, cx);
        };
        self.ask_name("New profile", String::new(), "Create", make, window, cx);
    }

    fn rename(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.profile(self.live.read(cx).state()) else {
            return;
        };
        let from = profile.name.clone();
        let start = from.clone();
        let rename =
            move |this: &mut Self, to: String, window: &mut Window, cx: &mut Context<_>| {
                let (from, name) = (from.clone(), to.clone());
                this.run_and_show(Command::RenameProfile { from, to }, name, window, cx);
            };
        self.ask_name("Rename profile", start, "Rename", rename, window, cx);
    }

    fn duplicate(&self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.live.read(cx).state();
        let Some(profile) = self.profile(state) else {
            return;
        };
        let name = state.profiles.free_name(&profile.name);
        let profile = Profile {
            name: name.clone(),
            ..profile.clone()
        };
        self.run_and_show(Command::AddProfile { profile }, name, window, cx);
    }

    fn confirm_delete(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.profile(self.live.read(cx).state()) else {
            return;
        };
        let (name, live) = (profile.name.clone(), self.live.clone());
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (name, live) = (name.clone(), live.clone());
            dialog
                .title(format!("Delete {name}?"))
                .description("A pad that was set from it stays as it is.")
                .confirm()
                .ok_text("Delete")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let name = name.clone();
                    live.update(cx, |live, cx| {
                        live.attempt(Command::RemoveProfile { name }, window, cx);
                    });
                    true
                })
        });
    }

    /// Asks what a profile is to be called, starting from the name it has.
    fn ask_name(
        &self,
        title: &'static str,
        start: String,
        ok: &'static str,
        done: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Such as Track day")
                .default_value(start.clone())
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        let (page, live, done) = (cx.entity().downgrade(), self.live.clone(), Rc::new(done));
        window.open_dialog(cx, move |dialog, window, cx| {
            let name = input.read(cx).value().trim().to_owned();
            let taken = name != start && live.read(cx).state().profiles.get(&name).is_some();
            let (page, done) = (page.clone(), done.clone());
            let named = field().label("Name").child(Input::new(&input));
            dialog
                .w(rems(24.).to_pixels(window.rem_size()))
                .title(title)
                .child(v_form().child(match taken {
                    true => named.description("Another profile has this name."),
                    false => named,
                }))
                .on_ok({
                    let input = input.clone();
                    move |_, window, cx| {
                        let name = input.read(cx).value().trim().to_owned();
                        if name.is_empty() || taken {
                            return false;
                        }
                        let _ = page.update(cx, |this, cx| done(this, name, window, cx));
                        true
                    }
                })
                .footer(
                    DialogFooter::new()
                        .gap_2()
                        .child(
                            DialogClose::new()
                                .child(Button::new("cancel").outline().label("Cancel")),
                        )
                        .child(
                            DialogAction::new().child(
                                Button::new("name-profile")
                                    .primary()
                                    .disabled(name.is_empty() || taken)
                                    .label(ok),
                            ),
                        ),
                )
        });
    }

    fn render_toolbar(
        &self,
        state: &State,
        profile: &Profile,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let names = state.profiles.profiles.iter().map(|it| it.name.clone());
        let names: Vec<String> = names.collect();
        let tabs = (1..).zip(&names).map(|(number, name)| {
            Toggle::new(SharedString::from(format!("profile-{number}")))
                .label(name.clone())
                .checked(*name == profile.name)
        });
        let choose = ToggleGroup::new("choose-profile")
            .segmented()
            .single()
            .small()
            .accessibility_label("Which profile to look at")
            .children(tabs)
            .on_click(cx.listener(move |this, checked: &Vec<bool>, _, cx| {
                // Clicking the chosen one again leaves it chosen.
                if let Some(index) = checked.iter().position(|it| *it) {
                    this.shown = Some(names[index].clone());
                }
                cx.notify();
            }));
        let new = button("new-profile")
            .ghost()
            .icon(Icon::new(IconName::Plus))
            .accessibility_label("New profile")
            .tooltip("New profile")
            .on_click(cx.listener(|this, _, window, cx| this.create(window, cx)));
        let page = cx.entity().downgrade();
        let more = button("more-profile")
            .ghost()
            .icon(Icon::new(IconName::Ellipsis))
            .accessibility_label("More")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let item = |name: &'static str, run: fn(&Self, &mut Window, &mut Context<Self>)| {
                    let page = page.clone();
                    PopupMenuItem::new(name).on_click(move |_, window, cx| {
                        let _ = page.update(cx, |this, cx| run(this, window, cx));
                    })
                };
                menu.item(item("Rename…", Self::rename))
                    .item(item("Duplicate", Self::duplicate))
                    .item(PopupMenuItem::separator())
                    .item(item("Delete…", Self::confirm_delete))
            });
        h_flex()
            .flex_none()
            .h(look::TOOLBAR)
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(palette.line)
            .child(
                div()
                    .id("profiles-listed")
                    .min_w_0()
                    .overflow_x_scroll()
                    .child(choose),
            )
            .child(new)
            .child(div().flex_1())
            .child(more)
    }

    fn render_none(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        Empty::new()
            .header(
                EmptyHeader::new()
                    .media(
                        EmptyMedia::new()
                            .with_variant(EmptyMediaVariant::Icon)
                            .child(Icon::new(IconName::LayoutGrid)),
                    )
                    .title(EmptyTitle::new().child("No profiles yet"))
                    .description(EmptyDescription::new().child(
                        "A profile says what every button on the pad does. Make one here with \
                         nothing plugged in.",
                    )),
            )
            .content(
                EmptyContent::new().child(
                    Button::new("first-profile")
                        .primary()
                        .label("New profile…")
                        .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
                ),
            )
    }
}

/// What is drawn on each button of a pad that has this profile.
fn keys(state: &State, profile: &Profile, side: Option<&Side>) -> Vec<Key> {
    let fitting = match side {
        Some(Side::Here(fitting)) => Some(fitting),
        _ => None,
    };
    let keys = (1..=pad::count(state)).map(|number| Key {
        does: match profile.button(number) {
            None => Does::Nothing,
            Some(placed) => match find(state, &placed.action) {
                Some(action) => Does::Something {
                    name: action.name,
                    colour: placed.colour,
                },
                None => Does::Unknown("Missing function"),
            },
        },
        unsaved: false,
        on_pad: fitting
            .and_then(|it| it.changes.get(&number))
            .map(|it| it.now.clone()),
        held_back: fitting.is_some_and(|it| it.held_back.contains(&number)),
    });
    keys.collect()
}

impl Pad for ProfilesPage {
    fn chosen(&self, cx: &App) -> (u16, u16) {
        (pad::count(self.live.read(cx).state()), self.chosen)
    }

    fn choose(&mut self, number: u16, cx: &mut Context<Self>) {
        self.chosen = number;
        cx.notify();
    }

    fn pad_focus(&self) -> &FocusHandle {
        &self.pad
    }
}

impl Focusable for ProfilesPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.pad.clone()
    }
}

impl Render for ProfilesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let state = self.live.read(cx).state().clone();
        let text = match state.car() {
            CarKind::Real => None,
            CarKind::Fake => Some(
                "This is a fake car. Functions found in it are forgotten when you leave it, so no \
                 profile can use them.",
            ),
            CarKind::Practice => Some(
                "This is the practice car. What you make here is forgotten when you leave it, and \
                 your own profiles come back.",
            ),
        };
        let fake = text.map(|text| notice("fake-profiles", text.into(), palette));
        let page = v_flex().size_full().children(fake);
        let Some(profile) = self.profile(&state) else {
            return page.child(self.render_none(cx));
        };
        let this = cx.entity().downgrade();
        window.use_keyed_state("comparing", cx, |_, cx| Comparing::start(this, cx));
        let side = self.side(&state, profile);
        let keys = keys(&state, profile, side.as_ref().map(|(_, side)| side));
        page.child(self.render_toolbar(&state, profile, cx))
            .child(self.render_side(&state, side.as_ref(), cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        div()
                            .id("profile")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .p_4()
                            .overflow_y_scroll()
                            .child(pad::render(self, keys, window, cx)),
                    )
                    .child(
                        div()
                            .id("profile-button")
                            .flex_none()
                            .w(look::INSPECTOR)
                            .h_full()
                            .overflow_y_scroll()
                            .border_l_1()
                            .border_color(palette.line)
                            .child(self.render_chosen(&state, profile, cx))
                            .child(self.render_functions(&state, profile, cx)),
                    ),
            )
    }
}
