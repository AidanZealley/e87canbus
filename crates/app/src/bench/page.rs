//! What to pretend, and what the modules are hearing.

use cancraft_core::pretend::Dsc;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{ButtonVariants as _, Toggle, ToggleGroup};
use gpui_kit::component::empty::{
    Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, EventEmitter, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px, relative,
};

use super::{Asked, Bench, Obstacle, Speed, obstacle};
use crate::inspector::{mono, notice, spaced};
use crate::known::known;
use crate::live::Live;
use crate::look::{self, Look as _, Palette, button};
use crate::module::ChooseAccess;
use crate::sessions::words;

const FASTEST_KPH: f32 = 250.;
const FASTEST_RPM: f32 = 8_000.;

const DSC: [(Dsc, &str); 4] = [
    (Dsc::On, "On"),
    (Dsc::Dtc, "DTC"),
    (Dsc::Off, "Off"),
    (Dsc::Fault, "Fault"),
];

pub struct BenchPage {
    live: Entity<Live>,
    bench: Entity<Bench>,
    /// Both show what was asked for, which [`Bench`] owns.
    speed: Entity<SliderState>,
    engine: Entity<SliderState>,
    _subscriptions: [Subscription; 4],
}

impl EventEmitter<ChooseAccess> for BenchPage {}

impl BenchPage {
    pub fn new(
        live: Entity<Live>,
        bench: Entity<Bench>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let speed = cx.new(|_| SliderState::new().max(FASTEST_KPH).step(1.));
        let engine = cx.new(|_| SliderState::new().max(FASTEST_RPM).step(50.));
        let _subscriptions = [
            cx.observe(&live, |_, _, cx| cx.notify()),
            cx.observe_in(&bench, window, |this, _, window, cx| {
                this.follow(window, cx);
            }),
            cx.subscribe(&speed, |this, _, event, cx| {
                if let SliderEvent::Change(kph) = event {
                    let speed = Speed::Toward(kph.end().into());
                    this.change(|asked| asked.speed = speed, cx);
                }
            }),
            cx.subscribe(&engine, |this, _, event, cx| {
                if let SliderEvent::Change(rpm) = event {
                    let rpm = rpm.end().into();
                    this.change(|asked| asked.rpm = rpm, cx);
                }
            }),
        ];
        Self {
            live,
            bench,
            speed,
            engine,
            _subscriptions,
        }
    }

    fn change(&self, change: impl FnOnce(&mut Asked), cx: &mut Context<Self>) {
        self.bench.update(cx, |bench, cx| bench.change(change, cx));
    }

