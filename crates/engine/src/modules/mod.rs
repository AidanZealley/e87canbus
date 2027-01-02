//! Our own modules: the ones announcing themselves on K-CAN and the boards plugged in by USB.
//!
//! Both kinds speak the same requests, so everything here works the same way for either. The one
//! exception is what only a cable can do: [`ModuleRequest::Install`] and the debug log need USB.

mod conversation;
mod install;
mod line;
mod usb;

use std::collections::{BTreeMap, VecDeque};
use std::future::poll_fn;
use std::sync::Arc;
use std::task::Poll;

use cancraft_core::can::{Access, Bus, TimedFrame};
use cancraft_core::hub::ToHub;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::module::{Announcement, Definition, Node, Value};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

use conversation::{Conversation, Event, Job};
pub use install::{Build, Firmware};
use usb::Ports;

use crate::state::State;
use crate::{CommandError, Reply};

/// Log lines kept for each module.
pub const LOG_LINES: usize = 200;

/// A module or a blank board, and the last things it said.
///
/// One board can appear twice, by USB and through the hub. They are separate conversations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Module {
    pub status: ModuleStatus,
    /// The values in use, by setting id. Empty until [`ModuleRequest::ReadSettings`], then kept up
    /// to date whoever changes them. Empty again, with `saved`, while they may have changed and
    /// cannot be read: usually because sending to modules is off, or the module has just
    /// restarted. A module that goes quiet keeps them.
    pub settings: BTreeMap<u16, Value>,
    /// The values a restart or a revert would bring back. Always has the same ids as `settings`.
    pub saved: BTreeMap<u16, Value>,
    /// The access level a restart or a revert would bring back. Known exactly when `settings` is.
    /// The level in use is in the announcement.
    pub saved_access: Option<Access>,
    /// By reading id, as of the last [`ModuleRequest::ReadReadings`].
    pub readings: BTreeMap<u16, Value>,
    /// The newest [`LOG_LINES`] lines, oldest first. Only USB carries the log.
    pub log: VecDeque<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModuleStatus {
    /// Just plugged in, and being asked what it is. Takes a few seconds.
    Asking,
    Online {
        announcement: Announcement,
    },
    /// Was online and has gone quiet.
    Offline {
        announcement: Announcement,
    },
    /// Plugged in, but nothing answered. It may be a blank board, or something else entirely, so
    /// say that before offering to install firmware on it.
    Silent,
    /// The port could not be opened, usually because another program is using it.
    Unavailable {
        problem: String,
    },
    Installing {
        /// The definition key of the firmware.
        module: String,
        /// From 0 to 1.
        progress: f32,
    },
}

/// What can be asked of a module, one at a time. The answer comes when the module has obeyed and
/// [`crate::State`] shows the result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModuleRequest {
    /// Ask a silent board again. Modules that answer are asked every second without this.
    Identify,
    ReadSettings,
    /// Repeat this for as long as the values are on screen.
    ReadReadings,
    /// Use a value now. A restart loses it unless it is saved.
    Try {
        id: u16,
        value: Value,
    },
    /// Use all of these and save them, or none of them. Refused while the module has changes that
    /// are not saved, as this would save those too.
    SaveTogether {
        /// By setting id.
        values: Vec<(u16, Value)>,
    },
    /// What the module itself may send on K-CAN. Like any setting, lost on restart until saved.
    SetAccess {
        access: Access,
    },
    Save,
    Revert,
    Defaults,
    Restart,
    /// USB only. Keeps the module's saved settings.
    Install {
        /// The definition key, such as `button-pad`.
        module: String,
    },
}

impl ModuleRequest {
    /// Anything but looking. Only a person may ask for it.
    pub(crate) fn changes_the_module(&self) -> bool {
        match self {
            Self::Identify | Self::ReadSettings | Self::ReadReadings => false,
            Self::Try { .. }
            | Self::SaveTogether { .. }
            | Self::SetAccess { .. }
            | Self::Save
            | Self::Revert
            | Self::Defaults
            | Self::Restart
            | Self::Install { .. } => true,
        }
    }
}

impl Module {
    pub(crate) fn new(status: ModuleStatus) -> Self {
        Self {
            status,
            settings: BTreeMap::new(),
            saved: BTreeMap::new(),
            saved_access: None,
            readings: BTreeMap::new(),
            log: VecDeque::new(),
        }
    }

    /// Applies what the conversation said. Answers to a caller are not state, so they come back.
    pub(crate) fn apply(&mut self, event: Event) -> Option<(Reply, Result<(), CommandError>)> {
        match event {
            Event::Status(status) => self.status = status,
            Event::Settings(settings) => {
                self.saved_access = settings.as_ref().map(|it| it.saved_access);
                let (settings, saved) =
                    settings.map(|it| (it.in_use, it.saved)).unwrap_or_default();
                self.settings = settings;
                self.saved = saved;
            }
            Event::Readings(values) => self.readings = values,
            Event::Log(line) => {
                if self.log.len() == LOG_LINES {
                    self.log.pop_front();
                }
                self.log.push_back(line);
            }
            Event::Finished(reply, result) => return Some((reply, result)),
        }
        None
    }

