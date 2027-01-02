//! An open investigation: the search itself on the left, and everything between the person and the
//! agent on the right.

use std::rc::Rc;

use cancraft_core::can::{Bus, CanId};
use cancraft_core::catalogue::Confidence;
use cancraft_engine::narrow::Expects;
use cancraft_engine::{
    Agent, Approved, Author, Command, Countdown, Entry, EntryNumber, Investigation, Lasted,
    SavedInvestigation, State, What, now_us,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{
    Disableable as _, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, AnyElement, AppContext as _, ClipboardItem, Context, Div, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px, rems,
};

use super::evidence::name;
use super::flow::{self, FEW, Labels, Pointed, flow};
use super::hunt::{Chosen, Found, looked_at};
use super::words::Presence;
use super::{Investigations, OpenId, countdown, says_something_here, text, words};
use crate::functions::{self, Draft, lines_of, render_proposed};
use crate::inspector::mono;
use crate::known::Key;
use crate::look::{self, Look as _, Palette, button};
use crate::shell::dot;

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

    pub(super) fn write(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text = text(&self.said, cx);
        if !text.is_empty() {
            let typed = vec![self.said.clone()];
            self.submit(Command::Note { text }, typed, window, cx);
        }
    }

    pub(super) fn render_open(
        &self,
        state: &State,
        investigation: &Investigation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.palette();
        let counting = state
            .counting
            .and_then(|counting| self.render_countdown(counting, investigation, window, cx));
        let left = counting.unwrap_or_else(|| self.render_search(state, investigation, cx));
        h_flex()
            .size_full()
            .items_stretch()
            .child(left)
            .child(
                v_flex()
                    .id("together")
                    .flex_none()
                    .w(look::INSPECTOR)
                    .h_full()
                    .overflow_y_scroll()
                    .p_4()
                    .gap_5()
                    .border_l_1()
                    .border_color(palette.line)
                    .child(self.render_agent(state.agent, investigation, cx))
                    .children(self.render_between(state, investigation, cx)),
            )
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
            Chosen::Id(key) => narrowing.ids.iter().find(|id| (id.bus, id.id) == key),
            Chosen::Latest | Chosen::Step(..) => None,
        };
        let (title, about) = match (one, looked_at) {
            (Some(id), _) => {
                let title = format!("{} {}, {}", id.bus.label(), id.id, name(state, (id.bus, id.id)));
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
        let left: Vec<Key> = left.map(|id| (id.bus, id.id)).collect();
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

    /// Whether the agent will notice, and a way to write to it.
    fn render_agent(
        &self,
        agent: Agent,
        investigation: &Investigation,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let (presence, said) = words::agent(agent, now_us());
        let absent = presence == Presence::Absent;
        let colour = match presence {
            Presence::Listening => palette.good,
            Presence::Working => palette.text,
            Presence::Absent => palette.faint,
        };
        let info = investigation.info.clone();
        let nothing = text(&self.said, cx).is_empty();
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .min_h(look::BUTTON)
                    .child(dot(colour))
                    .child(div().flex_1().min_w_0().child(said))
                    .child(
                        button("invite-agent")
                            .when(absent, |this| this.primary())
                            .label("Copy prompt")
                            .tooltip("Paste it into an agent started in the project folder")
                            .on_click(move |_, window, cx| {
                                let prompt = words::invitation(&info);
                                cx.write_to_clipboard(ClipboardItem::new_string(prompt));
                                window.push_notification("Copied", cx);
                            }),
                    ),
            )
            .child(look::input(&self.said).id("said"))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        button("add-note")
                            .label("Send")
                            .disabled(nothing)
                            .on_click(cx.listener(|this, _, window, cx| this.write(window, cx))),
                    )
                    .child(
                        button("add-finding")
                            .label("Save as a finding")
                            .tooltip("Write an id as kcan:0x316 to link it")
                            .disabled(nothing)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let text = text(&this.said, cx);
                                let ids = words::ids_in(&text);
                                let typed = vec![this.said.clone()];
                                this.submit(Command::Finding { text, ids }, typed, window, cx);
                            })),
                    ),
            )
    }

    /// What is waiting, what was allowed and learned, and everything in the order it happened.
    fn render_between(
        &self,
        state: &State,
        investigation: &Investigation,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let palette = cx.palette();
        let trying = self.marking.read(cx).trying(investigation);
        let waiting: Vec<AnyElement> = investigation
            .unanswered()
            .map(|entry| self.render_request(entry, investigation, trying, state, cx))
            .collect();
        let approved: Vec<AnyElement> = investigation
            .approved
            .iter()
            .enumerate()
            .map(|(index, it)| self.render_approved(index, it, state, cx))
            .collect();
        let findings = investigation.entries.iter().rev();
        let findings: Vec<AnyElement> = findings
            .filter_map(|entry| self.render_finding(entry, state, investigation, cx))
            .collect();
        // A test of a request says no more than the request and its steps do.
        let is_request = |entry: &EntryNumber| {
            let entry = investigation.entry(*entry);
            entry.is_some_and(|entry| matches!(entry.what, What::Ask { .. }))
        };
        let activity = investigation
            .entries
            .iter()
            .rev()
            .filter(|entry| match &entry.what {
                What::Test { of, .. } => !of.iter().all(is_request),
                _ => true,
            });
        let activity = activity.map(|entry| {
            let last = entry.number == 1;
            let test = self.render_test(entry, investigation, cx);
            render_activity(entry, investigation, last, test, palette).into_any_element()
        });
        let activity: Vec<AnyElement> = activity.collect();
        let sections = [
            ("Waiting for you", waiting),
            ("The agent may send", approved),
            ("Findings", findings),
        ];
        let sections = sections.into_iter().filter(|(_, rows)| !rows.is_empty());
        let sections = sections.map(|(title, rows)| section(title, palette).children(rows));
        let activity = section("Activity", palette).child(v_flex().children(activity));
        sections.chain([activity]).collect()
    }

    fn render_request(
        &self,
        entry: &Entry,
        investigation: &Investigation,
        trying: Option<EntryNumber>,
        state: &State,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let What::Ask {
            text,
            frames: asked,
            action,
            countdown,
            ..
        } = &entry.what
        else {
            return div().into_any_element();
        };
        let palette = cx.palette();
        let number = entry.number;
        let id = |part: &str| SharedString::from(format!("{part}-{number}"));
        let permission = !asked.is_empty();
        let to_do = entry.what.is_to_do();
        let (yes, no) = match action {
            Some(_) => ("Save", "Do not save"),
            None if permission => ("Allow", "Refuse"),
            None => ("Done", "Could not"),
        };
        let tries = investigation.tries_at(number).count();
        let test = investigation.test_of(number);
        let why = test.map(|(_, why)| why).filter(|why| !why.is_empty());
        let why = why.map(|why| div().text_color(palette.text).child(why.to_owned()));
        let nothing_to_mark = test.is_some_and(|(expects, _)| expects == Expects::Quiet);
        // Marking even one by hand is a choice to do the rest that way too.
        let led = countdown.as_ref().filter(|_| tries == 0);
        let counting = state.counting.is_some_and(|it| it.ask == number);
        let plan = led.filter(|_| !counting).map(|countdown| {
            let plan = countdown::plan(countdown);
            let by_hand = match nothing_to_mark || countdown.leads() {
                true => "",
                false => " To mark it yourself instead, hold M each time.",
            };
            let text = format!("{plan}. Press Start, and the app says when.{by_hand}");
            div().text_color(palette.quiet).child(text)
        });
        let frames = asked.iter().map(|frame| {
            mono(cx)
                .text_color(palette.text)
                .child(words::frame(state, frame))
        });
        v_flex()
            .id(id("request"))
            .test_support()
            .p_3()
            .gap_2()
            .border_1()
            .border_color(palette.strong_line)
            .rounded(px(8.))
            .child(
                h_flex()
                    .items_start()
                    .gap_3()
                    .child(div().flex_1().min_w_0().font_semibold().child(text.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_color(palette.quiet)
                            .child(words::clock(entry.at_us, &investigation.info)),
                    ),
            )
            .children(why)
            .children(frames)
            .children(action.as_ref().map(|it| render_proposed(it, cx)))
            .when(permission, |this| {
                this.child(div().text_color(palette.quiet).child(
                    "Allowing lets the agent send exactly this until the investigation ends, and \
                     only while you have sending turned on.",
                ))
                .children(words::why_not_sent(state, asked).map(|why| div().child(why)))
            })
            .children(plan)
            .when(to_do && !nothing_to_mark && led.is_none(), |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .text_color(palette.quiet)
                        .child(match tries {
                            1 => "1 try marked".into(),
                            tries => format!("{tries} tries marked"),
                        })
                        .when(trying != Some(number), |this| {
                            this.child(
                                Button::new(id("try"))
                                    .ghost()
                                    .xsmall()
                                    .label("Mark tries for this")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.marking
                                            .update(cx, |marking, cx| marking.choose(number, cx));
                                    })),
                            )
                        }),
                )
            })
            .children((!counting).then(|| {
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .children(
                        self.replies
                            .get(&number)
                            .map(|reply| div().w_full().child(look::input(reply).id(id("reply")))),
                    )
                    .child(button(id("no")).label(no).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.answer(number, false, window, cx);
                        },
                    )))
                    .child(match led {
                        Some(_) => button(id("start"))
                            .primary()
                            .label("Start")
                            .disabled(state.counting.is_some())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.run(Command::StartCountdown { entry: number }, window, cx);
                            })),
                        None => button(id("yes")).primary().label(yes).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.answer(number, true, window, cx);
                            },
                        )),
                    })
            }))
            .into_any_element()
    }

    fn render_approved(
        &self,
        index: usize,
        approved: &Approved,
        state: &State,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let frame = approved.frame;
        let repeating = approved.every_ms.map(|ms| format!("Every {ms} ms"));
        h_flex()
            .gap_3()
            .child(
                mono(cx)
                    .flex_1()
                    .min_w_0()
                    .child(words::frame(state, &frame)),
            )
            .children(repeating)
            .child(
                button(("take-back", index))
                    .label("Take back")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.take_back(frame, window, cx);
                    })),
            )
            .into_any_element()
    }

    /// Ways to make a test of something that was marked without being asked for.
    fn render_test(
        &self,
        entry: &Entry,
        investigation: &Investigation,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let What::Marker {
            ask: None, lasted, ..
        } = entry.what
        else {
            return None;
        };
        let number = entry.number;
        if lasted == Lasted::Ongoing || investigation.test_of(number).is_some() {
            return None;
        }
        let test = |name: &str, label, tooltip, expects, cx: &mut Context<Self>| {
            button(SharedString::from(format!("{name}-{number}")))
                .label(label)
                .tooltip(tooltip)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let (of, why) = (vec![number], String::new());
                    this.run(Command::Test { expects, of, why }, window, cx);
                }))
        };
        let right = "This was what you are looking for, so the right ID changed";
        let wrong = "This was something else, so the right ID did not change";
        let buttons = h_flex()
            .gap_2()
            .pt_1()
            .child(test("as-try", "Use as a try", right, Expects::Change, cx))
            .child(test(
                "as-decoy",
                "Use as a decoy",
                wrong,
                Expects::NoChange,
                cx,
            ));
        Some(buttons.into_any_element())
    }

    /// Opens the form for a new function, with a press copied from the recording if there is one.
    fn make_function(
        &self,
        ids: Vec<CanId>,
        description: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(investigation) = &self.live.read(cx).state().investigation else {
            return;
        };
        let (name, title) = (&investigation.info.name, investigation.info.title.clone());
        let (name, project, live) = (name.clone(), self.project.clone(), self.live.clone());
        let from = name.clone();
        let copied = cx.background_spawn(async move {
            let recording = SavedInvestigation::read(&project, &from);
            let recording = recording.map_err(|error| error.to_string())?;
            let copied: Vec<_> = ids.iter().map(|id| recording.press(*id)).collect();
            let good = copied.iter().position(Result::is_ok).unwrap_or(0);
            copied.into_iter().nth(good).expect("there is an id")
        });
        cx.spawn_in(window, async move |_, cx| {
            let (steps, about) = match copied.await {
                Ok(press) => {
                    let about =
                        format!("Copied from a press in {title:?}, shortened to fit a button.");
                    (lines_of(&press.steps), about)
                }
                Err(why) => {
                    let about = format!("Nothing was copied from {title:?}: {why}.");
                    (String::new(), about)
                }
            };
            let draft = Draft {
                name: String::new(),
                description,
                confidence: Confidence::Likely,
                evidence: vec![name],
                steps,
                about: Some(about),
            };
            let _ = cx.update(|window, cx| functions::make(live, draft, window, cx));
        })
        .detach();
    }

    fn render_finding(
        &self,
        entry: &Entry,
        state: &State,
        investigation: &Investigation,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let What::Finding { text, ids } = &entry.what else {
            return None;
        };
        let palette = cx.palette();
        let number = entry.number;
        let links = ids.iter().enumerate().map(|(index, &key)| {
            button(SharedString::from(format!("open-{number}-{index}")))
                .child(
                    h_flex()
                        .gap_2()
                        .child(dot(palette.bus(key.0)))
                        .child(mono(cx).child(key.1.to_string())),
                )
                .accessibility_label(format!("Show {} {} in Traffic", key.0.label(), key.1))
                .tooltip("Show in Traffic")
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(OpenId(key))))
        });
        let links: Vec<_> = links.collect();
        // A pad is only on K-CAN, and a fake car says nothing about the real one.
        let (kcan, text_of) = (
            ids.iter().filter(|(bus, _)| *bus == Bus::Kcan),
            text.clone(),
        );
        let kcan: Vec<CanId> = kcan.map(|(_, id)| *id).collect();
        let allowed = says_something_here(state, investigation);
        let make = (allowed && !kcan.is_empty()).then(|| {
            button(SharedString::from(format!("make-function-{number}")))
                .ghost()
                .label("Make a function…")
                .tooltip("Let a button on a pad do this")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.make_function(kcan.clone(), text_of.clone(), window, cx);
                }))
        });
        Some(
            v_flex()
                .pb_3()
                .gap_2()
                .items_start()
                .border_b_1()
                .border_color(palette.line)
                .child(
                    div()
                        .max_w(rems(44.))
                        .text_color(palette.text)
                        .child(text.clone()),
                )
                .when(!links.is_empty(), |this| {
                    let row = h_flex().flex_wrap().gap_2();
                    this.child(row.children(links).children(make))
                })
                .into_any_element(),
        )
    }
}