    /// Puts the thumbs where they were asked to be, or at nothing.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.bench.read(cx).asked();
        let (kph, rpm) = asked.map_or((0., 0.), |it| (it.speed.target(), it.rpm));
        for (slider, value) in [(&self.speed, kph), (&self.engine, rpm)] {
            slider.update(cx, |slider, cx| slider.set_value(value as f32, window, cx));
        }
        cx.notify();
    }

    fn render_obstacle(&self, obstacle: Obstacle, cx: &mut Context<Self>) -> AnyElement {
        let text = match obstacle {
            Obstacle::NotABench => return not_a_bench().into_any_element(),
            Obstacle::NoAccess => {
                "These are the car's own messages, so K-CAN has to allow those first.".into()
            }
            Obstacle::HeldByAnother => "Another computer on this hub is using K-CAN, so nothing \
                                        can be sent from here."
                .into(),
            Obstacle::Playing => "A recording is being played as the car. This can start once \
                                  that is over."
                .into(),
            Obstacle::AgentRepeats(id) => format!(
                "An agent is already repeating {id}. To do it from here, take that back in {}.",
                words::MANY
            ),
        };
        let choose = (obstacle == Obstacle::NoAccess).then(|| {
            button("choose-access")
                .label("Choose what may be sent")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ChooseAccess)))
        });
        notice("bench-obstacle", text, cx.palette())
            .children(choose)
            .into_any_element()
    }

    fn render_start(&self, can_start: bool, cx: &mut Context<Self>) -> Div {
        let palette = cx.palette();
        let on = self.bench.read(cx).asked().is_some();
        let text = match on {
            true => "Modules on K-CAN hear these as if the car had sent them.",
            false => "Lets modules on a desk hear a car that is not there.",
        };
        let bench = self.bench.clone();
        let switch = match on {
            true => button("stop-bench").label("Stop"),
            false => button("start-bench")
                .primary()
                .label("Start")
                .disabled(!can_start),
        };
        row(palette).child(
            h_flex()
                .gap_4()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(palette.text)
                        .child(text),
                )
                .child(switch.on_click(move |_, window, cx| {
                    bench.update(cx, |bench, cx| match on {
                        true => bench.stop(cx),
                        false => bench.start(window, cx),
                    });
                })),
        )
    }

    fn render_speed(&self, asked: Option<Asked>, cx: &mut Context<Self>) -> Div {
        let palette = cx.palette();
        let now = self.bench.read(cx).kph(cx).filter(|_| asked.is_some());
        let target = asked.map(|it| it.speed.target());
        let going = target.filter(|target| now.is_some_and(|now| now != *target));
        let mark = now.map(|now| {
            div()
                .absolute()
                .left(relative(now as f32 / FASTEST_KPH))
                .ml(px(-1.))
                .bottom_0()
                .w(px(2.))
                .h(px(6.))
                .rounded_full()
                .bg(palette.ink)
        });
        let jumps = [0., 100.].map(|kph| {
            button(format!("jump-{kph}"))
                .label(format!("Jump to {kph}"))
                .disabled(now.is_none_or(|now| now == kph))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change(|asked| asked.speed = Speed::Jump(kph), cx);
                }))
        });
        row(palette)
            .gap_3()
            .child(
                heading(
                    "Road speed",
                    "Changes by 20 km/h each second, as a car could.",
                    palette,
                )
                .children(going.map(|kph| {
                    div()
                        .id("going-to")
                        .test_support()
                        .text_color(palette.quiet)
                        .child(format!("going to {kph:.0}"))
                }))
                .child(reading(now, "km/h", palette)),
            )
            .child(
                div()
                    .id("bench-speed")
                    .test_support()
                    .relative()
                    .pb_2()
                    .child(
                        Slider::new(&self.speed)
                            .disabled(asked.is_none())
                            .accessibility_label("Road speed in km/h"),
                    )
                    .children(mark),
            )
            .child(
                h_flex().gap_2().children(jumps).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pl_2()
                        .text_color(palette.quiet)
                        .child("All at once, which no car can do."),
                ),
            )
            .child(div().text_color(palette.quiet).child(
                "The steering module should stop believing the speed and turn assistance off. After \
                 a jump down it stays off until the speed comes back up, or you stop. A simulated \
                 module believes anything.",
            ))
    }

    fn render_engine(&self, asked: Option<Asked>, cx: &mut Context<Self>) -> Div {
        let palette = cx.palette();
        row(palette)
            .gap_3()
            .child(
                heading("Engine speed", "Changes at once.", palette).child(reading(
                    asked.map(|it| it.rpm),
                    "rpm",
                    palette,
                )),
            )
            .child(
                div().id("bench-engine").test_support().child(
                    Slider::new(&self.engine)
                        .disabled(asked.is_none())
                        .accessibility_label("Engine speed in rpm"),
                ),
            )
    }

    fn render_dsc(&self, asked: Option<Asked>, cx: &mut Context<Self>) -> Div {
        let palette = cx.palette();
        let choices = DSC.map(|(dsc, name)| {
            Toggle::new(name)
                .label(name)
                .checked(asked.is_some_and(|it| it.dsc == dsc))
        });
        row(palette).child(
            heading(
                "DSC",
                "What modules are told about it. These meanings are published ones, not yet seen \
                 on this car.",
                palette,
            )
            .child(
                ToggleGroup::new("bench-dsc")
                    .segmented()
                    .single()
                    .small()
                    .disabled(asked.is_none())
                    .accessibility_label("DSC")
                    .children(choices)
                    .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                        // Clicking the chosen one again leaves it chosen.
                        if let Some(index) = checked.iter().position(|it| *it) {
                            this.change(|asked| asked.dsc = DSC[index].0, cx);
                        }
                        cx.notify();
                    })),
            ),
        )
    }

    /// Exactly what the hub was last told to send.
    fn render_sent(&self, cx: &mut Context<Self>) -> Option<Div> {
        let palette = cx.palette();
        let state = self.live.read(cx).state();
        if state.repeating.is_empty() {
            return None;
        }
        let frames = state.repeating.iter().map(|it| {
            let frame = it.frame;
            let name = known(state, (frame.bus, frame.id)).map(|it| it.name(state));
            h_flex()
                .gap_3()
                .child(mono(cx).flex_none().w(px(48.)).child(frame.id.to_string()))
                .child(div().flex_1().min_w_0().truncate().children(name))
                .child(mono(cx).flex_none().child(spaced(&frame.data)))
                .child(
                    div()
                        .flex_none()
                        .w(px(92.))
                        .text_right()
                        .text_color(palette.quiet)
                        .child(format!("every {} ms", it.every_ms)),
                )
        });
        Some(
            row(palette)
                .gap_2()
                .text_color(palette.text)
                .child(
                    div()
                        .font_medium()
                        .text_color(palette.ink)
                        .child("Being sent on K-CAN"),
                )
                .children(frames),
        )
    }
}

