use std::collections::BTreeSet;
use std::hash::{BuildHasher, RandomState};
use std::io::ErrorKind;
use std::sync::Arc;
use std::time::Duration;

use cancraft_core::action::{Sequence, WHILE_STABILITY_CONTROL_WORKS};
use cancraft_core::can::{Access, Bus, Frame, TimedFrame};
use cancraft_core::catalogue::{Actions, ActionsError, CarAction, Confidence, Messages};
use cancraft_core::fake_car::{Controls, Looks};
use cancraft_core::hub::{BusStatus, FASTEST_REPEAT_MS, FromHub, HubRole, RepeatingFrame, ToHub};
use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::module::{Value, is_module_id};
use cancraft_core::profile::{ProfileError, Profiles};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::{MissedTickBehavior, interval};

use crate::clock::now_us;
use crate::countdown::Counting;
use crate::fake_car::FakeCar;
use crate::investigation::{
    Answer, Author, CarKind, EntryNumber, Investigation, InvestigationInfo, Lasted, What,
    folder_name,
};
use crate::link::{Link, LinkEvent};
use crate::modules::{Conversations, Happened, Module, ModuleRequest, ModuleStatus};
use crate::playback::Playback;
use crate::project::Project;
use crate::recording::{self, Recording, SavedInvestigation};
use crate::state::{Agent, Connection, HubInfo, Playing, StandIn, State, Trace};
use crate::{Command, CommandError, Done, Engine, Reply, Request};

const NOT_RECORDING: &str = "this investigation has ended, so nothing more can be tried";
const TRACE_REFRESH: Duration = Duration::from_millis(33);

pub fn start(project: Project, attended: bool) -> Engine {
    let investigations = recording::list(&project.investigations()).unwrap_or_else(|error| {
        eprintln!("could not list investigations: {error}");
        Vec::new()
    });
    let (requests, inbox) = mpsc::channel(64);
    let (state, state_view) = watch::channel(Arc::new(State {
        client: client_name(),
        messages: project.messages.clone(),
        units: project.units.clone(),
        actions: project.actions.clone(),
        profiles: project.profiles.clone(),
        definitions: project.definitions.clone(),
        attended,
        investigations,
        ..State::default()
    }));
    let (trace, trace_view) = watch::channel(Arc::default());
    let (frames, _) = broadcast::channel(1024);
    let (looks, looks_view) = watch::channel(None);
    let engine = Engine {
        speaker: Author::Person,
        requests,
        state: state_view,
        trace: trace_view,
        frames: Some(frames.downgrade()),
        looks: Some(looks_view),
    };
    let agent = project.claim.serve(&engine).unwrap_or_else(|error| {
        eprintln!("cancraft cannot join: {error}");
        watch::channel(Agent::NeverSeen).1
    });
    let definitions = project.definitions.clone().into();
    let actor = Actor {
        modules: Conversations::new(definitions, project.firmware(), state.subscribe()),
        project,
        agent,
        recording: None,
        link: None,
        latest: Trace::default(),
        trace_changed: false,
        hub_repeats: Vec::new(),
        voice: Voice::Nobody,
        state,
        trace,
        frames,
        looks,
    };
    tokio::spawn(actor.run(inbox));
    engine
}

/// Why the hub would refuse to send this, if it would.
fn why_not(state: &State, frame: &Frame) -> Option<String> {
    let (bus, id) = (frame.bus, frame.id);
    let access = state.access(bus);
    if state.may_send(bus, id) {
        None
    } else if access.permits(id) {
        let bus = bus.label();
        Some(format!("another computer on this hub has {bus}"))
    } else {
        let bus = bus.label();
        Some(format!("{bus} is at {access:?}, which does not allow {id}"))
    }
}

/// Whether something else is already speaking for the car. It never uses our modules' own ids, so
/// those can still be repeated.
fn is_played_over(state: &State, frame: &Frame) -> bool {
    state.stand_in != StandIn::Nobody && !is_module_id(frame.id)
}

/// Different for every engine, so each can tell whether the hub means it or another laptop.
fn client_name() -> String {
    format!("cancraft {:04x}", RandomState::new().hash_one(()) as u16)
}

struct Actor {
    project: Project,
    /// Written by whoever lets agents in. [`State`] holds a copy.
    agent: watch::Receiver<Agent>,
    /// The open investigation, which may have ended long ago. [`State`] holds a copy of what it says.
    recording: Option<Recording>,
    link: Option<(Link, mpsc::Receiver<LinkEvent>)>,
    modules: Conversations,
    latest: Trace,
    trace_changed: bool,
    /// What the hub was last told to repeat. Empty for a new connection.
    hub_repeats: Vec<RepeatingFrame>,
    /// [`State`] says the same for others to read.
    voice: Voice,
    state: watch::Sender<Arc<State>>,
    trace: watch::Sender<Arc<Trace>>,
    frames: broadcast::Sender<Arc<[TimedFrame]>>,
    looks: watch::Sender<Option<Looks>>,
}

/// What speaks for the car. Dropping it stops it.
enum Voice {
    Nobody,
    Recording(Playback),
    FakeCar(Box<FakeCar>),
}

/// How what speaks for the car is getting on.
enum Spoke {
    /// How far into the recording it is, in microseconds.
    Recording(u64),
    FakeCar(Box<Looks>),
    Ended,
}

impl Voice {
    async fn next(&mut self) -> Spoke {
        match self {
            Self::Nobody => std::future::pending().await,
            Self::Recording(playback) => {
                let position = playback.progress().await;
                position.map_or(Spoke::Ended, Spoke::Recording)
            }
            Self::FakeCar(car) => {
                let looks = car.step().await;
                looks.map_or(Spoke::Ended, |looks| Spoke::FakeCar(Box::new(looks)))
            }
        }
    }

