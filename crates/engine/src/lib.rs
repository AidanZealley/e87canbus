//! The live state behind the app and the command-line tool.
//!
//! One task, started by [`Engine::start`], is the only writer of [`State`] and [`Trace`] and the
//! only writer of the repository's car files. Everything else sends it a [`Command`] and watches
//! the results, which is how a person in the app and an agent in a terminal see the same thing.

mod actor;
mod link;
mod modules;
mod project;
mod state;

pub use modules::{LOG_LINES, Module, ModuleRequest, ModuleStatus, Modules};
pub use project::{Project, ProjectError};
pub use state::{Connection, HubInfo, State, Trace, TraceRow};

use std::sync::Arc;

use e87_core::can::{Access, Bus, CanId, Frame, TimedFrame};
use e87_core::catalogue::Message;
use e87_core::hub::RepeatingFrame;
use e87_core::module::uds::ModuleAddress;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

/// Everything a user or agent can ask for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    /// Connect to a hub at `host:port` and keep reconnecting until told otherwise.
    Connect {
        address: String,
    },
    Disconnect,
    SetAccess {
        bus: Bus,
        access: Access,
    },
    Send {
        frames: Vec<Frame>,
    },
    SetRepeating {
        frames: Vec<RepeatingFrame>,
    },
    /// Add or replace a known message, and save the file.
    SaveMessage {
        message: Message,
    },
    RemoveMessage {
        bus: Bus,
        id: CanId,
    },
    /// Look for ESP32 boards plugged in by USB, or let go of them so another program can use
    /// their ports. Off at first, because opening a port can restart the board.
    UseUsb {
        on: bool,
    },
    /// Ask one module something and wait for its answer.
    Module {
        address: ModuleAddress,
        request: ModuleRequest,
    },
}

#[derive(Debug, Clone, PartialEq, Error, Serialize, Deserialize)]
pub enum CommandError {
    #[error("not connected to a hub")]
    NotConnected,
    #[error("there is no module at {0}")]
    NoModule(ModuleAddress),
    /// The hub only listens until asked, so the module could not be sent a request.
    #[error("allow sending to modules on K-CAN first")]
    NeedsAccess,
    #[error("the module did not answer")]
    NoAnswer,
    #[error("the module or hub was disconnected before it answered")]
    Interrupted,
    #[error("{0}")]
    Failed(String),
    #[error("the engine has stopped")]
    Stopped,
}

type Reply = oneshot::Sender<Result<(), CommandError>>;

/// A handle to the running engine. Cheap to clone; the engine stops when the last one is dropped.
#[derive(Clone)]
pub struct Engine {
    commands: mpsc::Sender<(Command, Reply)>,
    state: watch::Receiver<Arc<State>>,
    trace: watch::Receiver<Arc<Trace>>,
    frames: broadcast::WeakSender<Arc<[TimedFrame]>>,
}

impl Engine {
    /// Must be called inside a Tokio runtime.
    pub fn start(project: Project) -> Self {
        actor::start(project)
    }

    pub async fn run(&self, command: Command) -> Result<(), CommandError> {
        let (reply, answer) = oneshot::channel();
        self.commands
            .send((command, reply))
            .await
            .map_err(|_| CommandError::Stopped)?;
        answer.await.unwrap_or_else(|_| {
            Err(if self.commands.is_closed() {
                CommandError::Stopped
            } else {
                CommandError::Interrupted
            })
        })
    }

    /// Connection, modules and known messages. Changes a few times a second at most.
    pub fn state(&self) -> watch::Receiver<Arc<State>> {
        self.state.clone()
    }

    /// The latest frame for every id, at screen-refresh rates.
    pub fn trace(&self) -> watch::Receiver<Arc<Trace>> {
        self.trace.clone()
    }

    /// Every frame, for recording. A reader that falls behind is told how many it missed.
    pub fn frames(&self) -> Option<broadcast::Receiver<Arc<[TimedFrame]>>> {
        self.frames.upgrade().map(|sender| sender.subscribe())
    }
}
