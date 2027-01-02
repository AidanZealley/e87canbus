//! Working something out together with an agent: what was asked, tried, noticed and learned.
//!
//! The engine owns all of it. This page holds only what has been typed and not yet sent.

pub mod words;

use std::collections::BTreeMap;
use std::path::PathBuf;

use cancraft_core::can::Frame;
use cancraft_engine::{
    Approved, Author, Command, Entry, EntryNumber, Investigation, InvestigationInfo, State, What,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Div, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px, rems,
};

use crate::bench::is_bench;
use crate::known::Key;
use crate::live::{Live, sentence};
use crate::look::{self, Look as _, Palette, button};
use crate::marking::Marking;
use crate::module::ChooseAccess;
use crate::problems::frames;
use crate::shell::dot;

pub struct Investigations {
    live: Entity<Live>,
    marking: Entity<Marking>,
    /// The project folder.
    project: PathBuf,
    title: Entity<InputState>,
    goal: Entity<InputState>,
    /// A note or finding being written.
    said: Entity<InputState>,
    /// What is being said back to each waiting request.
    replies: BTreeMap<EntryNumber, Entity<InputState>>,
    _subscriptions: Vec<Subscription>,
}

/// Asks for an id to be shown in Traffic.
pub struct OpenId(pub Key);

impl EventEmitter<OpenId> for Investigations {}
impl EventEmitter<ChooseAccess> for Investigations {}

/// Whether the page lists saved ones, which is where each is played and stopped.
pub fn lists_saved(state: &State) -> bool {
    state.investigation.is_none()
}

