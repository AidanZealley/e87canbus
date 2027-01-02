//! An open investigation, and the search on its left: how the ids were narrowed down.

use std::rc::Rc;

use cancraft_core::can::Bus;
use cancraft_engine::narrow::Expects;
use cancraft_engine::{Command, Countdown, Investigation, State, What};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, rems,
};

use super::evidence::name;
use super::flow::{self, FEW, Labels, Pointed, flow};
use super::hunt::{Chosen, Found, looked_at};
use super::{Investigations, words};
use crate::inspector::mono;
use crate::known::Key;
use crate::look::{self, Look as _, button};

/// Tests anyone can do without an agent, what each asks for, and what the right id then does.
fn tests() -> [(&'static str, &'static str, Expects, Countdown); 5] {
    let follow = |low: &str, high: &str, from_middle| Countdown::Follow {
        seconds: 20,
        low: low.into(),
        high: high.into(),
        from_middle,
    };
    [
        (
            "Leave everything alone",
            "Leave everything alone",
            Expects::Quiet,
            Countdown::Hold {
                times: 1,
                hold_ms: 15_000,
            },
        ),
        (
            "Do what you are looking for",
            "Press and hold what you are looking for",
            Expects::Change,
            THREE_TIMES,
        ),
        (
            "Do something else nearby",
            "Press and hold something else nearby",
            Expects::NoChange,
            THREE_TIMES,
        ),
        (
            "Turn something slowly, both ways",
            "Turn what you are looking for, and keep up with the target",
            Expects::Follow,
            follow("Left", "Right", true),
        ),
        (
            "Press something slowly",
            "Press what you are looking for, and keep up with the target",
            Expects::Follow,
            follow("Released", "Pressed", false),
        ),
    ]
}

const THREE_TIMES: Countdown = Countdown::Hold {
    times: 3,
    hold_ms: 2000,
};