/// One step on the line of everything that happened. What the person did is filled in.
fn render_activity(
    entry: &Entry,
    investigation: &Investigation,
    last: bool,
    test: Option<AnyElement>,
    palette: &Palette,
) -> impl IntoElement + use<> {
    let (did, said) = words::entry(entry, &investigation.info);
    h_flex()
        .items_stretch()
        .gap_3()
        .child(
            v_flex()
                .flex_none()
                .w_3()
                .items_center()
                .child(
                    div()
                        .flex_none()
                        .mt(px(6.))
                        .size(px(7.))
                        .rounded_full()
                        .map(|this| match entry.by {
                            Author::Person => this.bg(palette.ink),
                            Author::Agent | Author::Engine => {
                                this.border_1().border_color(palette.quiet)
                            }
                        }),
                )
                .when(!last, |this| {
                    this.child(div().flex_1().mt_1().w(px(1.)).bg(palette.strong_line))
                }),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .pb_4()
                .when(!did.is_empty(), |this| {
                    this.child(div().font_medium().child(did))
                })
                .when(!said.is_empty(), |this| {
                    let spoken = matches!(entry.what, What::Note { .. });
                    let colour = if spoken { palette.ink } else { palette.quiet };
                    this.child(div().text_color(colour).child(said))
                })
                .child(div().text_xs().text_color(palette.faint).child(format!(
                    "{}, {}",
                    words::author(entry.by),
                    words::clock(entry.at_us, &investigation.info)
                )))
                .children(test),
        )
}

fn section(title: &'static str, palette: &Palette) -> Div {
    v_flex().gap_3().child(
        div()
            .text_xs()
            .font_medium()
            .text_color(palette.quiet)
            .child(title),
    )
}
