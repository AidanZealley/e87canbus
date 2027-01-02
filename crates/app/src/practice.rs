//! A pretend car for learning on, and its controls along the bottom of every page.
//!
//! [`Practice`] is the person's hands and the car they are in. It runs a hub in this process, which
//! the engine connects to like any other. Where the controls are is kept only in the car's
//! [`Cockpit`], which this alone writes and the car reads.

use std::net::{Ipv4Addr, TcpListener};

use cancraft_core::hub::HubRole;
use cancraft_engine::{Command, State};
use cancraft_hub::server::{Identity, serve};
use cancraft_hub::simulated::practice::{self, CONTROLS, Cockpit, Control, Kind};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, Styled as _, Subscription, Window, div,
    px, rems,
};
use tokio::runtime::Handle;
use tokio::task::JoinSet;

use crate::inspector::mono;
use crate::live::{Live, sentence};
use crate::look::{self, Look as _};

pub struct Practice {
    live: Entity<Live>,
    /// The car and its hub run here, on threads of their own.
    runtime: Handle,
    car: Option<Car>,
}

struct Car {
    cockpit: Cockpit,
    /// For each control that is not a button, with its place among them all.
    dials: Vec<(usize, Entity<SliderState>)>,
    _turned: Vec<Subscription>,
    /// The car is gone when this is dropped.
    _hub: JoinSet<()>,
}

impl Practice {
    pub fn new(live: Entity<Live>, runtime: Handle, cx: &mut Context<Self>) -> Self {
        cx.observe(&live, |_, _, cx| cx.notify()).detach();
        Self {
            live,
            runtime,
            car: None,
        }
    }

