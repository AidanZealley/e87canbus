//! Working something out together with an agent: what was asked, tried, noticed and learned.
//!
//! The engine owns all of it. This page holds only what has been typed and not yet sent.

mod words;

use std::collections::BTreeMap;
use std::path::PathBuf;

use e87_core::can::Frame;
use e87_engine::{Approved, Command, Entry, EntryNumber, Session, State, What};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::form::{field, v_form};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Div, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, rems,
};

use crate::known::Key;
use crate::live::{Live, sentence};
use crate::marking::{HeldBy, Marking};
use crate::problems::frames;

pub struct Sessions {
    live: Entity<Live>,
    marking: Entity<Marking>,
    /// The e87canbus folder.
    project: PathBuf,
    title: Entity<InputState>,
    goal: Entity<InputState>,
    /// A note or finding being written.
    said: Entity<InputState>,
    /// What is being said back to each waiting request.
    replies: BTreeMap<EntryNumber, Entity<InputState>>,
    _subscriptions: Vec<Subscription>,
}

/// Asks for an id to be shown in the sniffer.
pub struct OpenId(pub Key);

impl EventEmitter<OpenId> for Sessions {}

impl Sessions {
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
        let title = input("DTC button");
        let goal = input("Which message turns DSC off");
        let said = input("What you noticed. Name an id as kcan:0x316 to link it");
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
        let session = state.session.as_ref();
        let waiting: Vec<EntryNumber> = session
            .into_iter()
            .flat_map(Session::unanswered)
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
            self.submit(Command::StartSession { title, goal }, typed, window, cx);
        }
    }

    fn answer(&self, entry: EntryNumber, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let reply = self.replies.get(&entry);
        let text = reply.map(|reply| text(reply, cx)).unwrap_or_default();
        self.run(Command::Answer { entry, yes, text }, window, cx);
    }

    fn take_back(&self, frame: Frame, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.live.read(cx).state().clone();
        let approved = state.session.iter().flat_map(|session| &session.approved);
        let frames = approved.map(|it| it.frame).filter(|it| *it != frame);
        let frames = frames.collect();
        self.run(Command::Approve { frames }, window, cx);
    }

    fn render_closed(&self, state: &State, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let ready = !text(&self.title, cx).is_empty();
        let past = state.sessions.iter().map(|session| {
            let folder = self.project.join("sessions").join(&session.name);
            h_flex()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(session.title.clone()),
                )
                .child(div().text_color(muted).child(session.name.clone()))
                .child(
                    Button::new(SharedString::from(format!("show-{}", session.name)))
                        .ghost()
                        .xsmall()
                        .label("Show files")
                        .on_click(move |_, _, cx| cx.reveal_path(&folder)),
                )
        });
        v_flex()
            .gap_6()
            .child(
                v_form()
                    .max_w(rems(28.))
                    .child(
                        field()
                            .label("New session")
                            .description("Records all traffic until you end it.")
                            .child(Input::new(&self.title).id("session-title")),
                    )
                    .child(
                        field()
                            .label("What you want to find out")
                            .child(Input::new(&self.goal)),
                    )
                    .footer(
                        Button::new("start-session")
                            .primary()
                            .label("Start session")
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
                    ),
            )
            .when(!state.sessions.is_empty(), |this| {
                this.child(section("Earlier sessions").children(past))
            })
            .into_any_element()
    }

    fn render_open(&self, state: &State, session: &Session, cx: &mut Context<Self>) -> AnyElement {
        let marking = self.marking.read(cx);
        let held = marking.is_held();
        let trying = marking.trying(session);
        let muted = cx.theme().muted_foreground;
        let info = session.info.clone();
        let waiting: Vec<_> = session
            .unanswered()
            .map(|entry| self.render_request(entry, session, trying, state, cx))
            .collect();
        let approved: Vec<_> = session
            .approved
            .iter()
            .enumerate()
            .map(|(index, it)| self.render_approved(index, it, state, cx))
            .collect();
        let entries: Vec<_> = session
            .entries
            .iter()
            .rev()
            .map(|entry| self.render_entry(entry, session, cx))
            .collect();
        let said = text(&self.said, cx);
        let goal = match info.goal.as_str() {
            "" => None,
            goal => Some(goal.to_owned()),
        };
        v_flex()
            .gap_6()
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_semibold()
                                    .child(info.title.clone()),
                            )
                            .child(
                                Button::new("invite-agent")
                                    .small()
                                    .outline()
                                    .label("Copy agent prompt")
                                    .tooltip("Paste it into an agent in your terminal")
                                    .on_click(move |_, window, cx| {
                                        let prompt = words::invitation(&info);
                                        cx.write_to_clipboard(ClipboardItem::new_string(prompt));
                                        window.push_notification("Copied", cx);
                                    }),
                            )
                            .child(
                                Button::new("end-session")
                                    .small()
                                    .outline()
                                    .label("End session")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.run(Command::EndSession, window, cx);
                                    })),
                            ),
                    )
                    .children(goal)
                    .child(
                        div()
                            .text_color(muted)
                            .child(format!("{} recorded", frames(session.frames))),
                    ),
            )
            .when(!waiting.is_empty(), |this| {
                this.child(section("Waiting for you").children(waiting))
            })
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        Button::new("mark")
                            .outline()
                            .label(if held { "Stop marking" } else { "Mark" })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.marking.update(cx, |marking, cx| {
                                    if marking.is_held() {
                                        marking.release(HeldBy::Click, cx);
                                    } else {
                                        marking.press(HeldBy::Click, window, cx);
                                    }
                                });
                            })),
                    )
                    .child(div().text_color(muted).child(match trying {
                        Some(ask) => format!("Or hold M while you try request {ask}"),
                        None => "Or hold M for as long as something lasts".into(),
                    })),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.said).id("said")),
                    )
                    .child(
                        Button::new("add-note")
                            .outline()
                            .label("Add note")
                            .disabled(said.is_empty())
                            .on_click(cx.listener(|this, _, window, cx| {
                                let text = text(&this.said, cx);
                                let typed = vec![this.said.clone()];
                                this.submit(Command::Note { text }, typed, window, cx);
                            })),
                    )
                    .child(
                        Button::new("add-finding")
                            .outline()
                            .label("Add finding")
                            .disabled(said.is_empty())
                            .on_click(cx.listener(|this, _, window, cx| {
                                let text = text(&this.said, cx);
                                let ids = words::ids_in(&text);
                                let typed = vec![this.said.clone()];
                                this.submit(Command::Finding { text, ids }, typed, window, cx);
                            })),
                    ),
            )
            .when(!approved.is_empty(), |this| {
                this.child(section("The agent may send").children(approved))
            })
            .when(!entries.is_empty(), |this| {
                this.child(section("So far, newest first").children(entries))
            })
            .into_any_element()
    }

    fn render_request(
        &self,
        entry: &Entry,
        session: &Session,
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
        let number = entry.number;
        let id = |part: &str| SharedString::from(format!("{part}-{number}"));
        let muted = cx.theme().muted_foreground;
        let permission = !asked.is_empty();
        let (yes, no) = if permission {
            ("Allow", "Refuse")
        } else {
            ("Done", "Could not")
        };
        let tries = session.tries_at(number).count();
        let frames = asked.iter().map(|frame| {
            div()
                .font_family(cx.theme().mono_font_family.clone())
                .child(words::frame(state, frame))
        });
        v_flex()
            .id(id("request"))
            .test_support()
            .p_3()
            .gap_2()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .child(
                h_flex()
                    .justify_between()
                    .text_color(muted)
                    .child(format!("Request {number}"))
                    .child(words::clock(entry.at_us, &session.info)),
            )
            .child(text.clone())
            .children(frames)
            .when(permission, |this| {
                this.child(div().text_color(muted).child(
                    "Allowing lets the agent send exactly this until the session ends, and only \
                     while you have sending turned on.",
                ))
                .children(words::why_not_sent(state, asked).map(|why| div().child(why)))
            })
            .when(!permission, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .text_color(muted)
                        .child(match tries {
                            1 => "1 try marked".into(),
                            tries => format!("{tries} tries marked"),
                        })
                        .when(trying != Some(number), |this| {
                            this.child(
                                Button::new(id("try"))
                                    .xsmall()
                                    .outline()
                                    .label("Mark tries for this")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.marking
                                            .update(cx, |marking, cx| marking.choose(number, cx));
                                    })),
                            )
                        }),
                )
            })
            .children(
                self.replies
                    .get(&number)
                    .map(|reply| Input::new(reply).id(id("reply")).small()),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(id("yes"))
                            .small()
                            .primary()
                            .label(yes)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.answer(number, true, window, cx);
                            })),
                    )
                    .child(Button::new(id("no")).small().outline().label(no).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.answer(number, false, window, cx);
                        }),
                    )),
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
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(cx.theme().mono_font_family.clone())
                    .child(words::frame(state, &frame)),
            )
            .children(repeating)
            .child(
                Button::new(("take-back", index))
                    .xsmall()
                    .outline()
                    .label("Take back")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.take_back(frame, window, cx);
                    })),
            )
            .into_any_element()
    }

    fn render_entry(&self, entry: &Entry, session: &Session, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let finding = matches!(entry.what, What::Finding { .. });
        let ids = match &entry.what {
            What::Finding { ids, .. } => ids.as_slice(),
            _ => &[],
        };
        let number = entry.number;
        let links = ids.iter().enumerate().map(|(index, &key)| {
            Button::new(SharedString::from(format!("open-{number}-{index}")))
                .xsmall()
                .outline()
                .label(format!("{} {}", key.0.label(), key.1))
                .tooltip("Show in the sniffer")
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(OpenId(key))))
        });
        h_flex()
            .items_start()
            .gap_3()
            .child(
                div()
                    .flex_none()
                    .w_8()
                    .text_color(muted)
                    .child(number.to_string()),
            )
            .child(
                div()
                    .flex_none()
                    .w_16()
                    .text_color(muted)
                    .child(words::clock(entry.at_us, &session.info)),
            )
            .child(
                div()
                    .flex_none()
                    .w_12()
                    .text_color(muted)
                    .child(words::author(entry.by)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .items_start()
                    .child(
                        div()
                            .when(finding, |this| this.font_medium())
                            .child(words::entry(entry)),
                    )
                    .children((!ids.is_empty()).then(|| h_flex().gap_1().children(links))),
            )
            .into_any_element()
    }
}

fn text(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_owned()
}

fn section(title: &'static str) -> Div {
    v_flex().gap_2().child(div().font_medium().child(title))
}

impl Render for Sessions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.live.read(cx).state().clone();
        v_flex()
            .id("sessions")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .text_sm()
            .child(match &state.session {
                Some(session) => self.render_open(&state, session, cx),
                None => self.render_closed(&state, cx),
            })
    }
}
