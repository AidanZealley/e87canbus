//! Beside the pad: what the chosen button does, and everything it could do.

use cancraft_core::action::Style;
use cancraft_core::catalogue::{CarAction, Confidence};
use cancraft_core::profile::{Placed, Profile};
use cancraft_engine::State;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div,
};

use super::ProfilesPage;
use crate::fields::label;
use crate::functions::{self, Draft, find, render_about};
use crate::inspector::{block, title};
use crate::live::Live;
use crate::look::{self, Look as _, button};
use crate::pad::{COLOURS, Light, render_light};

impl ProfilesPage {
    pub(super) fn render_chosen(
        &self,
        state: &State,
        profile: &Profile,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let placed = profile.button(self.chosen);
        let action = placed.and_then(|it| find(state, &it.action));
        let what = match (placed, &action) {
            (None, _) => "Nothing".into(),
            (Some(_), Some(action)) => action.name.clone(),
            (Some(placed), None) => format!("A function that is no longer here, {}", placed.action),
        };
        let light = placed.map(|placed| {
            let change = |this: &mut Self,
                          (colour, style): Light,
                          window: &mut Window,
                          cx: &mut Context<Self>| {
                let lit = |now: Option<Placed>| {
                    Some(Placed {
                        colour,
                        style,
                        ..now?
                    })
                };
                this.change_button(lit, window, cx);
            };
            render_light((placed.colour, placed.style), false, change, cx)
        });
        block(palette)
            .gap_2()
            .id("chosen-button")
            .test_support()
            .child(title(format!("Button {}", self.chosen)))
            .child(what)
            .children(action.map(|it| render_about(state, &it, palette)))
            .children(light)
    }

    /// Choosing one is a finished change.
    pub(super) fn render_functions(
        &self,
        state: &State,
        profile: &Profile,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let now = profile.button(self.chosen).map(|it| it.action.as_str());
        let car = state.actions.actions.iter().map(|it| {
            let sure = it.confidence == Confidence::Confirmed;
            let note = (!sure).then(|| label(it.confidence));
            let row = self.render_function(it.key(), &it.action.name, note, now, cx);
            h_flex()
                .gap_0p5()
                .child(row.flex_1().min_w_0())
                .child(self.render_more(it, cx))
                .into_any_element()
        });
        let car: Vec<_> = car.collect();
        let modules = state.definitions.iter().map(|definition| {
            let rows = definition.button_actions().map(|action| {
                // The heading says which module it is.
                let name = action.name.strip_prefix(&format!("{}: ", definition.name));
                let name = name.unwrap_or(&action.name);
                let row = self.render_function(&action.key, name, None, now, cx);
                row.into_any_element()
            });
            (definition.name.clone(), rows.collect::<Vec<_>>())
        });
        let groups = std::iter::once(("Car".to_owned(), car)).chain(modules);
        let groups: Vec<_> = groups.filter(|(_, rows)| !rows.is_empty()).collect();
        let palette = cx.palette();
        let groups: Vec<_> = groups
            .into_iter()
            .map(|(name, rows)| {
                v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .px_2()
                            .text_xs()
                            .font_medium()
                            .text_color(palette.quiet)
                            .child(name),
                    )
                    .children(rows)
            })
            .collect();
        let nothing = cx.listener(|this, _, window, cx| this.change_button(|_| None, window, cx));
        v_flex()
            .px_2()
            .py_3()
            .gap_3()
            .child(
                row(
                    "function-nothing".into(),
                    "Nothing",
                    None,
                    now.is_none(),
                    cx,
                )
                .on_click(nothing),
            )
            .children(groups)
            .child(
                h_flex().child(
                    button("new-function")
                        .ghost()
                        .icon(Icon::new(IconName::Plus))
                        .label("New function…")
                        .on_click(cx.listener(|this, _, window, cx| {
                            functions::make(this.live.clone(), Draft::new(), window, cx);
                        })),
                ),
            )
    }

    /// What can be done to a function itself, whatever button it is for.
    fn render_more(&self, action: &CarAction, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let (live, action) = (self.live.clone(), action.clone());
        button(SharedString::from(format!("more-{}", action.key())))
            .ghost()
            .text_color(palette.quiet)
            .icon(Icon::new(IconName::Ellipsis))
            .accessibility_label(format!("More about {}", action.action.name))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let item = |name, run: fn(Entity<Live>, CarAction, &mut Window, &mut App)| {
                    let (live, action) = (live.clone(), action.clone());
                    PopupMenuItem::new(name).on_click(move |_, window, cx| {
                        run(live.clone(), action.clone(), window, cx);
                    })
                };
                menu.item(item("Edit…", functions::edit))
                    .item(PopupMenuItem::separator())
                    .item(item("Delete…", functions::confirm_delete))
            })
    }

    fn render_function(
        &self,
        key: &str,
        name: &str,
        note: Option<&'static str>,
        now: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Button {
        let id = format!("function-{key}");
        let here = now == Some(key);
        let (number, key) = (self.chosen, key.to_owned());
        let choose = cx.listener(move |this, _, window, cx| {
            let action = key.clone();
            this.change_button(|now| Some(pointed(now, number, action)), window, cx);
        });
        row(id.into(), name, note, here, cx).on_click(choose)
    }
}

/// The button pointed at another function. How it is lit stays the same.
fn pointed(now: Option<Placed>, number: u16, action: String) -> Placed {
    let (colour, style) = now.map_or((COLOURS[0].1, Style::Solid), |it| (it.colour, it.style));
    Placed {
        number,
        action,
        colour,
        style,
    }
}

fn row(
    id: SharedString,
    name: &str,
    note: Option<&'static str>,
    here: bool,
    cx: &mut Context<ProfilesPage>,
) -> Button {
    let palette = cx.palette();
    let mut spoken = name.to_owned();
    if let Some(note) = note {
        spoken += &format!(", {note}");
    }
    if here {
        spoken += ", chosen";
    }
    let check = Icon::new(IconName::Check).small();
    Button::new(id)
        .ghost()
        .w_full()
        .h(look::TAB)
        .px_2()
        .when(here, |this| this.bg(palette.selected))
        .accessibility_label(spoken)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_left()
                        .truncate()
                        .child(name.to_owned()),
                )
                .children(note.map(|it| div().flex_none().text_color(palette.quiet).child(it)))
                .children(here.then_some(check)),
        )
}