    /// Where it speaks.
    fn buses(&self) -> Option<&BTreeSet<Bus>> {
        match self {
            Self::Nobody => None,
            Self::Recording(playback) => Some(&playback.buses),
            Self::FakeCar(car) => Some(&car.buses),
        }
    }
}

impl Actor {
    async fn run(mut self, mut inbox: mpsc::Receiver<Request>) {
        let mut refresh = interval(TRACE_REFRESH);
        refresh.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            let over = self.countdown_over();
            tokio::select! {
                request = inbox.recv() => {
                    let Some(request) = request else { return };
                    self.handle(request);
                }
                happened = self.modules.next() => self.module_did(happened),
                Some(event) = next_event(&mut self.link) => self.heard(event),
                counted = counted(over) => self.finish_countdown(counted),
                spoke = self.voice.next() => self.spoke(spoke),
                Ok(()) = self.agent.changed() => {
                    let agent = *self.agent.borrow_and_update();
                    self.change(|state| state.agent = agent);
                }
                _ = refresh.tick() => self.refresh(),
            }
            self.update_repeats();
            self.check_countdown();
            self.check_voice();
        }
    }

    /// The one place where commands arrive, so nothing an agent asks for skips the check.
    fn handle(&mut self, Request { command, by, reply }: Request) {
        let allowed = match by {
            Author::Agent => self.check_agent_may(&command),
            Author::Person | Author::Engine => Ok(()),
        };
        let result = match (allowed, command) {
            (Err(refused), _) => Err(refused),
            (Ok(()), Command::Module { address, request }) => {
                return self.ask_module(address, request, reply);
            }
            (Ok(()), command) => self.obey(command, by),
        };
        // The caller may have stopped waiting, which is fine.
        let _ = reply.send(result);
    }

    fn obey(&mut self, command: Command, by: Author) -> Result<Done, CommandError> {
        let at_us = now_us();
        match command {
            Command::Connect { address } => {
                self.forget_hub("switching to another");
                let client = self.state.borrow().client.clone();
                self.link = Some(Link::open(address.clone(), client));
                self.change(|state| {
                    state.connection = Connection::Connecting {
                        address,
                        problem: None,
                    };
                });
                Ok(Done::Done)
            }
            Command::Disconnect => {
                self.link = None;
                self.forget_hub("disconnected on request");
                self.change(|state| state.connection = Connection::Disconnected);
                Ok(Done::Done)
            }
            Command::SetAccess { bus, access } => self.ask(ToHub::SetAccess { bus, access }),
            Command::Send { frames } => self.ask(ToHub::Send { frames }),
            Command::SetRepeating { frames } => self.set_repeating(frames, by),
            Command::Play { investigation } => self.play(investigation),
            Command::StartFakeCar { controls } => self.start_fake_car(controls),
            Command::WorkFakeCar { controls } => match &mut self.voice {
                Voice::FakeCar(car) => {
                    car.controls = controls;
                    Ok(Done::Done)
                }
                _ => Err(CommandError::Failed("the fake car is not running".into())),
            },
            Command::StopPlaying => {
                self.fall_silent();
                Ok(Done::Done)
            }
            Command::SaveMessage { message } => {
                self.check_evidence(&message.evidence)?;
                self.edit_messages(|messages| messages.upsert(message))
            }
            Command::RemoveMessage { bus, id } => {
                self.edit_messages(|messages| messages.remove(bus, id))
            }
            Command::SaveAction { action } => self.save_action(action),
            Command::RemoveAction { key } => {
                let using = self.state.borrow().profiles.using(&key).join(", ");
                if !using.is_empty() {
                    return Err(CommandError::Failed(format!("still used by {using}")));
                }
                self.edit_actions(|actions| actions.remove(&key))
            }
            Command::AddProfile { profile } => {
                let mut wanted = profile.buttons.iter();
                wanted.try_for_each(|it| self.check_action(&it.action))?;
                self.edit_profiles(|profiles| profiles.add(profile))
            }
            Command::RenameProfile { from, to } => {
                self.edit_profiles(|profiles| profiles.rename(&from, &to))
            }
            Command::SetProfileButton { profile, button } => {
                self.check_action(&button.action)?;
                self.edit_profiles(|profiles| profiles.place(&profile, button))
            }
            Command::ClearProfileButton { profile, number } => {
                self.edit_profiles(|profiles| profiles.clear(&profile, number))
            }
            Command::RemoveProfile { name } => self.edit_profiles(|profiles| {
                profiles.remove(&name);
                Ok(())
            }),
            Command::UseUsb { on } => {
                self.modules.use_usb(on);
                self.change(|state| {
                    state.usb = on;
                    if !on {
                        state.modules.retain(|address, _| is_can(address));
                    }
                });
                Ok(Done::Done)
            }
            Command::StartInvestigation { title, goal } => {
                self.start_investigation(title, goal, at_us)
            }
            Command::EndInvestigation => self.end_investigation(at_us),
            Command::Reopen { investigation } => self.reopen(&investigation),
            Command::Mark {
                label,
                ask,
                ongoing,
            } => {
                if self.state.borrow().counting.is_some() {
                    let reason = "the countdown marks this by itself";
                    return Err(CommandError::Failed(reason.into()));
                }
                self.while_recording(|investigation| {
                    if let Some(ask) = ask {
                        investigation.check_ask(ask)?;
                    }
                    let lasted = if ongoing {
                        Lasted::Ongoing
                    } else {
                        Lasted::Moment
                    };
                    let marker = What::Marker { label, ask, lasted };
                    Ok(Done::Added(investigation.add(at_us, by, marker)))
                })
            }
            Command::EndMark { entry } => self.in_investigation(|investigation| {
                investigation.end_marker(entry, at_us)?;
                Ok(Done::Done)
            }),
            Command::MarkAt { label, when } => self.in_investigation(|investigation| {
                investigation.check_recorded(at_us, when)?;
                let lasted = Lasted::Until(when.until_us);
                let marker = What::Marker {
                    label,
                    ask: None,
                    lasted,
                };
                Ok(Done::Added(investigation.add(when.from_us, by, marker)))
            }),
            Command::MoveMark { entry, when } => self.in_investigation(|investigation| {
                Ok(Done::Added(
                    investigation.move_marker(at_us, by, entry, when)?,
                ))
            }),
            Command::Note { text } => self.add_entry(at_us, by, What::Note { text }),
            Command::Finding { text, ids } => {
                self.add_entry(at_us, by, What::Finding { text, ids })
            }
            Command::Ask {
                text,
                frames,
                expects,
                why,
                countdown,
            } => {
                check_sendable(&frames)?;
                if let Some(countdown) = &countdown {
                    countdown.check().map_err(CommandError::Failed)?;
                    if !frames.is_empty() {
                        let reason = "permission to send needs no countdown";
                        return Err(CommandError::Failed(reason.into()));
                    }
                }
                if !self.state.borrow().attended {
                    return Err(CommandError::NoOneThere);
                }
                let question = frames.is_empty() && expects.is_none() && countdown.is_none();
                let ask = What::Ask {
                    text,
                    frames,
                    action: None,
                    countdown,
                    answer: None,
                };
                self.in_investigation(|investigation| {
                    if !question && !investigation.is_recording() {
                        return Err(format!("{NOT_RECORDING}. Questions are fine"));
                    }
                    let of = investigation.add(at_us, by, ask);
                    if let Some(expects) = expects {
                        investigation.test(at_us, by, expects, vec![of], why)?;
                    }
                    Ok(Done::Added(of))
                })
            }
            Command::Propose { text, action } => {
                self.check_proposal(&action)?;
                let ask = What::Ask {
                    text,
                    frames: Vec::new(),
                    action: Some(Box::new(action)),
                    countdown: None,
                    answer: None,
                };
                self.add_entry(at_us, by, ask)
            }
            Command::StartCountdown { entry } => self.start_countdown(entry, at_us),
            Command::StopCountdown => {
                self.change(|state| state.counting = None);
                Ok(Done::Done)
            }
            Command::Again { entry } => self.while_recording(|investigation| {
                Ok(Done::Added(investigation.again(entry, at_us, by)?))
            }),
            Command::Test { expects, of, why } => self.in_investigation(|investigation| {
                let number = investigation.test(at_us, by, expects, of, why)?;
                Ok(Done::Added(number))
            }),
            Command::Answer { entry, yes, text } => {
                let open = self.recording.as_ref().map(Recording::investigation);
                let proposed = open.and_then(|it| it.proposed(entry)).filter(|_| yes);
                // Saved first, so that one that cannot be is still waiting to be answered.
                if let Some(action) = proposed.cloned() {
                    self.check_is_new(&action)?;
                    self.save_action(action)?;
                }
                self.in_investigation(|investigation| {
                    investigation.answer(entry, Answer { at_us, yes, text })?;
                    Ok(Done::Done)
                })
            }
            Command::Approve { frames } => {
                check_sendable(&frames)?;
                self.while_recording(|investigation| {
                    investigation.approve(frames);
                    Ok(Done::Done)
                })
            }
            Command::Highlight { ids } => {
                self.change(|state| state.highlights = ids);
                Ok(Done::Done)
            }
            Command::Module { .. } => unreachable!("answered by the module's own task"),
        }
    }

    fn ask_module(&mut self, address: ModuleAddress, request: ModuleRequest, reply: Reply) {
        if is_can(&address) && !self.state.borrow().reaches_modules() {
            let _ = reply.send(Err(CommandError::NeedsAccess));
            return;
        }
        let real = !is_can(&address) || self.is_on_a_bench();
        if real && self.was_found_in_a_fake(&request) {
            let reason = "this was found in a fake car, and that pad is a real one";
            let _ = reply.send(Err(CommandError::NotAllowed(reason.into())));
            return;
        }
        self.modules.ask(address, request, reply);
    }

    fn is_on_a_bench(&self) -> bool {
        matches!(&self.state.borrow().connection,
            Connection::Connected { hub, .. } if hub.role == HubRole::Bench)
    }

    /// Whether this would make a button do what is only thought to work because a fake car did it. What
    /// is saved about the real one may still be put on a pad, except while practising, as the real
    /// one's ids mean something else there.
    fn was_found_in_a_fake(&self, request: &ModuleRequest) -> bool {
        let sent = sent_to_the_car(request);
        let saved = |sequence: &&Sequence| {
            let mut actions = self.project.actions.actions.iter();
            actions.any(|it| it.action.sequence == **sequence)
        };
        match self.state.borrow().car() {
            CarKind::Real => false,
            CarKind::Fake => !sent.iter().all(saved),
            CarKind::Practice => !sent.is_empty(),
        }
    }

    fn module_did(&mut self, happened: Happened) {
        match happened {
            Happened::Said(address, event) => {
                let mut finished = None;
                self.change(|state| {
                    if let Some(module) = state.modules.get_mut(&address) {
                        finished = module.apply(event);
                    }
                });
                if let Some((reply, result)) = finished {
                    let _ = reply.send(result.map(|()| Done::Done));
                }
            }
            Happened::Ports(now) => {
                let added = self.modules.match_ports(&now);
                self.change(|state| {
                    state
                        .modules
                        .retain(|address, _| is_can(address) || now.contains(address));
                });
                for address in added {
                    self.add_module(address);
                }
            }
        }
    }

    fn add_module(&self, address: ModuleAddress) {
        self.change(|state| {
            let module = Module::new(ModuleStatus::Asking);
            state.modules.insert(address, module);
        });
    }

    /// An agent never raises access, and sends only what a person approved. The hub still checks
    /// access when the frames reach it.
    fn check_agent_may(&self, command: &Command) -> Result<(), CommandError> {
        let refuse = |reason: String| Err(CommandError::NotAllowed(reason));
        let state = self.state.borrow();
        let approved = |frame: &Frame| {
            let investigation = state.investigation.as_ref();
            investigation.is_some_and(|investigation| investigation.has_approved(frame))
        };
        let frames: Vec<&Frame> = match command {
            Command::SetAccess { access, .. } if *access > Access::Listen => {
                return refuse("only a person can raise access, in the app".into());
            }
            Command::Answer { .. } | Command::Approve { .. } => {
                return refuse("only a person can answer or approve, in the app".into());
            }
            Command::StartCountdown { .. } | Command::Again { .. } => {
                return refuse("only the person knows when they are ready, in the app".into());
            }
            Command::Play { .. } => {
                return refuse("only a person can play a recording, in the app".into());
            }
            Command::SaveAction { .. } | Command::RemoveAction { .. } => {
                return refuse("only a person can change what buttons can do, in the app".into());
            }
            Command::AddProfile { .. }
            | Command::RenameProfile { .. }
            | Command::SetProfileButton { .. }
            | Command::ClearProfileButton { .. }
            | Command::RemoveProfile { .. } => {
                return refuse("only a person can change a profile, in the app".into());
            }
            Command::StartFakeCar { .. } | Command::WorkFakeCar { .. } => {
                return refuse("only a person can drive the fake car, in the app".into());
            }
            Command::UseUsb { .. } => {
                return refuse("only a person can use USB boards, in the app".into());
            }
            Command::Send { frames } => frames.iter().collect(),
            Command::SetRepeating { frames } => frames.iter().map(|it| &it.frame).collect(),
            Command::Module { request, .. } if request.changes_the_module() => {
                return refuse("only a person can change a module, in the app".into());
            }
            // Listed one by one so that a new command does not compile until someone decides.
            Command::Connect { .. }
            | Command::Disconnect
            | Command::SetAccess { .. }
            | Command::StopPlaying
            | Command::SaveMessage { .. }
            | Command::RemoveMessage { .. }
            | Command::Module { .. }
            | Command::StartInvestigation { .. }
            | Command::EndInvestigation
            | Command::Reopen { .. }
            | Command::Mark { .. }
            | Command::EndMark { .. }
            | Command::MarkAt { .. }
            | Command::MoveMark { .. }
            | Command::Note { .. }
            | Command::Finding { .. }
            | Command::Ask { .. }
            | Command::Propose { .. }
            | Command::StopCountdown
            | Command::Test { .. }
            | Command::Highlight { .. } => return Ok(()),
        };
        for frame in frames {
            if !approved(frame) {
                return refuse(format!(
                    "{}:{}#{} has not been approved by the person",
                    frame.bus, frame.id, frame.data
                ));
            }
            if let Some(reason) = why_not(&state, frame) {
                return refuse(reason);
            }
        }
        Ok(())
    }

    fn set_repeating(
        &mut self,
        frames: Vec<RepeatingFrame>,
        by: Author,
    ) -> Result<Done, CommandError> {
        {
            let state = self.state.borrow();
            let Connection::Connected { hub, .. } = &state.connection else {
                return Err(CommandError::NotConnected);
            };
            let refuse = |reason: String| Err(CommandError::Failed(reason));
            if hub.role == HubRole::Car && !frames.is_empty() {
                return refuse("a hub in the car never repeats frames".into());
            }
            if frames.iter().any(|it| it.every_ms < FASTEST_REPEAT_MS) {
                return refuse(format!(
                    "frames repeat every {FASTEST_REPEAT_MS} ms at most"
                ));
            }
            if let Some(reason) = frames.iter().find_map(|it| why_not(&state, &it.frame)) {
                return refuse(reason);
            }
            if frames.iter().any(|it| is_played_over(&state, &it.frame)) {
                return refuse("something else is speaking for the car".into());
            }
            // Two of one message would tell a module two things at once.
            let others = match by {
                Author::Agent => state.repeating.clone(),
                Author::Person | Author::Engine => {
                    let open = state.investigation.iter();
                    open.flat_map(Investigation::repeats).collect()
                }
            };
            let id = |it: &RepeatingFrame| (it.frame.bus, it.frame.id);
            let mut taken = frames.iter().map(id);
            if let Some((_, id)) = taken.find(|mine| others.iter().any(|it| id(it) == *mine)) {
                let who = match by {
                    Author::Agent => "the person",
                    Author::Person | Author::Engine => "an agent",
                };
                return refuse(format!("{who} is already repeating {id}"));
            }
        }
        if by == Author::Agent {
            return self.in_investigation(|investigation| {
                investigation.repeat(&frames);
                Ok(Done::Done)
            });
        }
        self.change(|state| state.repeating = frames);
        Ok(Done::Done)
    }

    /// Brings the hub's repeats into line with the state, which is the only record of what should
    /// be repeating. Repeats end with access, as they do in the hub, and when something else
    /// starts speaking for the car. None resume by themselves afterwards.
    fn update_repeats(&mut self) {
        let state = self.state.borrow().clone();
        let allowed = |it: &RepeatingFrame| {
            state.may_send(it.frame.bus, it.frame.id) && !is_played_over(&state, &it.frame)
        };
        let wanted = state.repeats();
        let (kept, ended): (Vec<_>, Vec<_>) = wanted.into_iter().partition(allowed);
        if !ended.is_empty() {
            self.change(|state| state.repeating.retain(allowed));
            let still = self.in_investigation(|investigation| {
                let agents: Vec<_> = investigation.repeats().filter(allowed).collect();
                investigation.repeat(&agents);
                Ok(())
            });
            if let Err(error @ CommandError::Failed(_)) = still {
                eprintln!("could not save that a repeat ended: {error}");
            }
        }
        if kept != self.hub_repeats {
            let frames = kept.clone();
            if self.ask(ToHub::SetRepeating { frames }).is_ok() {
                self.hub_repeats = kept;
            }
        }
    }

    /// Where something may start to speak for the car, and how it reaches the hub.
    fn can_speak(&self) -> Result<(BTreeSet<Bus>, mpsc::Sender<ToHub>), CommandError> {
        let failed = |reason: &str| Err(CommandError::Failed(reason.into()));
        let state = self.state.borrow();
        let (Connection::Connected { hub, .. }, Some((link, _))) = (&state.connection, &self.link)
        else {
            return Err(CommandError::NotConnected);
        };
        if hub.role == HubRole::Car {
            return failed("nothing speaks for the car through a hub in the car");
        }
        let buses = state.plays_on();
        if buses.is_empty() {
            return failed("allow sending the car's messages on a bus first");
        }
        Ok((buses, link.requests()))
    }

    fn play(&mut self, investigation: String) -> Result<Done, CommandError> {
        let (buses, hub) = self.can_speak()?;
        let playback = SavedInvestigation::read(self.project.root(), &investigation)
            .and_then(|recording| Playback::start(&recording, buses, hub))
            .map_err(|error| CommandError::Failed(error.to_string()))?;
        self.fall_silent();
        self.voice = Voice::Recording(playback);
        self.change(|state| {
            state.stand_in = StandIn::Recording(Playing {
                investigation,
                position_us: 0,
            });
        });
        Ok(Done::Done)
    }

    fn start_fake_car(&mut self, controls: Controls) -> Result<Done, CommandError> {
        let (buses, hub) = self.can_speak()?;
        if !self.is_on_a_bench() {
            return Err(CommandError::Failed("this hub has a car of its own".into()));
        }
        self.fall_silent();
        let car = FakeCar::start(controls, buses, hub);
        self.voice = Voice::FakeCar(Box::new(car));
        self.change(|state| state.stand_in = StandIn::FakeCar);
        self.now_from(CarKind::Fake);
        self.note("The fake car started speaking for the car".into());
        Ok(Done::Done)
    }

    fn spoke(&mut self, spoke: Spoke) {
        match spoke {
            Spoke::Recording(now) => self.change(|state| {
                if let StandIn::Recording(playing) = &mut state.stand_in {
                    playing.position_us = now;
                }
            }),
            Spoke::FakeCar(looks) => drop(self.looks.send_replace(Some(*looks))),
            Spoke::Ended => self.fall_silent(),
        }
    }

    /// Nothing speaks for the car from now on, if anything did.
    fn fall_silent(&mut self) {
        let before = std::mem::replace(&mut self.voice, Voice::Nobody);
        if matches!(before, Voice::Nobody) {
            return;
        }
        self.change(|state| state.stand_in = StandIn::Nobody);
        if matches!(before, Voice::FakeCar(_)) {
            self.looks.send_replace(None);
            self.note("The fake car stopped".into());
            // Anything found meanwhile was only about that one.
            self.change(|state| {
                state.messages = self.project.messages.clone();
                state.actions = self.project.actions.clone();
            });
        }
    }

    /// Whatever speaks for the car stops with the access it started with, including when the hub
    /// goes away or another computer takes the bus. It never resumes by itself.
    fn check_voice(&mut self) {
        let allowed = self.state.borrow().plays_on();
        if self.voice.buses().is_some_and(|it| !it.is_subset(&allowed)) {
            self.fall_silent();
        }
    }

    fn start_countdown(&mut self, ask: EntryNumber, at_us: u64) -> Result<Done, CommandError> {
        {
            let state = self.state.borrow();
            let failed = |reason: String| Err(CommandError::Failed(reason));
            let Some(investigation) = &state.investigation else {
                return Err(CommandError::NoInvestigation);
            };
            if !matches!(state.connection, Connection::Connected { .. }) {
                return Err(CommandError::NotConnected);
            }
            if !investigation.is_recording() {
                return failed(NOT_RECORDING.into());
            }
            if state.counting.is_some() {
                return failed("a countdown is already under way".into());
            }
            if investigation.is_marking() {
                return failed("something is already being marked".into());
            }
            if investigation.countdown(ask).is_none() {
                return failed(format!("request {ask} has no countdown to start"));
            }
        }
        let started_us = at_us;
        self.change(|state| state.counting = Some(Counting { ask, started_us }));
        Ok(Done::Done)
    }

    /// The countdown under way, and when it is over.
    fn countdown_over(&self) -> Option<(Counting, u64)> {
        let state = self.state.borrow();
        let counting = state.counting?;
        let plan = state.investigation.as_ref()?.countdown(counting.ask)?;
        Some((counting, counting.started_us + plan.length_us()))
    }

    fn finish_countdown(&mut self, counting: Counting) {
        let saved = self.in_investigation(|investigation| investigation.finish(counting));
        if let Err(error) = saved {
            eprintln!("could not save what the countdown marked: {error}");
        }
        // Last, so whoever waits for it to be over finds what it marked.
        self.change(|state| state.counting = None);
    }

    /// A countdown is over once its request has been answered, its investigation has ended or there
    /// is nothing to hear.
    fn check_countdown(&mut self) {
        let connected = matches!(self.state.borrow().connection, Connection::Connected { .. });
        let counting = self.state.borrow().counting.is_some();
        if counting && (!connected || self.countdown_over().is_none()) {
            self.change(|state| state.counting = None);
        }
    }

    fn start_investigation(
        &mut self,
        title: String,
        goal: String,
        at_us: u64,
    ) -> Result<Done, CommandError> {
        self.leave_ended()?;
        let date = jiff::Zoned::now().date().to_string();
        let first_choice = folder_name(&date, &title);
        let mut info = InvestigationInfo {
            name: first_choice.clone(),
            title,
            goal,
            started_us: at_us,
            ended_us: None,
            car: self.state.borrow().car(),
        };
        let mut attempt = 1;
        let recording = loop {
            match Recording::start(&self.project.investigations(), info.clone()) {
                Ok(recording) => break recording,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    attempt += 1;
                    info.name = format!("{first_choice}-{attempt}");
                }
                Err(error) => return Err(CommandError::Failed(error.to_string())),
            }
        };
        self.recording = Some(recording);
        self.change(|state| state.investigations.insert(0, info));
        let source = match &self.state.borrow().connection {
            Connection::Connected { hub, .. } => hub.to_string(),
            _ => "nothing yet: no hub is connected".into(),
        };
        self.note(format!("Recording from {source}"));
        Ok(Done::Done)
    }

    /// Ends one that is being recorded. One that was opened again is only closed.
    fn end_investigation(&mut self, at_us: u64) -> Result<Done, CommandError> {
        let ended = self.in_investigation(|investigation| {
            if investigation.is_recording() {
                investigation.end(at_us);
            }
            Ok(investigation.info.clone())
        })?;
        self.recording = None;
        self.change(|state| state.investigation = None);
        self.list(ended);
        Ok(Done::Done)
    }

    fn reopen(&mut self, name: &str) -> Result<Done, CommandError> {
        let saved = |state: &State| state.investigations.iter().any(|it| it.name == name);
        if !saved(&self.state.borrow()) {
            return Err(CommandError::Failed(format!(
                "there is no investigation called {name:?}"
            )));
        }
        self.leave_ended()?;
        let recording = Recording::reopen(self.project.root(), name);
        let recording = recording.map_err(|error| CommandError::Failed(error.to_string()))?;
        let info = recording.investigation().info.clone();
        self.recording = Some(recording);
        self.publish_investigation();
        self.list(info);
        Ok(Done::Done)
    }

    /// Makes room for another investigation, unless one is being recorded.
    fn leave_ended(&mut self) -> Result<(), CommandError> {
        match &self.recording {
            Some(open) if self.is_recording() => {
                let problem = format!("end {:?} first", open.investigation().info.title);
                Err(CommandError::Failed(problem))
            }
            Some(_) => self.end_investigation(now_us()).map(drop),
            None => Ok(()),
        }
    }

    /// Brings the list of investigations up to date with one of them.
    fn list(&self, info: InvestigationInfo) {
        self.change(|state| {
            let mut saved = state.investigations.iter_mut();
            if let Some(saved) = saved.find(|it| it.name == info.name) {
                *saved = info;
            }
        });
    }

    fn add_entry(&mut self, at_us: u64, by: Author, what: What) -> Result<Done, CommandError> {
        self.in_investigation(|investigation| Ok(Done::Added(investigation.add(at_us, by, what))))
    }

    /// Changes the open investigation, or leaves it untouched when `edit` or saving fails.
    fn in_investigation<T>(
        &mut self,
        edit: impl FnOnce(&mut Investigation) -> Result<T, String>,
    ) -> Result<T, CommandError> {
        let recording = self
            .recording
            .as_mut()
            .ok_or(CommandError::NoInvestigation)?;
        let result = recording.edit(edit).map_err(CommandError::Failed)?;
        self.publish_investigation();
        Ok(result)
    }

    fn is_recording(&self) -> bool {
        let open = self.recording.as_ref();
        open.is_some_and(|open| open.investigation().is_recording())
    }

    /// For what makes sense only while the car is being recorded.
    fn while_recording<T>(
        &mut self,
        edit: impl FnOnce(&mut Investigation) -> Result<T, String>,
    ) -> Result<T, CommandError> {
        self.in_investigation(|investigation| match investigation.is_recording() {
            true => edit(investigation),
            false => Err(NOT_RECORDING.into()),
        })
    }

    fn publish_investigation(&self) {
        let investigation = self.recording.as_ref().map(|it| it.investigation().clone());
        self.change(|state| state.investigation = investigation);
    }

    /// The open investigation is recording this kind of car from now on.
    fn now_from(&mut self, car: CarKind) {
        if car.is_real() || !self.is_recording() {
            return;
        }
        let marked = self.in_investigation(|investigation| {
            investigation.info.car = investigation.info.car.max(car);
            Ok(investigation.info.clone())
        });
        match marked {
            Ok(info) => self.list(info),
            Err(CommandError::NoInvestigation) => {}
            Err(error) => eprintln!("could not say that this is a fake car: {error}"),
        }
    }

    /// Notes something the engine noticed, when it is about what is being recorded.
    fn note(&mut self, text: String) {
        if !self.is_recording() {
            return;
        }
        match self.add_entry(now_us(), Author::Engine, What::Note { text }) {
            Ok(_) | Err(CommandError::NoInvestigation) => {}
            Err(error) => eprintln!("could not add a note: {error}"),
        }
    }

    fn ask(&mut self, request: ToHub) -> Result<Done, CommandError> {
        let connected = matches!(self.state.borrow().connection, Connection::Connected { .. });
        let Some((link, _)) = self.link.as_ref().filter(|_| connected) else {
            return Err(CommandError::NotConnected);
        };
        link.send(request).map_err(CommandError::Failed)?;
        self.change(|state| state.refusal = None);
        Ok(Done::Done)
    }

    /// Saves first, so what is shown is always what is on disk.
    fn edit_messages(&mut self, edit: impl FnOnce(&mut Messages)) -> Result<Done, CommandError> {
        let mut messages = self.state.borrow().messages.clone();
        edit(&mut messages);
        if self.is_about_the_car()? {
            self.project
                .save_messages(messages.clone())
                .map_err(|error| CommandError::Failed(error.to_string()))?;
        }
        self.change(|state| state.messages = messages);
        Ok(Done::Done)
    }

    fn save_action(&mut self, action: CarAction) -> Result<Done, CommandError> {
        let refuse = |error: ActionsError| CommandError::Failed(error.to_string());
        action.validate().map_err(refuse)?;
        self.check_evidence(&action.evidence)?;
        self.edit_actions(|actions| actions.upsert(action))
    }

    /// Refuses at once what could not be saved later, or what is not an agent's to decide.
    fn check_proposal(&self, action: &CarAction) -> Result<(), CommandError> {
        let refuse = |reason: String| Err(CommandError::Failed(reason));
        if let Err(error) = action.validate() {
            return refuse(error.to_string());
        }
        if action.confidence == Confidence::Confirmed {
            return refuse("only a person can say that it works from a button".into());
        }
        if action.action.sequence.blocked_when != Some(WHILE_STABILITY_CONTROL_WORKS) {
            return refuse(
                "it has to check stability control first, which only a person can leave out".into(),
            );
        }
        self.check_is_new(action)?;
        self.check_evidence(&action.evidence)?;
        self.is_about_the_car()?;
        match self.state.borrow().attended {
            true => Ok(()),
            false => Err(CommandError::NoOneThere),
        }
    }

    /// A proposal never replaces what a button can already do.
    fn check_is_new(&self, action: &CarAction) -> Result<(), CommandError> {
        match self.state.borrow().actions.get(action.key()) {
            Some(other) if other != action => Err(CommandError::Failed(format!(
                "{:?} is already the key of {:?}",
                action.key(),
                other.action.name
            ))),
            _ => Ok(()),
        }
    }

    /// Saves first, and apart from a fake car's, as for messages.
    fn edit_actions(&mut self, edit: impl FnOnce(&mut Actions)) -> Result<Done, CommandError> {
        let mut actions = self.state.borrow().actions.clone();
        edit(&mut actions);
        if self.is_about_the_car()? {
            self.project
                .save_actions(actions.clone())
                .map_err(|error| CommandError::Failed(error.to_string()))?;
        }
        self.change(|state| state.actions = actions);
        Ok(Done::Done)
    }

    /// Whether what a person says now belongs in the files. What is found in a fake car must never
    /// end up among what is known about the real one, even when it is looked through later.
    fn is_about_the_car(&self) -> Result<bool, CommandError> {
        if !self.state.borrow().car().is_real() {
            return Ok(false);
        }
        let open = self.recording.as_ref().map(Recording::investigation);
        if open.is_some_and(|it| !it.info.car.is_real()) {
            let reason = "the open investigation is of a fake car, so close it first";
            return Err(CommandError::Failed(reason.into()));
        }
        Ok(true)
    }

    /// Saves first, and apart from a practice car's. A profile only names functions that are already
    /// known, so it says nothing about whatever investigation is open.
    fn edit_profiles(
        &mut self,
        edit: impl FnOnce(&mut Profiles) -> Result<(), ProfileError>,
    ) -> Result<Done, CommandError> {
        let mut profiles = self.state.borrow().profiles.clone();
        edit(&mut profiles).map_err(|error| CommandError::Failed(error.to_string()))?;
        if self.state.borrow().car() != CarKind::Practice {
            self.project
                .save_profiles(profiles.clone())
                .map_err(|error| CommandError::Failed(error.to_string()))?;
        }
        self.change(|state| state.profiles = profiles);
        Ok(Done::Done)
    }

    fn check_action(&self, key: &str) -> Result<(), CommandError> {
        let state = self.state.borrow();
        let refuse = |reason: String| Err(CommandError::Failed(reason));
        if !state.button_actions().any(|it| it.key == key) {
            return refuse(format!("there is no function {key:?}"));
        }
        let only_here =
            || state.actions.get(key).is_some() && self.project.actions.get(key).is_none();
        if state.car() == CarKind::Fake && only_here() {
            return refuse(format!(
                "{key:?} was found in a fake car, so no profile can use it"
            ));
        }
        Ok(())
    }

    /// A recording of a fake car says nothing about the real one, whichever is connected now.
    fn check_evidence(&self, evidence: &[String]) -> Result<(), CommandError> {
        let state = self.state.borrow();
        let fake = |it: &&InvestigationInfo| !it.car.is_real() && evidence.contains(&it.name);
        match state.investigations.iter().find(fake) {
            Some(it) if state.car().is_real() => Err(CommandError::Failed(format!(
                "{:?} was a fake car, so it is no evidence about the real one",
                it.title
            ))),
            _ => Ok(()),
        }
    }

    fn heard(&mut self, event: LinkEvent) {
        match event {
            LinkEvent::Lost(problem) => {
                self.forget_hub(&problem);
                self.change(|state| {
                    if let Connection::Connecting { address, .. }
                    | Connection::Connected { address, .. } = &state.connection
                    {
                        state.connection = Connection::Connecting {
                            address: address.clone(),
                            problem: Some(problem),
                        };
                    }
                });
            }
            LinkEvent::Heard(FromHub::Welcome {
                version,
                name,
                role,
                ..
            }) => {
                let hub = HubInfo {
                    name,
                    version,
                    role,
                };
                self.note(format!("Recording from {hub}"));
                self.now_from(role.into());
                self.change(|state| {
                    if role == HubRole::Practice {
                        (state.messages, state.units) = Default::default();
                        (state.actions, state.profiles) = Default::default();
                    }
                    if let Connection::Connecting { address, .. } = &state.connection {
                        state.connection = Connection::Connected {
                            address: address.clone(),
                            hub,
                            buses: Vec::new(),
                        };
                    }
                });
            }
            LinkEvent::Heard(FromHub::Buses { buses }) => self.heard_status(buses),
            LinkEvent::Heard(FromHub::Refused { reason }) => {
                self.change(|state| state.refusal = Some(reason));
            }
            LinkEvent::Heard(FromHub::Frames { frames }) => self.record(frames),
            LinkEvent::Heard(FromHub::Pong) => {}
        }
    }

    /// Arrives about once a second, which is also how often the investigation's counts are shown.
    fn heard_status(&mut self, latest: Vec<BusStatus>) {
        let mut lost = Vec::new();
        let mut changed = Vec::new();
        self.change(|state| {
            if let Connection::Connected { buses, .. } = &mut state.connection {
                for (before, now) in buses.iter().zip(&latest) {
                    let more = now.dropped.saturating_sub(before.dropped);
                    if more > 0 {
                        lost.push((now.bus, more));
                    }
                    if now.access != before.access {
                        changed.push((now.bus, now.access));
                    }
                }
                *buses = latest;
            }
        });
        let frames = lost.iter().map(|(_, frames)| frames).sum();
        let new_trouble = self.recording.as_mut().is_some_and(|it| it.lost(frames));
        if new_trouble {
            let buses: Vec<_> = lost.iter().map(|(bus, _)| bus.label()).collect();
            self.note(format!("Started losing frames on {}", buses.join(" and ")));
        }
        for (bus, access) in changed {
            // The hub restarts the bus to change it, and hears nothing meanwhile.
            self.note(format!(
                "{} changed to {access:?}. Frames may be missing for a moment",
                bus.label()
            ));
        }
        self.publish_investigation();
    }

    fn record(&mut self, frames: Vec<TimedFrame>) {
        if let Some(recording) = &mut self.recording {
            recording.record(&frames);
        }
        if let Voice::FakeCar(car) = &mut self.voice {
            car.hear(&frames);
        }
        for frame in &frames {
            self.latest.record(*frame);
            if let Some((link, _)) = &self.link
                && let Some(address) = self.modules.hear(frame, &link.requests())
            {
                self.add_module(address);
            }
        }
        self.trace_changed = true;
        // Nobody has to be listening.
        let _ = self.frames.send(frames.into());
    }

    fn refresh(&mut self) {
        if self.trace_changed {
            self.trace.send_replace(Arc::new(self.latest.clone()));
            self.trace_changed = false;
        }
    }

    /// Live values from one hub must never be shown as another's.
    fn forget_hub(&mut self, why: &str) {
        let connected = matches!(self.state.borrow().connection, Connection::Connected { .. });
        if connected {
            self.note(format!(
                "Lost the hub: {why}. Nothing is recorded until it returns"
            ));
        }
        self.latest = Trace::default();
        self.trace_changed = true;
        self.modules.forget_hub();
        self.hub_repeats.clear();
        self.change(|state| {
            state.modules.retain(|address, _| !is_can(address));
            state.refusal = None;
            state.messages = self.project.messages.clone();
            state.units = self.project.units.clone();
            state.actions = self.project.actions.clone();
            state.profiles = self.project.profiles.clone();
        });
    }

    fn change(&self, edit: impl FnOnce(&mut State)) {
        self.state.send_modify(|state| edit(Arc::make_mut(state)));
    }
}

