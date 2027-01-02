//! The live state behind the app and the command-line tool.
//!
//! One task, started by [`Engine::start`], is the only writer of [`State`] and [`Trace`] and the
//! only writer of the repository's car files and recordings. Everything else sends it a [`Command`] and watches
//! the results, which is how a person in the app and an agent in a terminal see the same thing.

mod actor;
mod clock;
pub mod compare;
mod countdown;
mod fake_car;
mod follow;
mod history;
mod investigation;
mod link;
mod modules;
pub mod narrow;
mod playback;
pub mod press;
mod project;
mod recording;
mod socket;
mod state;

pub use clock::now_us;
pub use countdown::{Countdown, Counting, Cue, Doing};
pub use follow::Dial;
pub use history::History;
pub use investigation::{
    Answer, Approved, Author, CarKind, Entry, EntryNumber, Investigation, InvestigationInfo,
    Lasted, What,
};
pub use modules::{Build, Firmware, LOG_LINES, Module, ModuleRequest, ModuleStatus, Modules};
pub use project::{Project, ProjectError};
pub use recording::{Follower, SavedInvestigation};
pub use state::{Agent, Connection, HubInfo, Playing, StandIn, State, Trace, TraceRow};

use std::collections::BTreeSet;
use std::io;
use std::path::Path;
use std::sync::Arc;

use cancraft_core::can::{Access, Bus, CanId, Frame, TimedFrame};
use cancraft_core::catalogue::{CarAction, Message};
use cancraft_core::fake_car::{Controls, Looks};
use cancraft_core::hub::RepeatingFrame;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::profile::{Placed, Profile};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use crate::compare::Try;
use crate::narrow::Expects;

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
    /// Replace the frames an agent repeats. They belong to what was approved, so only an agent can.
    SetRepeating {
        frames: Vec<RepeatingFrame>,
    },
    /// Send a saved investigation's frames to a bench, as though the car were there, on every bus
    /// that allows the car's ids. Only for people.
    Play {
        investigation: String,
    },
    /// Be the car on a bench, as a fake one that hears the modules there. Only for people.
    StartFakeCar {
        controls: Controls,
    },
    /// Put the fake car's controls somewhere else. Does not start it. Only for people.
    WorkFakeCar {
        controls: Controls,
    },
    /// Stop whatever is speaking for the car.
    StopPlaying,
    /// Add or replace a known message, and save the file.
    SaveMessage {
        message: Message,
    },
    RemoveMessage {
        bus: Bus,
        id: CanId,
    },
    /// Add or replace something a button can make the car do, and save the file. Only for people.
    SaveAction {
        action: CarAction,
    },
    /// Refused while a profile uses it.
    RemoveAction {
        key: String,
    },
    /// Keep a layout for a button pad, and save the file. Only for people, like the four below.
    /// None of these touch a pad.
    AddProfile {
        profile: Profile,
    },
    RenameProfile {
        from: String,
        to: String,
    },
    SetProfileButton {
        profile: String,
        button: Placed,
    },
    /// Make one button do nothing.
    ClearProfileButton {
        profile: String,
        number: u16,
    },
    RemoveProfile {
        name: String,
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
    /// Start recording. Only one investigation is open at a time.
    StartInvestigation {
        title: String,
        goal: String,
    },
    /// End the open investigation, or close one that was opened again.
    EndInvestigation,
    /// Open one that has ended, by its folder's name, to add tests, notes and findings. What was
    /// recorded does not change.
    Reopen {
        investigation: String,
    },
    /// Mark something happening in the car. While `ongoing`, it lasts until `EndMark`.
    Mark {
        label: String,
        /// The request this is a try at.
        ask: Option<EntryNumber>,
        ongoing: bool,
    },
    EndMark {
        entry: EntryNumber,
    },
    /// Mark something that happened earlier in the recording.
    MarkAt {
        label: String,
        when: Try,
    },
    /// Say when a marker should have been. The marker itself stays as it was made.
    MoveMark {
        entry: EntryNumber,
        when: Try,
    },
    Note {
        text: String,
    },
    Finding {
        text: String,
        ids: Vec<(Bus, CanId)>,
    },
    /// Ask the person to do something or, with `frames`, whether the agent may send those.
    Ask {
        text: String,
        frames: Vec<Frame>,
        /// Also make it a test, as [`Command::Test`] would.
        #[serde(default)]
        expects: Option<Expects>,
        #[serde(default)]
        why: String,
        /// Say when to start and stop, and mark every try.
        #[serde(default)]
        countdown: Option<Countdown>,
    },
    /// Ask the person whether a button may be given this, which is how an agent adds a function.
    Propose {
        text: String,
        action: CarAction,
    },
    /// Begin a request's countdown. At its end every try is marked and the request is answered.
    /// Only for people.
    StartCountdown {
        entry: EntryNumber,
    },
    /// Give up on the countdown, which leaves the request waiting as if it had never begun.
    StopCountdown,
    /// Ask for the same again, because it did not go as it should have. What was tried before no
    /// longer counts. Only for people.
    Again {
        entry: EntryNumber,
    },
    /// Say what the right id should have done while these were tried, which rules out the rest.
    Test {
        expects: Expects,
        of: Vec<EntryNumber>,
        why: String,
    },
    /// Answer an `Ask`. Saying yes to its frames approves them, and to a proposal saves it. Only for
    /// people.
    Answer {
        entry: EntryNumber,
        yes: bool,
        text: String,
    },
    /// Replace the exact frames the agent may send in this investigation. Only for people.
    Approve {
        frames: Vec<Frame>,
    },
    /// Replace the ids highlighted on every screen.
    Highlight {
        ids: BTreeSet<(Bus, CanId)>,
    },
}

