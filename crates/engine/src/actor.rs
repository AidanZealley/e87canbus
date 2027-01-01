use std::sync::Arc;
use std::time::Duration;

use e87_core::can::{Access, Bus, TimedFrame};
use e87_core::hub::{FromHub, ToHub};
use e87_core::module::uds::ModuleAddress;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::{MissedTickBehavior, interval};

use crate::link::{Link, LinkEvent};
use crate::modules::{Happened, Module, ModuleRequest, ModuleStatus, Modules, Sessions};
use crate::project::Project;
use crate::state::{Connection, HubInfo, State, Trace};
use crate::{Command, CommandError, Engine, Reply};

const TRACE_REFRESH: Duration = Duration::from_millis(33);

pub fn start(project: Project) -> Engine {
    let (commands, inbox) = mpsc::channel(64);
    let (state, state_view) = watch::channel(Arc::new(State {
        connection: Connection::Disconnected,
        refusal: None,
        modules: Modules::new(),
        usb: false,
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
    async fn run(mut self, mut inbox: mpsc::Receiver<(Command, Reply)>) {
        let mut refresh = interval(TRACE_REFRESH);
        refresh.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                command = inbox.recv() => {
                    let Some((command, reply)) = command else { return };
                    if let Command::Module { address, request } = command {
                        self.ask_module(address, request, reply);
                    } else {
                        // The caller may have stopped waiting, which is fine.
                        let _ = reply.send(self.obey(command));
                    }
                }
                happened = self.modules.next() => self.module_did(happened),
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
            Command::UseUsb { on } => {
                self.modules.use_usb(on);
                self.change(|state| {
                    state.usb = on;
                    if !on {
                        state.modules.retain(|address, _| is_can(address));
                    }
                });
                Ok(())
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
        matches!(&self.state.borrow().connection, Connection::Connected { buses, .. }
            if buses.iter().any(|it| it.bus == Bus::Kcan && it.access >= Access::Modules))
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
                    let _ = reply.send(result);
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

async fn next_event(link: &mut Option<(Link, mpsc::Receiver<LinkEvent>)>) -> Option<LinkEvent> {
    match link {
        Some((_, events)) => events.recv().await,
        None => std::future::pending().await,
    }
}