fn row(palette: &Palette) -> Div {
    v_flex()
        .flex_none()
        .py_4()
        .border_b_1()
        .border_color(palette.line)
}

fn heading(name: &'static str, about: &'static str, palette: &Palette) -> Div {
    h_flex().gap_4().child(
        v_flex()
            .flex_1()
            .min_w_0()
            .child(div().font_medium().child(name))
            .child(div().text_color(palette.quiet).child(about)),
    )
}

fn reading(value: Option<f64>, unit: &'static str, palette: &Palette) -> Div {
    let text = value.map_or("–".into(), |value| format!("{value:.0}"));
    h_flex()
        .flex_none()
        .items_baseline()
        .gap_1()
        .child(
            div()
                .text_size(look::heading(1))
                .font_semibold()
                .child(text),
        )
        .child(div().text_color(palette.quiet).child(unit))
}

fn not_a_bench() -> Empty {
    Empty::new().header(
        EmptyHeader::new()
            .media(
                EmptyMedia::new()
                    .with_variant(EmptyMediaVariant::Icon)
                    .child(Icon::new(IconName::Gauge)),
            )
            .title(EmptyTitle::new().child("This hub is not on a bench"))
            .description(
                EmptyDescription::new()
                    .child("Pretending to be the car is only for modules on a desk, away from it."),
            ),
    )
}

impl Render for BenchPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = v_flex().id("bench").test_support().size_full();
        let asked = self.bench.read(cx).asked();
        let obstacle = obstacle(self.live.read(cx).state());
        if obstacle == Some(Obstacle::NotABench) {
            return page.child(not_a_bench());
        }
        let can_start = obstacle.is_none();
        let obstacle = obstacle.map(|it| self.render_obstacle(it, cx));
        page.children(obstacle).child(
            div()
                .id("bench-controls")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    v_flex()
                        .max_w(look::ARTICLE)
                        .px_4()
                        .child(self.render_start(can_start, cx))
                        .child(self.render_speed(asked, cx))
                        .child(self.render_engine(asked, cx))
                        .child(self.render_dsc(asked, cx))
                        .children(self.render_sent(cx)),
                ),
        )
    }
}