/// What a successful command reports back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Done {
    Done,
    /// The number of the entry the command added to the investigation.
    Added(EntryNumber),
}

#[derive(Debug, Clone, PartialEq, Error, Serialize, Deserialize)]
pub enum CommandError {
    #[error("not connected to a hub")]
    NotConnected,
    #[error("there is no module at {0}")]
    NoModule(ModuleAddress),
    /// The hub only listens until asked, or another laptop holds K-CAN, so the module could not be
    /// sent a request.
    #[error("sending to modules on K-CAN is off, or another computer on this hub has it")]
    NeedsAccess,
    #[error("the module did not answer")]
    NoAnswer,
    #[error("the module or hub was disconnected before it answered")]
    Interrupted,
    #[error("no investigation is open")]
    NoInvestigation,
    /// The agent asked for something only a person may do.
    #[error("{0}")]
    NotAllowed(String),
    #[error("{0}")]
    Failed(String),
    #[error("no app is open, so nobody can see a request")]
    NoOneThere,
    #[error("the engine has stopped")]
    Stopped,
}

type Reply = oneshot::Sender<Result<Done, CommandError>>;

struct Request {
    command: Command,
    by: Author,
    reply: Reply,
}

/// A handle to the running engine. Cheap to clone; the engine stops when the last one is dropped.
///
/// A handle speaks for a person or an agent, and the engine holds agents to stricter rules.
#[derive(Clone)]
pub struct Engine {
    speaker: Author,
    requests: mpsc::Sender<Request>,
    state: watch::Receiver<Arc<State>>,
    trace: watch::Receiver<Arc<Trace>>,
    /// `None` when joined to an engine in another program.
    frames: Option<broadcast::WeakSender<Arc<[TimedFrame]>>>,
    /// The same.
    looks: Option<watch::Receiver<Option<Looks>>>,
}

impl Engine {
    /// For the app. The returned handle speaks for a person, and `cancraft` can join until it
    /// stops. Must be called inside a Tokio runtime.
    pub fn start(project: Project) -> Self {
        actor::start(project, true)
    }

    /// For running without the app, when there is nobody to answer requests on a screen.
    pub fn start_unattended(project: Project) -> Self {
        actor::start(project, false).for_agent()
    }

    /// Joins the engine already running for this folder, such as the open app's. The returned
    /// handle speaks for an agent. `None` when nothing is running.
    pub async fn join(root: &Path) -> io::Result<Option<Self>> {
        socket::join(&root.join("investigations")).await
    }

    /// The investigations in a project folder, newest first. Works while another engine owns it.
    pub fn saved_investigations(root: &Path) -> Result<Vec<InvestigationInfo>, ProjectError> {
        recording::list(&root.join("investigations"))
    }

    fn visitor(&self) -> socket::Visitor {
        socket::Visitor {
            requests: self.requests.downgrade(),
            state: self.state.clone(),
            trace: self.trace.clone(),
        }
    }

    /// A handle that speaks for an agent. There is no way back to speaking for a person.
    pub fn for_agent(&self) -> Self {
        Self {
            speaker: Author::Agent,
            ..self.clone()
        }
    }

    pub async fn run(&self, command: Command) -> Result<Done, CommandError> {
        ask(&self.requests, command, self.speaker).await
    }

    /// Everything except the live traffic. Changes a few times a second at most.
    pub fn state(&self) -> watch::Receiver<Arc<State>> {
        self.state.clone()
    }

    /// The latest frame for every id, at screen-refresh rates.
    pub fn trace(&self) -> watch::Receiver<Arc<Trace>> {
        self.trace.clone()
    }

    /// Every frame as it arrives. A reader that falls behind is told how many batches it missed.
    /// `None` for a joined engine, whose full traffic is not sent between programs.
    pub fn frames(&self) -> Option<broadcast::Receiver<Arc<[TimedFrame]>>> {
        let frames = self.frames.as_ref()?.upgrade()?;
        Some(frames.subscribe())
    }

    /// What can be seen of the fake car on a bench, a hundred times a second. It holds nothing while
    /// there is none. `None` for a joined engine.
    pub fn looks(&self) -> Option<watch::Receiver<Option<Looks>>> {
        self.looks.clone()
    }
}

async fn ask(
    requests: &mpsc::Sender<Request>,
    command: Command,
    by: Author,
) -> Result<Done, CommandError> {
    let (reply, answer) = oneshot::channel();
    let request = Request { command, by, reply };
    requests
        .send(request)
        .await
        .map_err(|_| CommandError::Stopped)?;
    answer.await.unwrap_or_else(|_| {
        Err(if requests.is_closed() {
            CommandError::Stopped
        } else {
            CommandError::Interrupted
        })
    })
}
