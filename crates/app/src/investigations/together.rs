//! The right of an open investigation: everything between the person and the agent.

use cancraft_core::can::{Bus, CanId};
use cancraft_core::catalogue::Confidence;
use cancraft_engine::narrow::Expects;
use cancraft_engine::{
    Agent, Approved, Author, Command, Entry, EntryNumber, Investigation, Lasted,
    SavedInvestigation, State, What, now_us,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    Disableable as _, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, Div, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px, rems,
};

use super::words::Presence;
use super::{Investigations, OpenId, countdown, says_something_here, text, words};
use crate::functions::{self, Draft, lines_of, render_proposed};
use crate::inspector::mono;
use crate::look::{self, Look as _, Palette, button};
use crate::shell::dot;

impl Investigations {
    pub(super) fn render_together(
        &self,
        state: &State,
        investigation: &Investigation,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        v_flex()
            .id("together")
            .flex_none()
            .w(look::INSPECTOR)
            .h_full()
            .overflow_y_scroll()
            .p_4()
            .gap_5()
            .border_l_1()
            .border_color(cx.palette().line)
            .child(self.render_agent(state.agent, investigation, cx))
            .children(self.render_between(state, investigation, cx))
    }

    pub(super) fn write(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text = text(&self.said, cx);
        if !text.is_empty() {
            let typed = vec![self.said.clone()];
            self.submit(Command::Note { text }, typed, window, cx);
        }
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
        let name = investigation.info.name.clone();
        let title = investigation.info.title.clone();
        let live = self.live.clone();
        let project = self.project.clone();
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
        let kcan = ids.iter().filter(|(bus, _)| *bus == Bus::Kcan);
        let kcan: Vec<CanId> = kcan.map(|(_, id)| *id).collect();
        let description = text.clone();
        let allowed = says_something_here(state, investigation);
        let make = (allowed && !kcan.is_empty()).then(|| {
            button(SharedString::from(format!("make-function-{number}")))
                .ghost()
                .label("Make a function…")
                .tooltip("Let a button on a pad do this")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.make_function(kcan.clone(), description.clone(), window, cx);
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
