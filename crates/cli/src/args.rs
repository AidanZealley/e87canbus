use std::fmt;
use std::str::FromStr;

use cancraft_core::can::{Bus, CanId, Frame};
use cancraft_core::hub::DEFAULT_PORT;
use cancraft_engine::EntryNumber;
use clap::{Parser, Subcommand};

/// Explore the car's CAN traffic together with the person at the app.
///
/// You and the person share one investigation: the same live traffic, markers, notes, highlights
/// and known messages. They act in the car and answer on screen. You ask, compare and record.
#[derive(Parser)]
#[command(name = "cancraft", after_help = GUIDE)]
pub struct Options {
    /// Print JSON instead of short text.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub action: Action,
}

const GUIDE: &str = "\
How to find what a button does:
  cancraft status                                 is the hub connected, is an investigation open?
  cancraft start \"DTC button\" --goal \"Find its message\"
  cancraft ask \"Leave everything alone for 15 seconds, then press Done\"
  cancraft ask \"Hold the DTC button for 2 s, three times. Mark each try, then press Done\"
  cancraft compare                                what changed in every try, and never otherwise?
  cancraft history kcan:0x316 --entries 5         check one candidate closely
  cancraft highlight kcan:0x316                   show the person which one you mean
  cancraft finding \"Bit 0 of byte 0 is the DTC button\" --id kcan:0x316
  cancraft message save < message.toml            add it to the known messages
  cancraft end

Ids are written bus:id, such as kcan:0x316. Frames are bus:id#data, such as kcan:711#0322F197.
Buses are kcan (body), ptcan (engine, DSC) and fcan (steering angle, yaw).

Sending: ask first with `cancraft ask \"Why\" --send FRAME`. A yes approves exactly those frames until
the investigation ends. Only the person can allow sending on a bus, in the app. `cancraft quiet`
stops it at once.

Commands that wait give up after --timeout seconds and exit with an error. Waiting again is safe.
docs/sniffing.md explains how to run a good investigation.";

#[derive(Subcommand)]
pub enum Action {
    /// Show the hub, each bus, the open investigation and any unanswered requests.
    Status,
    /// List ids with their latest data, rate and meaning.
    Trace {
        /// Only these, such as kcan:0x316. All of them by default.
        ids: Vec<IdArg>,
        /// Only this bus: kcan, ptcan or fcan.
        #[arg(long)]
        bus: Option<Bus>,
        /// Only ids with no known message.
        #[arg(long)]
        unknown: bool,
    },

    /// Start an investigation, which records every frame until it ends.
    Start {
        title: String,
        /// What you are trying to find out.
        #[arg(long, default_value = "")]
        goal: String,
    },
    /// End the open investigation.
    End,
    /// List recorded investigations, newest first.
    Investigations,
    /// Show an investigation's markers, notes, findings and requests.
    Log {
        /// A name from `cancraft investigations`. The latest by default.
        #[arg(long)]
        investigation: Option<String>,
        /// Only entries after this number.
        #[arg(long, default_value_t = 0)]
        after: EntryNumber,
    },

    /// Ask the person to do something and wait for their answer.
    Ask {
        text: String,
        /// Ask whether you may send this frame. Repeat it for several.
        #[arg(long, value_name = "FRAME")]
        send: Vec<FrameArg>,
        #[arg(long, default_value_t = PATIENCE)]
        timeout: u64,
    },
    /// Wait for an answer, for an id to change, or for the person to add something.
    Wait {
        #[command(subcommand)]
        what: WaitFor,
    },
    /// Mark something happening now. Better done by the person, who can time it.
    Mark {
        label: String,
        /// The request this is a try at.
        #[arg(long)]
        ask: Option<EntryNumber>,
        /// Keep it going for this long instead of marking a moment.
        #[arg(long)]
        seconds: Option<f64>,
    },
    /// Add a note to the investigation.
    Note { text: String },
    /// Record something learned about the car.
    Finding {
        text: String,
        /// An id it is about. Repeat it for several.
        #[arg(long = "id")]
        ids: Vec<IdArg>,
    },