impl Investigations {
    pub fn new(
        live: Entity<Live>,
        marking: Entity<Marking>,
        project: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut input = |placeholder: &'static str| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let title = input("Name, such as DTC button");
        let goal = input("What you want to find out");
        let said = input("What you noticed. Write an id as kcan:0x316 to link it");
        let typed =
            |_: &mut Self, _: Entity<InputState>, event: &InputEvent, cx: &mut Context<_>| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            };
        let _subscriptions = vec![
            cx.subscribe(&title, typed),
            cx.subscribe(&said, typed),
            cx.observe(&marking, |_, _, cx| cx.notify()),
            cx.observe_in(&live, window, |this, _, window, cx| {
                this.match_replies(window, cx);
                cx.notify();
            }),
        ];
        let mut this = Self {
            live,
            marking,
            project,
            title,
            goal,
            said,
            replies: BTreeMap::new(),
            _subscriptions,
        };
        this.match_replies(window, cx);
        this
    }

    /// Keeps one reply box for each request that is waiting, and none for the rest.
    fn match_replies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.live.read(cx).state().clone();
        let investigation = state.investigation.as_ref();
        let waiting: Vec<EntryNumber> = investigation
            .into_iter()
            .flat_map(Investigation::unanswered)
            .map(|entry| entry.number)
            .collect();
        self.replies.retain(|number, _| waiting.contains(number));
        for number in waiting {
            self.replies.entry(number).or_insert_with(|| {
                cx.new(|cx| InputState::new(window, cx).placeholder("Anything to add"))
            });
        }
    }

    fn run(&self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.live
            .update(cx, |live, cx| live.attempt(command, window, cx));
    }

    /// Runs a command made from typed text, and clears the boxes only once it has worked.
    fn submit(
        &self,
        command: Command,
        typed: Vec<Entity<InputState>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = self.live.read(cx).run(command, cx);
        cx.spawn_in(window, async move |_, cx| {
            let result = task.await;
            let _ = cx.update(|window, cx| match result {
                Ok(_) => {
                    for input in typed {
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                }
                Err(error) => {
                    window.push_notification(Notification::error(sentence(&error)), cx);
                }
            });
        })
        .detach();
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = text(&self.title, cx);
        if !title.is_empty() {
            let goal = text(&self.goal, cx);
            let typed = vec![self.title.clone(), self.goal.clone()];
            self.submit(
                Command::StartInvestigation { title, goal },
                typed,
                window,
                cx,
            );
        }
    }

    fn answer(&self, entry: EntryNumber, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let reply = self.replies.get(&entry);
        let text = reply.map(|reply| text(reply, cx)).unwrap_or_default();
        self.run(Command::Answer { entry, yes, text }, window, cx);
    }

    fn take_back(&self, frame: Frame, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.live.read(cx).state().clone();
        let approved = state
            .investigation
            .iter()
            .flat_map(|investigation| &investigation.approved);
        let frames = approved.map(|it| it.frame).filter(|it| *it != frame);
        let frames = frames.collect();
        self.run(Command::Approve { frames }, window, cx);
    }

    fn render_closed(&self, state: &State, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        let ready = !text(&self.title, cx).is_empty();
        let past = state.investigations.iter();
        let past: Vec<_> = past.map(|it| self.render_past(it, state, cx)).collect();
        v_flex()
            .id("investigation-list")
            .size_full()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .p_5()
                    .gap_3()
                    .border_b_1()
                    .border_color(palette.line)
                    .child(
                        div()
                            .text_size(look::TITLE)
                            .font_medium()
                            .child("New investigation"),
                    )
                    .child(
                        div()
                            .text_color(palette.quiet)
                            .child("Records all traffic until you end it."),
                    )
                    .child(
                        h_flex()
                            .max_w(rems(56.))
                            .gap_2()
                            .child(
                                div()
                                    .w(rems(16.))
                                    .child(Input::new(&self.title).id("investigation-title")),
                            )
                            .child(div().flex_1().min_w_0().child(Input::new(&self.goal)))
                            .child(
                                Button::new("start-investigation")
                                    .primary()
                                    .label("Start")
                                    .disabled(!ready)
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.start(window, cx)),
                                    ),
                            ),
                    ),
            )
            .children((is_bench(state) && !past.is_empty()).then(|| self.render_playing(state, cx)))
            .children(past)
            .into_any_element()
    }

    /// What playing one does, and where, before anyone does it.
    fn render_playing(&self, state: &State, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = cx.palette();
        let some_left_out = state.plays_on().len() < 2;
        let choose = some_left_out.then(|| {
            button("choose-access")
                .label("Choose what may be sent")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ChooseAccess)))
        });
        h_flex()
            .id("plays-on")
            .test_support()
            .min_h(look::TOOLBAR)
            .px_5()
            .py_2()
            .gap_4()
            .border_b_1()
            .border_color(palette.line)
            .text_color(palette.text)
            .child(div().flex_1().min_w_0().child(words::plays_on(state)))
            .children(choose)
    }

    /// One that has ended.
    fn render_past(
        &self,
        investigation: &InvestigationInfo,
        state: &State,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.palette();
        let name = investigation.name.clone();
        let id = |control: &str| SharedString::from(format!("{control}-{name}"));
        let folder = self.project.join("investigations").join(&name);
        let playing = state.playing.as_ref();
        let playing = playing.filter(|it| it.investigation == name);
        let about = match playing {
            Some(playing) => {
                let length = words::length_us(investigation).filter(|it| *it > 0);
                let bar = length.map(|length| {
                    Progress::new(id("played"))
                        .w(px(200.))
                        .value(playing.position_us as f32 / length as f32 * 100.)
                        .accessibility_label("How much has been played")
                });
                h_flex()
                    .gap_3()
                    .children(bar)
                    // Its length is beside it already.
                    .child(words::minutes(playing.position_us))
            }
            None => div().truncate().child(investigation.goal.clone()),
        };
        let play = match playing {
            Some(_) => Some(button(id("stop")).label("Stop").on_click(
                cx.listener(|this, _, window, cx| this.run(Command::StopPlaying, window, cx)),
            )),
            None => is_bench(state).then(|| {
                let investigation = name.clone();
                button(id("play"))
                    .label("Play")
                    .disabled(state.plays_on().is_empty())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let investigation = investigation.clone();
                        this.run(Command::Play { investigation }, window, cx);
                    }))
            }),
        };
        h_flex()
            .min_h(px(58.))
            .px_5()
            .gap_4()
            .border_b_1()
            .border_color(palette.line)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_semibold()
                            .child(investigation.title.clone()),
                    )
                    .child(about.text_color(palette.quiet)),
            )
            .children(
                investigation
                    .practice
                    .then(|| div().text_color(palette.quiet).child("Practice car")),
            )
            .child(
                div()
                    .w_24()
                    .text_color(palette.quiet)
                    .child(words::day(investigation)),
            )
            .child(
                div()
                    .w_16()
                    .text_color(palette.text)
                    .child(words::length(investigation)),
            )
            // One width for both, so the columns stay put when it changes.
            .children(play.map(|play| play.w(px(46.))))
            .child(
                button(id("show"))
                    .label("Show files")
                    .on_click(move |_, _, cx| cx.reveal_path(&folder)),
            )
            .into_any_element()
    }

    /// What is wanted and known on the left, and everything in the order it happened on the right.
    fn render_open(
        &self,
        state: &State,
        investigation: &Investigation,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.palette();
        let trying = self.marking.read(cx).trying(investigation);
        let info = investigation.info.clone();
        let waiting: Vec<_> = investigation
            .unanswered()
            .map(|entry| self.render_request(entry, investigation, trying, state, cx))
            .collect();
        let findings = investigation.entries.iter().rev();
        let findings: Vec<_> = findings
            .filter_map(|entry| self.render_finding(entry, cx))
            .collect();
        let approved: Vec<_> = investigation
            .approved
            .iter()
            .enumerate()
            .map(|(index, it)| self.render_approved(index, it, state, cx))
            .collect();
        let count = investigation.entries.len();
        let activity = investigation.entries.iter().rev().enumerate();
        let activity: Vec<_> = activity
            .map(|(index, entry)| {
                render_activity(entry, investigation, index + 1 == count, palette)
                    .into_any_element()
            })
            .collect();
        let goal = match info.goal.as_str() {
            "" => info.title.clone(),
            goal => goal.to_owned(),
        };
        let main = v_flex()
            .id("investigation")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p_5()
            .gap_6()
            .child(
                v_flex()
                    .gap_3()
                    .child(
                        div()
                            .max_w(rems(40.))
                            .text_size(look::TITLE)
                            .font_medium()
                            .child(goal),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                button("invite-agent")
                                    .label("Copy agent prompt")
                                    .tooltip("Paste it into an agent in your terminal")
                                    .on_click(move |_, window, cx| {
                                        let prompt = words::invitation(&info);
                                        cx.write_to_clipboard(ClipboardItem::new_string(prompt));
                                        window.push_notification("Copied", cx);
                                    }),
                            )
                            .child(
                                button("end-investigation")
                                    .label("End investigation")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.run(Command::EndInvestigation, window, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .pl_1()
                                    .text_color(palette.quiet)
                                    .child(format!("{} recorded", frames(investigation.frames))),
                            ),
                    ),
            )
            .when(!waiting.is_empty(), |this| {
                this.child(section("Waiting for you", palette).children(waiting))
            })
            .child(self.render_writing(trying, cx))
            .when(!findings.is_empty(), |this| {
                this.child(section("Findings", palette).children(findings))
            })
            .when(!approved.is_empty(), |this| {
                this.child(section("The agent may send", palette).children(approved))
            });
        h_flex()
            .size_full()
            .items_stretch()
            .child(main)
            .child(
                v_flex()
                    .id("activity")
                    .flex_none()
                    .w(look::INSPECTOR)
                    .h_full()
                    .overflow_y_scroll()
                    .p_4()
                    .border_l_1()
                    .border_color(palette.line)
                    .child(section("Activity", palette).child(v_flex().children(activity))),
            )
            .into_any_element()
    }

    /// Where you write down what you noticed.
    fn render_writing(
        &self,
        trying: Option<EntryNumber>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let nothing = text(&self.said, cx).is_empty();
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(look::input(&self.said).id("said")),
                    )
                    .child(
                        button("add-note")
                            .label("Add note")
                            .disabled(nothing)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let text = text(&this.said, cx);
                                let typed = vec![this.said.clone()];
                                this.submit(Command::Note { text }, typed, window, cx);
                            })),
                    )
                    .child(
                        button("add-finding")
                            .label("Add finding")
                            .disabled(nothing)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let text = text(&this.said, cx);
                                let ids = words::ids_in(&text);
                                let typed = vec![this.said.clone()];
                                this.submit(Command::Finding { text, ids }, typed, window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.palette().quiet)
                    .child(match trying {
                        Some(ask) => format!("Hold M while you try request {ask}."),
                        None => "Hold M for as long as something lasts.".into(),
                    }),
            )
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
            ..
        } = &entry.what
        else {
            return div().into_any_element();
        };
        let palette = cx.palette();
        let number = entry.number;
        let id = |part: &str| SharedString::from(format!("{part}-{number}"));
        let permission = !asked.is_empty();
        let (yes, no) = if permission {
            ("Allow", "Refuse")
        } else {
            ("Done", "Could not")
        };
        let tries = investigation.tries_at(number).count();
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
            .children(frames)
            .when(permission, |this| {
                this.child(div().text_color(palette.quiet).child(
                    "Allowing lets the agent send exactly this until the investigation ends, and \
                     only while you have sending turned on.",
                ))
                .children(words::why_not_sent(state, asked).map(|why| div().child(why)))
            })
            .when(!permission, |this| {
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
            .child(
                h_flex()
                    .gap_2()
                    .children(self.replies.get(&number).map(|reply| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(look::input(reply).id(id("reply")))
                    }))
                    .child(button(id("no")).label(no).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.answer(number, false, window, cx);
                        },
                    )))
                    .child(button(id("yes")).primary().label(yes).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.answer(number, true, window, cx);
                        },
                    ))),
            )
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

    fn render_finding(&self, entry: &Entry, cx: &mut Context<Self>) -> Option<AnyElement> {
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
                    this.child(h_flex().flex_wrap().gap_2().children(links))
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
    palette: &Palette,
) -> impl IntoElement + use<> {
    let (did, said) = words::entry(entry);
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
                .child(div().font_medium().child(did))
                .when(!said.is_empty(), |this| {
                    this.child(div().text_color(palette.quiet).child(said))
                })
                .child(div().text_xs().text_color(palette.faint).child(format!(
                    "{}, {}",
                    words::author(entry.by),
                    words::clock(entry.at_us, &investigation.info)
                ))),
        )
}

fn text(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_owned()
}

fn mono(cx: &App) -> Div {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(look::MONO_TEXT)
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

impl Render for Investigations {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.live.read(cx).state().clone();
        div()
            .id("investigations")
            .test_support()
            .size_full()
            .child(match &state.investigation {
                Some(investigation) => self.render_open(&state, investigation, cx),
                None => self.render_closed(&state, cx),
            })
    }
}