    /// What it last said about itself, if it ever has.
    pub fn announcement(&self) -> Option<&Announcement> {
        match &self.status {
            ModuleStatus::Online { announcement } | ModuleStatus::Offline { announcement } => {
                Some(announcement)
            }
            _ => None,
        }
    }

    pub fn is_online(&self) -> bool {
        matches!(self.status, ModuleStatus::Online { .. })
    }
}

/// Every module the engine knows about.
pub type Modules = BTreeMap<ModuleAddress, Module>;

/// The engine's side of every conversation. Each entry in the state has one conversation here, and
/// both go together.
pub(crate) struct Conversations {
    state: watch::Receiver<Arc<State>>,
    definitions: Arc<[Definition]>,
    firmware: Firmware,
    open: BTreeMap<ModuleAddress, Conversation>,
    /// Looking for boards, for as long as this is here.
    ports: Option<Ports>,
}

pub(crate) enum Happened {
    Said(ModuleAddress, Event),
    /// The boards plugged in now.
    Ports(Vec<ModuleAddress>),
}

impl Conversations {
    /// `state` is the engine's own, so that each conversation knows when it may send.
    pub fn new(
        definitions: Arc<[Definition]>,
        firmware: Firmware,
        state: watch::Receiver<Arc<State>>,
    ) -> Self {
        Self {
            state,
            definitions,
            firmware,
            open: BTreeMap::new(),
            ports: None,
        }
    }

    /// Waits for the next thing any module or port does.
    pub async fn next(&mut self) -> Happened {
        poll_fn(|cx| {
            if let Some(ports) = &mut self.ports
                && let Poll::Ready(Some(now)) = ports.changes.poll_recv(cx)
            {
                let now = now.into_iter().map(ModuleAddress::Usb).collect();
                return Poll::Ready(Happened::Ports(now));
            }
            for (address, conversation) in &mut self.open {
                if let Poll::Ready(Some(event)) = conversation.events.poll_recv(cx) {
                    return Poll::Ready(Happened::Said(address.clone(), event));
                }
            }
            Poll::Pending
        })
        .await
    }

    pub fn ask(&self, address: ModuleAddress, request: ModuleRequest, reply: Reply) {
        match self.open.get(&address) {
            Some(conversation) => conversation.ask(Job { request, reply }),
            None => {
                let _ = reply.send(Err(CommandError::NoModule(address)));
            }
        }
    }

    /// Passes on a frame if a module sent it. Returns an address heard for the first time.
    pub fn hear(&mut self, frame: &TimedFrame, hub: &mpsc::Sender<ToHub>) -> Option<ModuleAddress> {
        let (frame, sent) = (frame.frame, frame.sent);
        if sent || frame.bus != Bus::Kcan {
            return None;
        }
        let announced = Node::from_announce_id(frame.id);
        let node = announced.or_else(|| Node::from_response_id(frame.id))?;
        let address = ModuleAddress::Can(node);
        let new = !self.open.contains_key(&address);
        if new {
            announced.filter(|_| Announcement::decode(frame.data.as_slice()).is_some())?;
            let (state, definitions) = (self.state.clone(), self.definitions.clone());
            let conversation = Conversation::over_can(node, hub.clone(), state, definitions);
            self.open.insert(address.clone(), conversation);
        }
        self.open[&address].hear(frame.id, frame.data);
        new.then_some(address)
    }

    /// Ends every conversation that went through the hub.
    pub fn forget_hub(&mut self) {
        self.open
            .retain(|address, _| matches!(address, ModuleAddress::Usb(_)));
    }

    pub fn use_usb(&mut self, on: bool) {
        if on {
            self.ports.get_or_insert_with(Ports::watch);
        } else {
            self.ports = None;
            self.match_ports(&[]);
        }
    }

    /// Starts and ends conversations until there is one for each board plugged in. Returns the new
    /// ones.
    pub fn match_ports(&mut self, now: &[ModuleAddress]) -> Vec<ModuleAddress> {
        self.open
            .retain(|address, _| matches!(address, ModuleAddress::Can(_)) || now.contains(address));
        let mut added = Vec::new();
        for address in now {
            if let ModuleAddress::Usb(port) = address
                && !self.open.contains_key(address)
            {
                let (definitions, firmware) = (self.definitions.clone(), self.firmware.clone());
                let conversation = Conversation::over_usb(port.clone(), definitions, firmware);
                self.open.insert(address.clone(), conversation);
                added.push(address.clone());
            }
        }
        added
    }
}
