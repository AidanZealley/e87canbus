//! Working something out together with an agent: what was asked, tried, noticed and learned.
//!
//! The engine owns all of it. This page holds only what has been typed and not yet sent.

mod countdown;
mod evidence;
mod flow;
mod hunt;
mod open;
mod target;
mod together;
pub mod words;

use std::collections::BTreeMap;
use std::path::PathBuf;

use cancraft_core::can::Frame;
use cancraft_core::catalogue::Signal;
use cancraft_engine::{
    CarKind, Command, Counting, EntryNumber, Investigation, InvestigationInfo, State,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{Disableable as _, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, point, px, rems,
};

use evidence::Moving;
use hunt::Arrived;
pub use hunt::Hunt;

use crate::known::Key;
use crate::live::{Live, is_bench, sentence};
use crate::look::{self, Look as _, button};
use crate::marking::Marking;
use crate::module::ChooseAccess;

pub struct Investigations {
    live: Entity<Live>,
    marking: Entity<Marking>,
    /// The project folder.
    project: PathBuf,
    title: Entity<InputState>,
    goal: Entity<InputState>,
    /// Something being written to the agent, or a finding.
    said: Entity<InputState>,
    /// What is being said back to each waiting request.
    replies: BTreeMap<EntryNumber, Entity<InputState>>,
    hunt: Entity<Hunt>,
    /// How far along the steps are, when they do not all fit.
    steps_scrolled: ScrollHandle,
    /// The line under the pointer.
    pointed_at: Option<Key>,
    /// A mark being dragged, which has not been said yet.
    moving: Option<Moving>,
    /// The countdown that `sound` belongs to, or that another window sounds for.
    counting: Option<Counting>,
    sound: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// Asks for an id to be shown in Traffic.
pub struct OpenId(pub Key);

/// Asks for a number that was found in an id to be saved.
pub struct SaveValue(pub Key, pub Signal);

impl EventEmitter<OpenId> for Investigations {}
impl EventEmitter<SaveValue> for Investigations {}
impl EventEmitter<ChooseAccess> for Investigations {}

/// Whether what is found in it may be saved. A fake car says nothing about the real one.
fn says_something_here(state: &State, investigation: &Investigation) -> bool {
    !state.car().is_real() || investigation.info.car.is_real()
}

/// Whether the page lists saved ones, which is where each is played and stopped.
pub fn lists_saved(state: &State) -> bool {
    state.investigation.is_none()
}

impl Investigations {
    pub fn new(
        live: Entity<Live>,
        marking: Entity<Marking>,
        hunt: Entity<Hunt>,
        project: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut input = |placeholder: &'static str| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let title = input("Name, such as DTC button");
        let goal = input("What you want to find out");
        let said = input("Write to the agent");
        let typed =
            |_: &mut Self, _: Entity<InputState>, event: &InputEvent, cx: &mut Context<_>| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            };
        let _subscriptions = vec![
            cx.subscribe(&title, typed),
            cx.subscribe_in(&said, window, |this, _, event, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.write(window, cx),
                _ => {}
            }),
            cx.observe(&hunt, |_, _, cx| cx.notify()),
            cx.subscribe(&hunt, |this, _, _: &Arrived, _| {
                // As far as it goes, which is where the latest is.
                this.steps_scrolled.set_offset(point(-Pixels::MAX, px(0.)));
            }),
            cx.observe(&marking, |_, _, cx| cx.notify()),
            cx.observe_in(&live, window, |this, _, window, cx| {
                this.match_replies(window, cx);
                this.match_sound(window, cx);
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
            hunt,
            steps_scrolled: ScrollHandle::new(),
            pointed_at: None,
            moving: None,
            counting: None,
            sound: None,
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

    /// Runs a command made from typed text. The boxes are emptied at once, so it cannot be sent
    /// twice, and get their text back if it fails.
    fn submit(
        &self,
        command: Command,
        typed: Vec<Entity<InputState>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = self.live.read(cx).run(command, cx);
        let typed = typed.into_iter().map(|input| {
            let text = input.read(cx).value();
            input.update(cx, |input, cx| input.set_value("", window, cx));
            (input, text)
        });
        let typed: Vec<_> = typed.collect();
        cx.spawn_in(window, async move |_, cx| {
            let Err(error) = task.await else { return };
            let _ = cx.update(|window, cx| {
                window.push_notification(Notification::error(sentence(&error)), cx);
                for (input, text) in typed {
                    // Something else may have been typed since.
                    if input.read(cx).value().is_empty() {
                        input.update(cx, |input, cx| input.set_value(text, window, cx));
                    }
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
        let playing = state.playing();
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
        let reopens = name.clone();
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
                match investigation.car {
                    CarKind::Real => None,
                    CarKind::Fake => Some("Fake car"),
                    CarKind::Practice => Some("Practice car"),
                }
                .map(|car| div().text_color(palette.quiet).child(car)),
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
                button(id("open"))
                    .label("Open")
                    .tooltip("Look through it again, by yourself or with an agent")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let investigation = reopens.clone();
                        this.run(Command::Reopen { investigation }, window, cx);
                    })),
            )
            .child(
                button(id("show"))
                    .label("Show files")
                    .on_click(move |_, _, cx| cx.reveal_path(&folder)),
            )
            .into_any_element()
    }
}

fn text(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_owned()
}

impl Render for Investigations {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.live.read(cx).state().clone();
        div()
            .id("investigations")
            .test_support()
            .size_full()
            .child(match &state.investigation {
                Some(investigation) => self.render_open(&state, investigation, window, cx),
                None => self.render_closed(&state, cx),
            })
    }
}
