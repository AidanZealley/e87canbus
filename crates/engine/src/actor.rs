use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use e87_core::can::{Access, Bus, Frame, TimedFrame};
use e87_core::hub::{FromHub, ToHub};
use e87_core::module::uds::ModuleAddress;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::{MissedTickBehavior, interval};

use crate::link::{Link, LinkEvent};
use crate::modules::{Happened, Module, ModuleRequest, ModuleStatus, Modules, Sessions};
use crate::project::Project;
use crate::session::{Answer, Author, Lasted, Session, SessionInfo, What, folder_name};
use crate::state::{Connection, HubInfo, State, Trace};
use crate::{Command, CommandError, Done, Engine, Reply, Request};

const TRACE_REFRESH: Duration = Duration::from_millis(33);

pub fn start(project: Project) -> Engine {
    let (requests, inbox) = mpsc::channel(64);
    let (state, state_view) = watch::channel(Arc::new(State {
        connection: Connection::Disconnected,
        refusal: None,
        modules: Modules::new(),
        usb: false,
        messages: project.messages.clone(),
        units: project.units.clone(),
        actions: project.actions.clone(),
        definitions: project.definitions.clone(),
        session: None,
        sessions: Vec::new(),
        highlights: BTreeSet::new(),
    }));
    let (trace, trace_view) = watch::channel(Arc::default());
    let (frames, _) = broadcast::channel(1024);
    let engine = Engine {
        speaker: Author::Person,
        requests,
        state: state_view,
        trace: trace_view,
        frames: frames.downgrade(),
    };
    let actor = Actor {
        modules: Sessions::new(project.definitions.clone().into(), project.firmware()),
        project,
        link: None,
        latest: Trace::default(),
        trace_changed: false,
        state,
        trace,
        frames,
    };
    tokio::spawn(actor.run(inbox));
    engine
}

struct Actor {
    project: Project,
    link: Option<(Link, mpsc::Receiver<LinkEvent>)>,
    modules: Sessions,
    latest: Trace,
    trace_changed: bool,
    state: watch::Sender<Arc<State>>,
    trace: watch::Sender<Arc<Trace>>,
    frames: broadcast::Sender<Arc<[TimedFrame]>>,
}