    /// Gets into another car, whose controls are hidden somewhere new.
    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.build(cx) {
            Ok((car, address)) => {
                self.car = Some(car);
                self.live.update(cx, |live, cx| {
                    live.attempt(Command::Connect { address }, window, cx);
                });
                cx.notify();
            }
            Err(error) => window.push_notification(Notification::error(sentence(&error)), cx),
        }
    }

    fn build(&self, cx: &mut Context<Self>) -> std::io::Result<(Car, String)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?.to_string();
        let _inside = self.runtime.enter();
        let listener = tokio::net::TcpListener::from_std(listener)?;
        let (cockpit, buses, received) = practice::start_any();
        let identity = Identity {
            name: "Practice car".into(),
            role: HubRole::Practice,
        };
        let mut hub = JoinSet::new();
        hub.spawn(async move {
            if let Err(error) = serve(listener, identity, buses, received).await {
                eprintln!("the practice car stopped: {error}");
            }
        });
        let (mut dials, mut turned) = (Vec::new(), Vec::new());
        for (index, Control { kind, .. }) in CONTROLS.into_iter().enumerate() {
            let (most, step) = match kind {
                Kind::Button => continue,
                Kind::Dial { .. } => (1., 0.005),
                Kind::Steps(most) => (most.into(), 1.),
            };
            let slider = cx.new(|_| {
                let slider = SliderState::new().min(0.).max(most).step(step);
                slider.default_value(kind.rest())
            });
            turned.push(cx.subscribe(&slider, move |this, _, event, cx| {
                if let SliderEvent::Change(value) = event {
                    this.work(index, value.end(), cx);
                }
            }));
            dials.push((index, slider));
        }
        let car = Car {
            cockpit,
            dials,
            _turned: turned,
            _hub: hub,
        };
        Ok((car, address))
    }

    /// The car is taken away. Whatever is connected to next is someone else's choice.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.car = None;
        cx.notify();
    }

    fn work(&mut self, control: usize, position: f32, cx: &mut Context<Self>) {
        if let Some(car) = &self.car {
            let positions = &car.cockpit.positions;
            positions.send_modify(|positions| positions[control] = position);
            cx.notify();
        }
    }

    #[cfg(test)]
    pub fn positions(&self) -> Option<practice::Positions> {
        self.car.as_ref().map(|car| *car.cockpit.positions.borrow())
    }

    /// The car whose traffic is on screen, if it is this one.
    fn here(&self, state: &State) -> Option<&Car> {
        self.car.as_ref().filter(|_| state.is_practice())
    }

    fn render_button(
        &self,
        control: usize,
        name: &'static str,
        down: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.palette();
        // Not a `Button`, which only knows about a whole click.
        div()
            .id(("practice-button", control))
            .test_support()
            .flex_none()
            .h(look::BUTTON)
            .px_2p5()
            .content_center()
            .rounded(px(6.))
            .border_1()
            .border_color(palette.strong_line)
            .font_medium()
            .map(|this| match down {
                true => this.bg(palette.button).text_color(palette.on_button),
                false => this.hover(|this| this.bg(palette.hover)),
            })
            .child(name)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.work(control, 1., cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.work(control, 0., cx)),
            )
            .when(down, |this| {
                this.on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.work(control, 0., cx)),
                )
            })
            .into_any_element()
    }

    fn render_menu(&self, recording: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let practice = cx.entity().downgrade();
        Button::new("practice-menu")
            .ghost()
            .small()
            .label("Practice car")
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                let [answers, another, leave] = [(); 3].map(|()| practice.clone());
                menu.item(
                    PopupMenuItem::new("Show the answers").on_click(move |_, window, cx| {
                        let _ = answers.update(cx, |this, cx| this.show_answers(window, cx));
                    }),
                )
                .item(
                    PopupMenuItem::new("New car, with new hiding places")
                        // Half of it would be about another car.
                        .disabled(recording)
                        .on_click(move |_, window, cx| {
                            let _ = another.update(cx, |this, cx| this.start(window, cx));
                        }),
                )
                .separator()
                .item(PopupMenuItem::new("Leave").on_click(
                    move |_, window, cx| {
                        let _ = leave.update(cx, |this, cx| {
                            this.leave(cx);
                            this.live.update(cx, |live, cx| {
                                live.attempt(Command::Disconnect, window, cx);
                            });
                        });
                    },
                ))
            })
    }

    fn show_answers(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(car) = &self.car else { return };
        let answers = car.cockpit.answers.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            let palette = cx.palette();
            let rows = CONTROLS.iter().enumerate().map(|(index, control)| {
                let told = answers.iter().filter(|it| it.control == index);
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
                    .child(div().w(rems(10.)).flex_none().child(control.name))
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
}

/// Nothing, unless this car's traffic is on screen.
impl Render for Practice {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.live.read(cx).state().clone();
        let Some(car) = self.here(&state) else {
            return div().into_any_element();
        };
        let palette = cx.palette();
        let positions = *car.cockpit.positions.borrow();
        let dials: Vec<_> = car
            .dials
            .iter()
            .map(|(index, slider)| {
                let Control { name, kind } = CONTROLS[*index];
                let label = match kind {
                    Kind::Dial { from, to, .. } => format!("{name}, from {from} to {to}"),
                    Kind::Steps(_) | Kind::Button => name.into(),
                };
                v_flex()
                    .id(("practice-dial", *index))
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(168.))
                    .gap_1()
                    .child(div().text_xs().text_color(palette.quiet).child(name))
                    .child(Slider::new(slider).accessibility_label(label))
                    .into_any_element()
            })
            .collect();
        let buttons: Vec<_> = CONTROLS
            .into_iter()
            .enumerate()
            .filter(|(_, control)| control.kind == Kind::Button)
            .map(|(index, control)| {
                self.render_button(index, control.name, positions[index] > 0.5, cx)
            })
            .collect();
        let recording = state.investigation.is_some();
        h_flex()
            .id("practice")
            .test_support()
            .flex_none()
            .px_3()
            .py_2p5()
            .gap_5()
            .border_t_1()
            .border_color(palette.line)
            .child(self.render_menu(recording, cx))
            .child(h_flex().flex_none().gap_1p5().children(buttons))
            .children(dials)
            .into_any_element()
    }
}

/// How to get to a practice car from wherever there is no car.
pub fn practice_button(start: impl Fn(&mut Window, &mut App) + 'static) -> Button {
    Button::new("use-practice-car")
        .label("Use the practice car")
        .tooltip("A pretend car with hidden controls to find")
        .on_click(move |_, window, cx| start(window, cx))
}
