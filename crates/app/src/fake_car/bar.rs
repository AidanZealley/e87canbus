//! A few of the controls along the bottom of every page, to work the car while looking at its
//! traffic.

use cancraft_core::fake_car::Control;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Window, div, px, rems,
};

use super::deck::{Deck, is_dial};
use super::{FakeCar, Sort};
use crate::inspector::mono;
use crate::live::Live;
use crate::look::Look as _;

const CONTROLS: [Control; 7] = [
    Control::Lock,
    Control::Hazards,
    Control::FrontFogs,
    Control::MButton,
    Control::Steering,
    Control::Accelerator,
    Control::Fan,
];

pub struct Bar {
    live: Entity<Live>,
    car: Entity<FakeCar>,
    deck: Deck,
}

impl Bar {
    pub fn new(
        live: Entity<Live>,
        car: Entity<FakeCar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&car, window, |this, _, window, cx| {
            this.deck.follow(window, cx);
            cx.notify();
        })
        .detach();
        Self {
            live,
            deck: Deck::new(car.clone(), CONTROLS, cx),
            car,
        }
    }

    fn render_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let recording = self.live.read(cx).state().is_recording();
        let practice = self.car.read(cx).answers().is_some();
        let car = self.car.clone();
        Button::new("fake-car-menu")
            .ghost()
            .small()
            .label(if practice { "Practice car" } else { "Fake car" })
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                let [answers, another, leave] = [(); 3].map(|()| car.clone());
                menu.when(practice, |menu| {
                    menu.item(
                        PopupMenuItem::new("Show the answers")
                            .on_click(move |_, window, cx| show_answers(&answers, window, cx)),
                    )
                    .item(
                        PopupMenuItem::new("New car, with new hiding places")
                            // Half of it would be about another car.
                            .disabled(recording)
                            .on_click(move |_, window, cx| {
                                another.update(cx, |car, cx| {
                                    car.start(Sort::Practice, window, cx);
                                });
                            }),
                    )
                    .separator()
                })
                .item(PopupMenuItem::new("Leave").on_click(move |_, window, cx| {
                    leave.update(cx, |car, cx| car.stop(window, cx));
                }))
            })
    }
}

/// Where a practice car's controls are.
pub fn show_answers(car: &Entity<FakeCar>, window: &mut Window, cx: &mut App) {
    let Some(answers) = car.read(cx).answers().map(<[_]>::to_vec) else {
        return;
    };
    window.open_dialog(cx, move |dialog, window, cx| {
        let palette = cx.palette();
        let rows = Control::ALL.into_iter().map(|control| {
            let told = answers.iter().filter(|it| it.control == control);
            let ids = told.map(|it| {
                h_flex()
                    .gap_2()
                    .child(mono(cx).child(format!("{} {}", it.bus.label(), it.id)))
                    .when(!it.itself, |this| this.text_color(palette.quiet))
                    .child(if it.itself { "" } else { "follows it" })
            });
            h_flex()
                .items_start()
                .py_2()
                .border_b_1()
                .border_color(palette.line)
                .child(div().w(rems(10.)).flex_none().child(control.name()))
                .child(v_flex().gap_0p5().children(ids))
        });
        dialog
            .w(rems(26.).to_pixels(window.rem_size()))
            .title("Where the controls are")
            .child(
                v_flex()
                    .id("practice-answers")
                    .test_support()
                    .text_sm()
                    .children(rows),
            )
    });
}

/// Nothing without a car.
impl Render for Bar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.car.read(cx).looks().is_none() {
            return div().into_any_element();
        }
        let palette = cx.palette();
        let dials = CONTROLS.into_iter().filter(|it| is_dial(*it));
        let dials: Vec<_> = dials
            .map(|control| {
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(168.))
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.quiet)
                            .child(control.name()),
                    )
                    .child(self.deck.render(control, cx))
            })
            .collect();
        let buttons = CONTROLS.into_iter().filter(|it| !is_dial(*it));
        let buttons: Vec<_> = buttons.map(|it| self.deck.render(it, cx)).collect();
        h_flex()
            .id("fake-car-bar")
            .test_support()
            .flex_none()
            .px_3()
            .py_2p5()
            .gap_5()
            .border_t_1()
            .border_color(palette.line)
            .child(self.render_menu(cx))
            .child(h_flex().flex_none().gap_1p5().children(buttons))
            .children(dials)
            .into_any_element()
    }
}