impl Actor {
    async fn run(mut self, mut inbox: mpsc::Receiver<Request>) {
        let mut refresh = interval(TRACE_REFRESH);
        refresh.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                request = inbox.recv() => {
                    let Some(request) = request else { return };
                    self.handle(request);
                }
                happened = self.modules.next() => self.module_did(happened),
                Some(event) = next_event(&mut self.link) => self.heard(event),
                _ = refresh.tick() => self.refresh(),
            }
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
                self.forget_hub();
                self.link = Some(Link::open(address.clone(), "e87".into()));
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
                self.forget_hub();
                self.change(|state| state.connection = Connection::Disconnected);
                Ok(Done::Done)
            }
            Command::SetAccess { bus, access } => self.ask(ToHub::SetAccess { bus, access }),
            Command::Send { frames } => self.ask(ToHub::Send { frames }),
            Command::SetRepeating { frames } => self.ask(ToHub::SetRepeating { frames }),
            Command::SaveMessage { message } => {
                self.edit_messages(|messages| messages.upsert(message))
            }
            Command::RemoveMessage { bus, id } => {
                self.edit_messages(|messages| messages.remove(bus, id))
            }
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
            Command::StartSession { title, goal } => self.start_session(title, goal, at_us),
            Command::EndSession => {
                let ended = self.in_session(|session| {
                    session.end(at_us);
                    Ok(session.info.clone())
                })?;
                self.change(|state| {
                    state.session = None;
                    state.sessions[0] = ended;
                });
                Ok(Done::Done)
            }
            Command::Mark {
                label,
                ask,
                ongoing,
            } => self.in_session(|session| {
                if let Some(ask) = ask {
                    session.check_ask(ask)?;
                }
                let lasted = if ongoing {
                    Lasted::Ongoing
                } else {
                    Lasted::Moment
                };
                let marker = What::Marker { label, ask, lasted };
                Ok(Done::Added(session.add(at_us, by, marker)))
            }),
            Command::EndMark { entry } => self.in_session(|session| {
                session.end_marker(entry, at_us)?;
                Ok(Done::Done)
            }),
            Command::Note { text } => self.add_entry(at_us, by, What::Note { text }),
            Command::Finding { text, ids } => {
                self.add_entry(at_us, by, What::Finding { text, ids })
            }
            Command::Ask { text, frames } => {
                check_sendable(&frames)?;
                let ask = What::Ask {
                    text,
                    frames,
                    answer: None,
                };
                self.add_entry(at_us, by, ask)
            }
            Command::Answer { entry, yes, text } => self.in_session(|session| {
                session.answer(entry, Answer { at_us, yes, text })?;
                Ok(Done::Done)
            }),
            Command::Approve { frames } => {
                check_sendable(&frames)?;
                self.in_session(|session| {
                    session.approved = frames;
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
        if is_can(&address) && !self.may_send_to_modules() {
            let _ = reply.send(Err(CommandError::NeedsAccess));
            return;
        }
        self.modules.ask(address, request, reply);
    }

    fn may_send_to_modules(&self) -> bool {
        self.state.borrow().access(Bus::Kcan) >= Access::Modules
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
            let session = state.session.as_ref();
            session.is_some_and(|session| session.approved.contains(frame))
        };
        let frames: Vec<&Frame> = match command {
            Command::SetAccess { access, .. } if *access > Access::Listen => {
                return refuse("only a person can raise access, in the app".into());
            }
            Command::Answer { .. } | Command::Approve { .. } => {
                return refuse("only a person can answer or approve, in the app".into());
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
            | Command::SaveMessage { .. }
            | Command::RemoveMessage { .. }
            | Command::Module { .. }
            | Command::StartSession { .. }
            | Command::EndSession
            | Command::Mark { .. }
            | Command::EndMark { .. }
            | Command::Note { .. }
            | Command::Finding { .. }
            | Command::Ask { .. }
            | Command::Highlight { .. } => return Ok(()),
        };
        for frame in frames {
            if !approved(frame) {
                return refuse(format!(
                    "{} {}#{} has not been approved",
                    frame.bus, frame.id, frame.data
                ));
            }
            if !state.access(frame.bus).permits(frame.id) {
                return refuse(format!(
                    "{} is at {:?}, which does not allow {}",
                    frame.bus.label(),
                    state.access(frame.bus),
                    frame.id
                ));
            }
        }
        Ok(())
    }

    fn start_session(
        &mut self,
        title: String,
        goal: String,
        at_us: u64,
    ) -> Result<Done, CommandError> {
        let state = self.state.borrow();
        if let Some(open) = &state.session {
            let problem = format!("end {:?} first", open.info.title);
            return Err(CommandError::Failed(problem));
        }
        let date = jiff::Zoned::now().date().to_string();
        let first_choice = folder_name(&date, &title);
        let name = (1..)
            .map(|attempt| match attempt {
                1 => first_choice.clone(),
                _ => format!("{first_choice}-{attempt}"),
            })
            .find(|name| state.sessions.iter().all(|session| session.name != *name))
            .expect("there is always another number");
        drop(state);
        let info = SessionInfo {
            name,
            title,
            goal,
            started_us: at_us,
            ended_us: None,
        };
        self.change(|state| {
            state.sessions.insert(0, info.clone());
            state.session = Some(Session {
                info,
                frames: 0,
                lost: 0,
                approved: Vec::new(),
                entries: Vec::new(),
            });
        });
        Ok(Done::Done)
    }

    fn add_entry(&self, at_us: u64, by: Author, what: What) -> Result<Done, CommandError> {
        self.in_session(|session| Ok(Done::Added(session.add(at_us, by, what))))
    }

    /// Changes the open session, or leaves it untouched when `edit` fails.
    fn in_session<T>(
        &self,
        edit: impl FnOnce(&mut Session) -> Result<T, String>,
    ) -> Result<T, CommandError> {
        let mut session = self.state.borrow().session.clone();
        let open = session.as_mut().ok_or(CommandError::NoSession)?;
        let result = edit(open).map_err(CommandError::Failed)?;
        self.change(|state| state.session = session);
        Ok(result)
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
    fn edit_messages(
        &mut self,
        edit: impl FnOnce(&mut e87_core::catalogue::Messages),
    ) -> Result<Done, CommandError> {
        let mut messages = self.state.borrow().messages.clone();
        edit(&mut messages);
        self.project
            .save_messages(&messages)
            .map_err(|error| CommandError::Failed(error.to_string()))?;
        self.change(|state| state.messages = messages);
        Ok(Done::Done)
    }

    fn heard(&mut self, event: LinkEvent) {
        match event {
            LinkEvent::Lost(problem) => {
                self.forget_hub();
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
            }) => self.change(|state| {
                if let Connection::Connecting { address, .. } = &state.connection {
                    state.connection = Connection::Connected {
                        address: address.clone(),
                        hub: HubInfo {
                            name,
                            version,
                            role,
                        },
                        buses: Vec::new(),
                    };
                }
            }),
            LinkEvent::Heard(FromHub::Buses { buses: latest }) => self.change(|state| {
                if let Connection::Connected { buses, .. } = &mut state.connection {
                    *buses = latest;
                }
            }),
            LinkEvent::Heard(FromHub::Refused { reason }) => {
                self.change(|state| state.refusal = Some(reason));
            }
            LinkEvent::Heard(FromHub::Frames { frames }) => self.record(frames),
            LinkEvent::Heard(FromHub::Pong) => {}
        }
    }

    fn record(&mut self, frames: Vec<TimedFrame>) {
        for frame in &frames {
            self.latest.record(*frame);
            if let Some((link, _)) = &self.link
                && let Some(address) = self.modules.hear(frame, &link.requests())
            {
                self.add_module(address);
            }
        }
        self.trace_changed = true;
        // Nobody may be recording, which is fine.
        let _ = self.frames.send(frames.into());
    }

    fn refresh(&mut self) {
        if self.trace_changed {
            self.trace.send_replace(Arc::new(self.latest.clone()));
            self.trace_changed = false;
        }
    }

    /// Live values from one hub must never be shown as another's.
    fn forget_hub(&mut self) {
        self.latest = Trace::default();
        self.trace_changed = true;
        self.modules.forget_hub();
        self.change(|state| {
            state.modules.retain(|address, _| !is_can(address));
            state.refusal = None;
        });
    }

    fn change(&self, edit: impl FnOnce(&mut State)) {
        self.state.send_modify(|state| edit(Arc::make_mut(state)));
    }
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

fn now_us() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap_or_default().as_micros() as u64
}

async fn next_event(link: &mut Option<(Link, mpsc::Receiver<LinkEvent>)>) -> Option<LinkEvent> {
    match link {
        Some((_, events)) => events.recv().await,
        None => std::future::pending().await,
    }
}