/// What this gives buttons to send that is not for one of our own modules.
fn sent_to_the_car(request: &ModuleRequest) -> Vec<&Sequence> {
    let values: Vec<&Value> = match request {
        ModuleRequest::Try { value, .. } => vec![value],
        ModuleRequest::SaveTogether { values } => values.iter().map(|(_, value)| value).collect(),
        _ => Vec::new(),
    };
    let sequences = values.into_iter().filter_map(|value| match value {
        Value::Button(Some(button)) => Some(&button.sequence),
        _ => None,
    });
    let to_the_car = |it: &&Sequence| it.steps.iter().any(|step| !is_module_id(step.id));
    sequences.filter(to_the_car).collect()
}

fn is_can(address: &ModuleAddress) -> bool {
    matches!(address, ModuleAddress::Can(_))
}

/// Refuses early what the hub would never send, so nobody is asked to approve it.
fn check_sendable(frames: &[Frame]) -> Result<(), CommandError> {
    match frames
        .iter()
        .find(|frame| !frame.bus.highest_access().permits(frame.id))
    {
        Some(frame) => Err(CommandError::Failed(format!(
            "{} is read-only",
            frame.bus.label()
        ))),
        None => Ok(()),
    }
}

/// Waits for the end of the countdown under way, if there is one.
async fn counted(over: Option<(Counting, u64)>) -> Counting {
    match over {
        Some((counting, at_us)) => {
            tokio::time::sleep(Duration::from_micros(at_us.saturating_sub(now_us()))).await;
            counting
        }
        None => std::future::pending().await,
    }
}

async fn next_event(link: &mut Option<(Link, mpsc::Receiver<LinkEvent>)>) -> Option<LinkEvent> {
    match link {
        Some((_, events)) => events.recv().await,
        None => std::future::pending().await,
    }
}
