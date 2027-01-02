//! The fake car to look at, and everything in it that can be worked.

use cancraft_core::fake_car::{Control, Kind, Looks, Pace, Source};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::empty::{
    Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, Icon, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px, relative,
};

use super::bar::show_answers;
use super::deck::{Deck, is_dial, result};
use super::drawing::{Label, Side, Spot, View, cabin, plan, says, side};
use super::{FakeCar, Offer, Sort, offer};
use crate::inspector::{notice, section};
use crate::live::Live;
use crate::look::{self, Look as _, Palette, button};
use crate::module::ChooseAccess;

const FASTEST_KPH: f32 = 250.;
/// Any smaller, and what is written on the pictures overlaps.
const PICTURE: Pixels = px(660.);

const GROUPS: [(&str, &[Control]); 4] = [
    (
        "Driving",
        &[
            Control::Ignition,
            Control::Steering,
            Control::Accelerator,
            Control::Brake,
            Control::Clutch,
            Control::Handbrake,
            Control::Reverse,
        ],
    ),
    (
        "Lights and wipers",
        &[
            Control::Lights,
            Control::Indicator,
            Control::MainBeam,
            Control::Wipers,
            Control::Hazards,
            Control::FrontFogs,
            Control::RearFogs,
        ],
    ),
    (
        "Doors",
        &[
            Control::DriversDoor,
            Control::PassengersDoor,
            Control::RearRightDoor,
            Control::RearLeftDoor,
            Control::Boot,
            Control::Bonnet,
            Control::DriversWindow,
            Control::Lock,
            Control::Unlock,
        ],
    ),
    (
        "Buttons and faults",
        &[
            Control::Dtc,
            Control::MButton,
            Control::SeatHeating,
            Control::Fan,
            Control::DscFault,
        ],
    ),
];

pub struct FakeCarPage {
    live: Entity<Live>,
    car: Entity<FakeCar>,
    deck: Deck,
    /// Shows the speed that was asked for, or else how fast the car goes.
    speed: Entity<SliderState>,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<ChooseAccess> for FakeCarPage {}

impl FakeCarPage {
    pub fn new(
        live: Entity<Live>,
        car: Entity<FakeCar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let speed = cx.new(|_| SliderState::new().max(FASTEST_KPH).step(1.));
        let _subscriptions = [
            cx.observe(&live, |_, _, cx| cx.notify()),
            cx.observe_in(&car, window, |this, _, window, cx| this.follow(window, cx)),
            cx.subscribe(&speed, |this, _, event, cx| {
                if let SliderEvent::Change(kph) = event {
                    this.drive(Pace::Toward(kph.end()), cx);
                }
            }),
        ];
        Self {
            live,
            deck: Deck::new(car.clone(), Control::ALL, cx),
            car,
            speed,
            _subscriptions,
        }
    }

    fn drive(&self, pace: Pace, cx: &mut Context<Self>) {
        self.car.update(cx, |car, cx| {
            car.work(Control::Handbrake, 0., cx);
            car.drive(pace, cx);
        });
    }

    fn follow(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.deck.follow(window, cx);
        let car = self.car.read(cx);
        let kph = match car.controls().pace {
            Pace::Toward(kph) | Pace::Jump(kph) => kph,
            Pace::Pedals => car.looks().map_or(0., |looks| looks.kph.round()),
        };
        if self.speed.read(cx).value().end() != kph {
            self.speed
                .update(cx, |speed, cx| speed.set_value(kph, window, cx));
        }
        cx.notify();
    }

    fn start(&self, sort: Sort, window: &mut Window, cx: &mut Context<Self>) {
        self.car.update(cx, |car, cx| car.start(sort, window, cx));
    }