impl Investigations {
    /// For the heading of the page.
    pub fn render_actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let investigation = self.live.read(cx).state().investigation.as_ref()?;
        if !investigation.is_recording() {
            let close = button("close-investigation")
                .label("Close")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.run(Command::EndInvestigation, window, cx);
                }));
            return Some(close.into_any_element());
        }
        let page = cx.entity().downgrade();
        let test = button("new-test")
            .label("New test")
            .dropdown_caret(true)
            .tooltip("Narrow it down yourself, without an agent")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                tests()
                    .into_iter()
                    .fold(menu, |menu, (name, text, expects, countdown)| {
                        let page = page.clone();
                        menu.item(PopupMenuItem::new(name).on_click(move |_, window, cx| {
                            let ask = Command::Ask {
                                text: text.into(),
                                frames: Vec::new(),
                                expects: Some(expects),
                                why: String::new(),
                                countdown: Some(countdown.clone()),
                            };
                            let _ = page.update(cx, |this, cx| this.run(ask, window, cx));
                        }))
                    })
            });
        let end = button("end-investigation")
            .label("End investigation")
            .on_click(cx.listener(|this, _, window, cx| {
                this.run(Command::EndInvestigation, window, cx);
            }));
        let actions = h_flex().flex_none().gap_2().child(test).child(end);
        Some(actions.into_any_element())
    }

    pub(super) fn choose(&self, chosen: Chosen, cx: &mut Context<Self>) {
        self.hunt.update(cx, |hunt, cx| hunt.choose(chosen, cx));
    }

    pub(super) fn render_open(
        &self,
        state: &State,
        investigation: &Investigation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let counting = state
            .counting
            .and_then(|counting| self.render_countdown(counting, investigation, window, cx));
        let left = counting.unwrap_or_else(|| self.render_search(state, investigation, cx));
        h_flex()
            .size_full()
            .items_stretch()
            .child(left)
            .child(self.render_together(state, investigation, cx))
            .into_any_element()
    }

    fn render_search(
        &self,
        state: &State,
        investigation: &Investigation,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let found = self.hunt.read(cx).found().clone();
        let names = words::steps(&found.narrowing.steps);
        let evidence = self.render_evidence(&found, &names, state, investigation, cx);
        let steps = found.narrowing.steps.len();
        v_flex()
            .id("search")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .child(self.render_summary(&found, &names, state, cx))
            .child(
                div()
                    .id("flow")
                    .flex_1()
                    .flex_basis(flow::LEAST_HEIGHT)
                    .min_h(flow::LEAST_HEIGHT)
                    .overflow_x_scroll()
                    .track_scroll(&self.steps_scrolled)
                    .child(
                        div()
                            .size_full()
                            .min_w(flow::least_width(steps))
                            .child(self.render_flow(&found, &names, state, cx)),
                    ),
            )
            .children(evidence)
            .into_any_element()
    }

    /// What is being looked at, in a sentence, and how many ids are left.
    fn render_summary(
        &self,
        found: &Found,
        names: &[String],
        state: &State,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let Found {
            narrowing, problem, ..
        } = found;
        let chosen = self.hunt.read(cx).chosen();
        let looked_at = looked_at(&narrowing.steps, chosen);
        let done = narrowing.steps.iter().rfind(|step| step.when.is_some());
        let left = done.map_or(narrowing.ids.len(), |step| step.left);
        let one = match chosen {
            Chosen::Id(key) => narrowing.id(key),
            Chosen::Latest | Chosen::Step(..) => None,
        };
        let (title, about) = match (one, looked_at) {
            (Some(id), _) => {
                let title = format!("{} {}, {}", id.bus.label(), id.id, name(state, id.key()));
                (title, words::story(id, names))
            }
            (None, Some(_)) if left == 0 => (
                "Nothing is left".into(),
                "No ID did what every test expected. A try may have gone wrong, or this may not be \
                 on the buses at all."
                    .into(),
            ),
            (None, Some(step)) if narrowing.empty.contains(&narrowing.steps[step].test) => (
                names[step].clone(),
                "Nothing in the car reacted to this, so it proves nothing. Try something else that \
                 does send a message."
                    .into(),
            ),
            (None, Some(step)) => {
                let step_of = narrowing.steps[step];
                let why = state.investigation.iter().find_map(|investigation| {
                    match &investigation.entry(step_of.test)?.what {
                        What::Test { why, .. } if !why.is_empty() => Some(why.clone()),
                        _ => None,
                    }
                });
                let about = why.unwrap_or_else(|| words::purpose(step_of.expects).into());
                (names[step].clone(), about)
            }
            (None, None) if narrowing.ids.is_empty() && !state.is_recording() => {
                ("Reading the recording".into(), String::new())
            }
            (None, None) => (
                "Each line is an ID".into(),
                "These are all the IDs heard so far. Every test rules some out, until only the one \
                 you are looking for is left."
                    .into(),
            ),
        };
        let about = problem.clone().unwrap_or(about);
        let again = looked_at.filter(|_| one.is_none()).and_then(|step| {
            let investigation = state.investigation.as_ref()?;
            if !investigation.is_recording() {
                return None;
            }
            self.render_again(narrowing.steps[step].test, investigation, cx)
        });
        h_flex()
            .flex_none()
            .items_start()
            .px_5()
            .pt_4()
            .gap_6()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_size(look::TITLE)
                            .font_semibold()
                            .truncate()
                            .child(title),
                    )
                    .child(div().max_w(rems(38.)).text_color(palette.text).child(about)),
            )
            .children(again)
            .child(
                v_flex()
                    .flex_none()
                    .items_end()
                    .child(
                        div()
                            .id("left")
                            .test_support()
                            .text_size(px(24.))
                            .line_height(px(28.))
                            .font_semibold()
                            .child(left.to_string()),
                    )
                    .child(div().text_color(palette.quiet).child(match done {
                        Some(_) => "still possible",
                        None => "heard",
                    })),
            )
    }

    fn render_flow(
        &self,
        found: &Found,
        names: &[String],
        state: &State,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let narrowing = &found.narrowing;
        let chosen = self.hunt.read(cx).chosen();
        let followed = self.pointed_at.or(match chosen {
            Chosen::Id(key) => Some(key),
            Chosen::Latest | Chosen::Step(..) => None,
        });
        let looked_at = looked_at(&narrowing.steps, chosen);
        let two = |name: AnyElement, below: String| {
            v_flex()
                .line_height(px(17.))
                .child(name)
                .child(div().truncate().text_color(palette.quiet).child(below))
        };
        let buses = Bus::ALL.into_iter().filter_map(|bus| {
            let count = narrowing.ids.iter().filter(|id| id.bus == bus).count();
            let name = div()
                .font_semibold()
                .text_color(palette.bus(bus))
                .child(bus.label());
            let label = two(name.into_any_element(), count.to_string());
            (count > 0).then(|| (bus, label.into_any_element()))
        });
        let steps = narrowing.steps.iter().zip(names).enumerate();
        let steps = steps.map(|(index, (step, name))| {
            let below = match step.when {
                Some(_) => format!("{} left", step.left),
                None => "waiting".into(),
            };
            let (test, number) = (step.test, step.number);
            let quiet = step.when.is_none();
            let name_of = div()
                .truncate()
                .font_semibold()
                .when(quiet, |this| this.text_color(palette.quiet))
                .child(name.clone());
            Button::new(("step", index))
                .ghost()
                .size_full()
                .px_1()
                .when(looked_at == Some(index), |this| this.bg(palette.selected))
                .accessibility_label(format!("{name}, {below}"))
                .child(
                    two(name_of.into_any_element(), below)
                        .w_full()
                        .min_w_0()
                        .text_center(),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.choose(Chosen::Step(test, number), cx);
                }))
                .into_any_element()
        });
        let steps: Vec<AnyElement> = steps.collect();
        let ruled_out = (0..narrowing.steps.len()).map(|step| {
            let (count, why) = words::ruled_out(narrowing, step);
            let label = div().size_full();
            if narrowing.steps[step].when.is_none() || count == 0 {
                return label.into_any_element();
            }
            let count = div().font_semibold().child(count.to_string());
            label
                .text_center()
                .text_xs()
                .child(two(count.into_any_element(), why.into()))
                .into_any_element()
        });
        let label = |key: Key| {
            let id = mono(cx).child(key.1.to_string());
            two(id.into_any_element(), name(state, key))
                .w_full()
                .min_w_0()
        };
        let left = narrowing.ids.iter().filter(|id| id.out.is_none());
        let left: Vec<Key> = left.map(|id| id.key()).collect();
        let named = if left.len() <= FEW { left } else { Vec::new() };
        let about = followed
            .filter(|key| !named.contains(key))
            .map(|key| label(key).into_any_element());
        let left = named.into_iter().map(|key| {
            let button = Button::new(SharedString::from(format!("left-{}-{}", key.0, key.1)))
                .ghost()
                .size_full()
                .px_2()
                .accessibility_label(format!("{} {}, still possible", key.0.label(), key.1))
                .child(label(key).text_left())
                .on_click(cx.listener(move |this, _, _, cx| this.choose(Chosen::Id(key), cx)));
            (key, button.into_any_element())
        });
        let labels = Labels {
            buses: buses.collect(),
            steps,
            ruled_out: ruled_out.collect(),
            left: left.collect(),
            about,
        };
        let page = cx.entity().downgrade();
        flow(
            Rc::new(narrowing.clone()),
            followed,
            looked_at,
            labels,
            move |pointed, _, cx| {
                let _ = page.update(cx, |this, cx| match pointed {
                    Pointed::At(key) if this.pointed_at == key => {}
                    Pointed::At(key) => {
                        this.pointed_at = key;
                        cx.notify();
                    }
                    Pointed::Chose(key) => this.choose(Chosen::Id(key), cx),
                });
            },
            cx,
        )
    }
}
