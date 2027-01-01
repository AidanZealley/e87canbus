use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use e87_core::can::{Bus, TimedFrame};
use e87_core::hub::{FromHub, ToHub};
use e87_core::module::uds::ModuleAddress;
use e87_core::module::{ANNOUNCE_TIMEOUT_MS, Announcement, Node};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::{Instant, MissedTickBehavior, interval};

use crate::link::{Link, LinkEvent};
use crate::modules::{Module, ModuleStatus};
use crate::project::Project;
use crate::state::{Connection, HubInfo, State, Trace};
use crate::{Command, CommandError, Engine, Reply};

const TRACE_REFRESH: Duration = Duration::from_millis(33);

pub fn start(project: Project) -> Engine {
    let (commands, inbox) = mpsc::channel(64);
    let (state, state_view) = watch::channel(Arc::new(State {
        connection: Connection::Disconnected,
        refusal: None,
        modules: BTreeMap::new(),
        messages: project.messages.clone(),
        units: project.units.clone(),
        actions: project.actions.clone(),
        definitions: project.definitions.clone(),
    }));
    let (trace, trace_view) = watch::channel(Arc::default());
    let (frames, _) = broadcast::channel(1024);
    let engine = Engine {
        commands,
        state: state_view,
        trace: trace_view,
        frames: frames.downgrade(),
    };
    let actor = Actor {
        project,
        link: None,
        announced: BTreeMap::new(),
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
    /// When each module last announced itself, by this computer's clock.
    announced: BTreeMap<Node, Instant>,
    latest: Trace,
    trace_changed: bool,
    state: watch::Sender<Arc<State>>,
    trace: watch::Sender<Arc<Trace>>,
    frames: broadcast::Sender<Arc<[TimedFrame]>>,
}

impl Actor {
    async fn run(mut self, mut inbox: mpsc::Receiver<(Command, Reply)>) {
        let mut refresh = interval(TRACE_REFRESH);
        refresh.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                command = inbox.recv() => {
                    let Some((command, reply)) = command else { return };
                    // The caller may have stopped waiting, which is fine.
                    let _ = reply.send(self.obey(command));
                }
                Some(event) = next_event(&mut self.link) => self.heard(event),
                _ = refresh.tick() => self.refresh(),
            }
        }
    }

    fn obey(&mut self, command: Command) -> Result<(), CommandError> {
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
                Ok(())
            }
            Command::Disconnect => {
                self.link = None;
                self.forget_hub();
                self.change(|state| state.connection = Connection::Disconnected);
                Ok(())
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
            Command::Module { address, .. } => {
                if !self.state.borrow().modules.contains_key(&address) {
                    return Err(CommandError::NoModule(address));
                }
                Err(CommandError::Failed(
                    "talking to modules is not available yet".into(),
                ))
            }
        }
    }

    fn ask(&mut self, request: ToHub) -> Result<(), CommandError> {
        let connected = matches!(self.state.borrow().connection, Connection::Connected { .. });
        let Some((link, _)) = self.link.as_ref().filter(|_| connected) else {
            return Err(CommandError::NotConnected);
        };
        link.send(request).map_err(CommandError::Failed)?;
        self.change(|state| state.refusal = None);
        Ok(())
    }

    /// Saves first, so what is shown is always what is on disk.
    fn edit_messages(
        &mut self,
        edit: impl FnOnce(&mut e87_core::catalogue::Messages),
    ) -> Result<(), CommandError> {
        let mut messages = self.state.borrow().messages.clone();
        edit(&mut messages);
        self.project
            .save_messages(&messages)
            .map_err(|error| CommandError::Failed(error.to_string()))?;
        self.change(|state| state.messages = messages);
        Ok(())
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
            if frame.frame.bus == Bus::Kcan
                && let Some(node) = Node::from_announce_id(frame.frame.id)
                && let Some(announcement) = Announcement::decode(frame.frame.data.as_slice())
            {
                self.announced.insert(node, Instant::now());
                self.change(|state| {
                    let status = ModuleStatus::Online { announcement };
                    state
                        .modules
                        .entry(ModuleAddress::Can(node))
                        .or_insert_with(|| Module::new(ModuleStatus::Asking))
                        .status = status;
                });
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
        let limit = Duration::from_millis(ANNOUNCE_TIMEOUT_MS);
        let quiet: Vec<Node> = self
            .announced
            .iter()
            .filter(|(_, at)| at.elapsed() > limit)
            .map(|(node, _)| *node)
            .collect();
        for node in quiet {
            self.announced.remove(&node);
            self.change(|state| {
                if let Some(module) = state.modules.get_mut(&ModuleAddress::Can(node))
                    && let Some(&announcement) = module.announcement()
                {
                    module.status = ModuleStatus::Offline { announcement };
                }
            });
        }
    }

    /// Live values from one hub must never be shown as another's.
    fn forget_hub(&mut self) {
        self.latest = Trace::default();
        self.trace_changed = true;
        self.announced.clear();
        self.change(|state| {
            state
                .modules
                .retain(|address, _| matches!(address, ModuleAddress::Usb(_)));
            state.refusal = None;
        });
    }

    fn change(&self, edit: impl FnOnce(&mut State)) {
        self.state.send_modify(|state| edit(Arc::make_mut(state)));
    }
}

async fn next_event(link: &mut Option<(Link, mpsc::Receiver<LinkEvent>)>) -> Option<LinkEvent> {
    match link {
        Some((_, events)) => events.recv().await,
        None => std::future::pending().await,
    }
}