    fn render_start(&self, offer: Offer, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        let car = self.car.read(cx);
        if car.looks().is_some() {
            let text = match (car.is_on_bench(), car.answers().is_some()) {
                (true, _) => "Modules on the bench hear this car, and it hears them.",
                (false, true) => "Its controls are hidden in ids that are new each time.",
                (false, false) => "Running in this app, with simulated modules in it.",
            };
            let answers = car.answers().is_some().then(|| {
                let car = self.car.clone();
                button("show-answers")
                    .label("Show the answers")
                    .on_click(move |_, window, cx| show_answers(&car, window, cx))
            });
            let stop = button("stop-fake-car")
                .label("Stop the fake car")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.car.update(cx, |car, cx| car.stop(window, cx));
                }));
            return strip(text, palette)
                .children(answers)
                .child(stop)
                .into_any_element();
        }
        match offer {
            Offer::Never => not_in_a_car().into_any_element(),
            Offer::Bench => strip(
                "Modules on the bench can hear this car as if it were the real one.",
                palette,
            )
            .child(
                self.start_button("start-fake-car", "Start", Sort::Bench, cx)
                    .primary(),
            )
            .into_any_element(),
            Offer::App => strip(
                "A pretend E90 to drive and to test against. Nothing is sent to a real one.",
                palette,
            )
            .child(self.start_button("practise", "Practise finding messages", Sort::Practice, cx))
            .child(
                self.start_button("start-fake-car", "Start", Sort::App, cx)
                    .primary(),
            )
            .into_any_element(),
            Offer::NeedsAccess => {
                let text = "The fake car sends the car's own messages, so K-CAN has to allow those \
                            first.";
                notice("fake-car-obstacle", text.into(), palette)
                    .child(
                        button("choose-access")
                            .label("Choose what may be sent")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ChooseAccess))),
                    )
                    .into_any_element()
            }
            Offer::HeldByAnother => {
                let text = "Another computer on this hub is using K-CAN, so nothing can be sent \
                            from here.";
                notice("fake-car-obstacle", text.into(), palette).into_any_element()
            }
        }
    }

    fn start_button(
        &self,
        id: &'static str,
        name: &'static str,
        sort: Sort,
        cx: &mut Context<Self>,
    ) -> Button {
        button(id)
            .label(name)
            .on_click(cx.listener(move |this, _, window, cx| this.start(sort, window, cx)))
    }

    fn render_view(
        &self,
        id: &'static str,
        view: View,
        looks: &Looks,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (width, height) = (view.width, view.height);
        let running = self.car.read(cx).looks().is_some();
        let spots: Vec<_> = view
            .spots
            .iter()
            .enumerate()
            .filter(|_| running)
            .map(|(index, spot)| {
                self.render_spot((id, index), spot, looks, cx)
                    .absolute()
                    .left(relative(spot.x / width))
                    .top(relative(spot.y / height))
                    .w(relative(spot.width / width))
                    .h(relative(spot.height / height))
            })
            .collect();
        let palette = cx.palette();
        let labels: Vec<_> = view
            .labels
            .iter()
            .map(|label| render_label(label, width, height, palette))
            .collect();
        div()
            .relative()
            .flex_none()
            .w_full()
            .aspect_ratio(width / height)
            .child(view.paint().absolute().size_full())
            .children(labels)
            .children(spots)
    }

    /// Clicking part of the picture works it.
    fn render_spot(
        &self,
        id: (&'static str, usize),
        spot: &Spot,
        looks: &Looks,
        cx: &mut Context<Self>,
    ) -> Button {
        let control = spot.control;
        let about = format!(
            "{}, {}",
            control.name(),
            says(control, looks).to_lowercase()
        );
        Button::new(id)
            .ghost()
            .p_0()
            .rounded(px(6.))
            .accessibility_label(about.clone())
            .tooltip(about)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.car.update(cx, |car, cx| {
                    let at = car.controls();
                    let next = match control.kind() {
                        Kind::Choice(names) => ((at.choice(control) + 1) % names.len()) as f32,
                        _ if at.is_on(control) => 0.,
                        _ => 1.,
                    };
                    car.work(control, next, cx);
                });
            }))
    }

    fn render_speed(&self, looks: &Looks, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let off = self.car.read(cx).looks().is_none();
        let kph = looks.kph;
        let jumps = [0., 100.].map(|speed| {
            button(SharedString::from(format!("jump-{speed}")))
                .label(format!("Jump to {speed}"))
                .tooltip("All at once, which no car can do. Steering assistance should turn off")
                .disabled(off || kph == speed)
                .on_click(cx.listener(move |this, _, _, cx| this.drive(Pace::Jump(speed), cx)))
        });
        section("Speed", palette)
            .child(
                h_flex()
                    .items_end()
                    .gap_1()
                    .child(
                        div()
                            .id("fake-car-speed")
                            .test_support()
                            .text_size(look::heading(1))
                            .line_height(relative(1.))
                            .font_semibold()
                            .child(format!("{kph:.0}")),
                    )
                    .child(div().text_color(palette.quiet).child("km/h"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_color(palette.quiet)
                            .child(format!("{:.0} rpm", (looks.rpm / 10.).round() * 10.)),
                    ),
            )
            .child(
                div().id("hold-speed").test_support().child(
                    Slider::new(&self.speed)
                        .disabled(off)
                        .accessibility_label("Hold this speed, in km/h"),
                ),
            )
            .child(h_flex().gap_2().children(jumps))
    }

    fn render_group(
        &self,
        name: &'static str,
        controls: &[Control],
        looks: &Looks,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let hidden = self.car.read(cx).answers().is_some();
        let rows: Vec<_> = controls
            .iter()
            .map(|control| {
                let widget = self.deck.render(*control, cx);
                let result = result(*control, looks);
                let result = result.map(|it| div().text_color(palette.quiet).child(it));
                let about = about(*control, hidden);
                let row = h_flex()
                    .id(("control", *control as usize))
                    .min_h(look::BUTTON)
                    .gap_2()
                    .tooltip(move |window, cx| Tooltip::new(about.clone()).build(window, cx));
                let name = div().flex_1().min_w_0().truncate().child(control.name());
                match control.kind() {
                    Kind::Button => row.child(widget).child(div().flex_1()).children(result),
                    _ if is_dial(*control) => row
                        .child(name.text_color(palette.text))
                        .child(div().flex_none().w(px(148.)).child(widget)),
                    _ => row.child(name.text_color(palette.text)).child(widget),
                }
            })
            .collect();
        section(name, palette).children(rows)
    }
}

