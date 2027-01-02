//! A pretend car for learning on, and its controls along the bottom of every page.
//!
//! [`Practice`] is the person's hands and the car they are in. It runs a hub in this process, which
//! the engine connects to like any other. Where the controls are is kept only in the car's
//! [`Cockpit`], which this alone writes and the car reads.

use std::net::{Ipv4Addr, TcpListener};

#[cfg(test)]
use cancraft_core::fake_car::Controls;
use cancraft_core::fake_car::{Control, Kind};
use cancraft_core::hub::HubRole;
use cancraft_engine::{CarKind, Command, State};
use cancraft_hub::server::{Identity, serve};
use cancraft_hub::simulated::{Cockpit, Simulated};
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

/// The ones in the bar. Each shows somewhere whatever else the car is doing.
const IN_THE_BAR: [Control; 7] = [
    Control::Lock,
    Control::Hazards,
    Control::FrontFogs,
    Control::MButton,
    Control::Steering,
    Control::Accelerator,
    Control::Fan,
];

pub struct Practice {
    live: Entity<Live>,
    /// The car and its hub run here, on threads of their own.
    runtime: Handle,
    car: Option<Car>,
}

struct Car {
    cockpit: Cockpit,
    /// For each control that is not a button.
    dials: Vec<(Control, Entity<SliderState>)>,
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
        let (cockpit, buses, received) = Simulated::practice(fastrand::u64(..));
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
        let parked = *cockpit.controls.borrow();
        for control in IN_THE_BAR {
            let (most, step) = match control.kind() {
                Kind::Button | Kind::Switch => continue,
                Kind::Dial { .. } => (1., 0.005),
                Kind::Choice(names) => ((names.len() - 1) as f32, 1.),
            };
            let slider = cx.new(|_| {
                let slider = SliderState::new().min(0.).max(most).step(step);
                slider.default_value(parked.get(control))
            });
            turned.push(cx.subscribe(&slider, move |this, _, event, cx| {
                if let SliderEvent::Change(value) = event {
                    this.work(control, value.end(), cx);
                }
            }));
            dials.push((control, slider));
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

    fn work(&mut self, control: Control, position: f32, cx: &mut Context<Self>) {
        if let Some(car) = &self.car {
            let controls = &car.cockpit.controls;
            controls.send_modify(|controls| controls.set(control, position));
            cx.notify();
        }
    }

    #[cfg(test)]
    pub fn controls(&self) -> Option<Controls> {
        self.car.as_ref().map(|car| *car.cockpit.controls.borrow())
    }

    /// The car whose traffic is on screen, if it is this one.
    fn here(&self, state: &State) -> Option<&Car> {
        self.car
            .as_ref()
            .filter(|_| state.car() == CarKind::Practice)
    }

    fn render_button(&self, control: Control, down: bool, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        // Not a `Button`, which only knows about a whole click.
        div()
            .id(("practice-button", control as usize))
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
            .child(control.name())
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
            let rows = IN_THE_BAR.into_iter().map(|control| {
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
}

/// Nothing, unless this car's traffic is on screen.
impl Render for Practice {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.live.read(cx).state().clone();
        let Some(car) = self.here(&state) else {
            return div().into_any_element();
        };
        let palette = cx.palette();
        let controls = *car.cockpit.controls.borrow();
        let dials: Vec<_> = car
            .dials
            .iter()
            .map(|(control, slider)| {
                let name = control.name();
                let label = match control.kind() {
                    Kind::Dial { from, to, .. } => format!("{name}, from {from} to {to}"),
                    _ => name.into(),
                };
                v_flex()
                    .id(("practice-dial", *control as usize))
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
        let buttons = IN_THE_BAR.into_iter();
        let buttons: Vec<_> = buttons
            .filter(|control| control.kind() == Kind::Button)
            .map(|control| self.render_button(control, controls.is_on(control), cx))
            .collect();
        let recording = state.is_recording();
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