    /// Find the ids that changed in every try, ignoring counters, checksums and other noise.
    Compare {
        /// Markers, or a request to use all its tries. The latest request by default.
        entries: Vec<EntryNumber>,
        #[arg(long)]
        investigation: Option<String>,
        /// Also list ids that changed in every try but are always changing.
        #[arg(long)]
        all: bool,
    },
    /// Show each change in one id's data, with times.
    History {
        id: IdArg,
        /// Only around these markers or requests.
        #[arg(long, value_delimiter = ',')]
        entries: Vec<EntryNumber>,
        #[arg(long)]
        investigation: Option<String>,
    },
    /// Highlight ids on the person's screen, replacing earlier ones. None clears them.
    Highlight { ids: Vec<IdArg> },
    /// List, show, save or remove known messages.
    Message {
        #[command(subcommand)]
        action: MessageAction,
    },

    /// Send approved frames once.
    Send {
        #[arg(required = true)]
        frames: Vec<FrameArg>,
    },
    /// Keep sending approved frames, replacing earlier ones. None stops. Bench hubs only.
    Repeat {
        frames: Vec<FrameArg>,
        /// Milliseconds between sends.
        #[arg(long, default_value_t = 100)]
        every: u32,
    },
    /// Stop all sending and return every bus to listen-only.
    Quiet,

    /// Connect to a hub at host:port.
    Connect { address: String },
    /// Do the app's job without a screen, until stopped. Nobody can answer requests.
    Serve {
        /// The hub's host:port.
        #[arg(long, default_value_t = format!("127.0.0.1:{DEFAULT_PORT}"))]
        hub: String,
    },
}

/// Just under the two minutes after which agent harnesses stop a command.
const PATIENCE: u64 = 100;

#[derive(Subcommand)]
pub enum WaitFor {
    /// Wait for the person to answer a request.
    Answer {
        entry: EntryNumber,
        #[arg(long, default_value_t = PATIENCE)]
        timeout: u64,
    },
    /// Wait for data to change, ignoring bytes that are always changing.
    Change {
        #[arg(required = true)]
        ids: Vec<IdArg>,
        /// Watch only these bytes, numbered from 0, even if they are always changing.
        #[arg(long, value_delimiter = ',')]
        bytes: Vec<usize>,
        #[arg(long, default_value_t = PATIENCE)]
        timeout: u64,
    },
    /// Wait for the person to add a marker or note.
    Entry {
        /// Only count entries after this number. The latest by default.
        #[arg(long)]
        after: Option<EntryNumber>,
        #[arg(long, default_value_t = PATIENCE)]
        timeout: u64,
    },
}

#[derive(Subcommand)]
pub enum MessageAction {
    List,
    /// Print one in the form that `save` reads.
    Show {
        id: IdArg,
    },
    /// Read [[message]] tables in TOML from stdin, replacing any with the same id.
    Save,
    Remove {
        id: IdArg,
    },
}

/// `kcan:0x316`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdArg(pub Bus, pub CanId);

impl fmt::Display for IdArg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.0, self.1)
    }
}

impl FromStr for IdArg {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let (bus, id) = text
            .split_once(':')
            .ok_or("write ids as bus:id, such as kcan:0x316")?;
        Ok(Self(
            bus.parse().map_err(|error| format!("{error}"))?,
            id.parse().map_err(|error| format!("{error}"))?,
        ))
    }
}

/// `kcan:711#0322F197`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameArg(pub Frame);

impl FromStr for FrameArg {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let (id, data) = text
            .split_once('#')
            .ok_or("write frames as bus:id#data, such as kcan:711#0322F197")?;
        let IdArg(bus, id) = id.parse()?;
        let data = data
            .parse()
            .map_err(|error: cancraft_core::can::CanError| error.to_string())?;
        Ok(Self(Frame { bus, id, data }))
    }
}