/// Where its message is and how sure that is.
fn about(control: Control, hidden: bool) -> SharedString {
    let sure = match control.source() {
        Source::Recorded => "as recorded in a related car",
        Source::Documented => "as published for related cars, but not seen in a recording",
        Source::Guessed => "which is a guess",
    };
    match hidden {
        // Saying which would give it away.
        true => "Hidden in ids that are new each time".into(),
        false => format!("K-CAN {}, {sure}", control.id()).into(),
    }
}

fn strip(text: &'static str, palette: &Palette) -> Div {
    h_flex()
        .flex_none()
        .gap_2()
        .px_4()
        .py_2()
        .border_b_1()
        .border_color(palette.line)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(palette.text)
                .child(text),
        )
}

fn render_label(label: &Label, width: f32, height: f32, palette: &Palette) -> Div {
    let says = label.says.clone();
    let text = v_flex()
        .flex_none()
        .whitespace_nowrap()
        .text_xs()
        .line_height(px(15.))
        .when(label.side == Side::Before, |this| this.items_end())
        .when(says.is_none(), |this| {
            this.px_1().bg(palette.panel).text_color(palette.quiet)
        })
        .when(says.is_some(), |this| this.text_color(palette.text))
        .child(label.name.to_string())
        .children(says.map(|says| div().text_color(palette.quiet).child(says)));
    // Its own place has no size, so that what the text says does not move it.
    div()
        .absolute()
        .left(relative(label.x / width))
        .top(relative(label.y / height))
        .mt(px(-7.5))
        .w(px(0.))
        .flex()
        .map(|this| match label.side {
            Side::Before => this.justify_end(),
            Side::Around => this.justify_center(),
            Side::After => this.justify_start(),
        })
        .child(text)
}

fn not_in_a_car() -> Empty {
    Empty::new().header(
        EmptyHeader::new()
            .media(
                EmptyMedia::new()
                    .with_variant(EmptyMediaVariant::Icon)
                    .child(Icon::new(IconName::Gauge)),
            )
            .title(EmptyTitle::new().child("This hub is in a car"))
            .description(
                EmptyDescription::new().child(
                    "The fake car is only for a desk, where there is no real one to confuse.",
                ),
            ),
    )
}

impl Render for FakeCarPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = v_flex().id("fake-car").test_support().size_full();
        let offer = offer(self.live.read(cx).state());
        let start = self.render_start(offer, cx);
        let running = self.car.read(cx).looks().is_some();
        if offer == Offer::Never && !running {
            return page.child(start);
        }
        let mut looks = self.car.read(cx).looks().cloned().unwrap_or_default();
        if App::reduce_motion(cx) {
            // Still wheels, for anyone who has asked their computer for less motion.
            looks.metres = 0.;
        }
        let palette = cx.palette();
        let pictures = [
            ("side", side(&looks)),
            ("plan", plan(&looks)),
            ("cabin", cabin(&looks)),
        ];
        let pictures: Vec<_> = pictures
            .map(|(id, view)| self.render_view(id, view, &looks, cx).into_any_element())
            .into();
        let speed = self.render_speed(&looks, cx).into_any_element();
        let groups: Vec<_> = GROUPS
            .into_iter()
            .map(|(name, controls)| self.render_group(name, controls, &looks, cx))
            .collect();
        page.child(start).child(
            h_flex()
                .flex_1()
                .min_h_0()
                .items_stretch()
                .child(
                    v_flex()
                        .id("fake-car-pictures")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_scroll()
                        .child(
                            v_flex()
                                .flex_none()
                                .w_full()
                                .min_w(PICTURE)
                                .p_3()
                                .gap_2()
                                .children(pictures),
                        ),
                )
                .child(
                    v_flex()
                        .id("fake-car-controls")
                        .flex_none()
                        .w(look::INSPECTOR)
                        .h_full()
                        .border_l_1()
                        .border_color(palette.line)
                        .overflow_y_scroll()
                        .child(speed)
                        .children(groups),
                ),
        )
    }
}
