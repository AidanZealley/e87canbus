use std::convert::Infallible;
use std::fmt;
use std::str::FromStr;

use cancraft_core::can::{Bus, CanId, Frame};
use cancraft_core::hub::address;
use cancraft_engine::EntryNumber;
use cancraft_engine::narrow::Expects;
use clap::{Parser, Subcommand, ValueEnum};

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
  cancraft ask \"Leave everything alone\" --expect quiet --seconds 15
  cancraft ask \"Press and hold the DTC button\" --expect change --times 3 --seconds 2 \\
      --why \"Its message should change every time, and not by itself\"
  cancraft ask \"Press and hold the lock button\" --expect no-change --times 3 --seconds 2
  cancraft narrow                                 which ids are left after each of those?
  cancraft next                                   wait for whatever the person does next
  cancraft history kcan:0x316 --entries 5         check one candidate closely
  cancraft highlight kcan:0x316                   show the person which one you mean
  cancraft finding \"Bit 0 of byte 0 is the DTC button\" --id kcan:0x316
  cancraft message save < message.toml            add it to the known messages
  cancraft function copy kcan:0x316 > dtc.toml    what a button on a pad would send to do the same
  cancraft function propose \"Press DTC from the pad\" < dtc.toml
  cancraft end

Something that turns or moves, such as the steering wheel, is found by what follows it:
  cancraft ask \"Turn the steering wheel\" --expect follow --between \"Half a turn left\" \
      \"Half a turn right\" --from-middle --seconds 20
  cancraft ask \"Set the fan\" --expect follow --settings 1,4,2,6,3 --seconds 4

To go through an old recording with the person, or alone: cancraft reopen NAME, then log and narrow.

Ids are written bus:id, such as kcan:0x316. Frames are bus:id#data, such as kcan:711#0322F197.
Buses are kcan (body), ptcan (engine, DSC) and fcan (steering angle, yaw).

Sending: ask first with `cancraft ask \"Why\" --send FRAME`. A yes approves exactly those frames until
the investigation ends. Only the person can allow sending on a bus, in the app. `cancraft quiet`
stops it at once.

With --seconds, the app counts the person in, says when to start and stop, and marks each try, so word
the request as something to hold or keep doing. Without it they mark each try themselves and press
Done, which suits anything that cannot be timed. Never use either while the car is moving.

To ask for something only the person can see or say, leave out --expect and --why:
  cancraft ask \"Which controls does this car have?\"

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
    /// End the open investigation, or close one that was reopened.
    End,
    /// Open one that has ended, to add tests, notes and findings to it. The recording stays as it
    /// is, so nothing more can be tried or sent.
    Reopen {
        /// A name from `cancraft investigations`. The latest by default.
        investigation: Option<String>,
    },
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

    /// Ask the person to do something, or to tell you something. Returns when they answer, or send
    /// you a message instead. A plain question needs nothing but its words.
    Ask {
        text: String,
        /// Make it a test: what should the id you are looking for do meanwhile?
        #[arg(long)]
        expect: Option<Expect>,
        /// Why this test helps, shown to the person beside it. Without --expect, say it in the
        /// request itself.
        #[arg(long, default_value = "", requires = "expect")]
        why: String,
        /// Lead them through it: the app counts down, says when to start and stop, and marks each
        /// try. They press Start when they are ready. This is how long one try lasts, or one
        /// setting.
        #[arg(long, conflicts_with = "send")]
        seconds: Option<f64>,
        /// How many tries the countdown has.
        #[arg(long, default_value_t = 1, requires = "seconds")]
        times: u32,
        /// Show a target that goes slowly to and fro between these two, which they keep up with.
        /// Name them as the person would, such as "Released" and "Halfway down".
        #[arg(
            long,
            num_args = 2,
            value_names = ["LOW", "HIGH"],
            requires = "seconds",
            conflicts_with_all = ["times", "settings"]
        )]
        between: Vec<String>,
        /// It rests in the middle, as a steering wheel does, and goes both ways.
        #[arg(long, requires = "between")]
        from_middle: bool,
        /// Have them go to each of these numbered settings in turn.
        #[arg(
            long,
            value_delimiter = ',',
            allow_negative_numbers = true,
            requires = "seconds",
            conflicts_with = "times"
        )]
        settings: Vec<i32>,
        /// Ask whether you may send this frame. Repeat it for several.
        #[arg(long, value_name = "FRAME", conflicts_with = "expect")]
        send: Vec<FrameArg>,
        #[arg(long, default_value_t = PATIENCE)]
        timeout: u64,
    },
    /// Wait until the person does anything: finishes a try, answers, writes to you, or starts or
    /// ends an investigation. Stay in this whenever you have nothing else to do.
    Next {
        /// Only what came after this many seconds into the investigation, as the last `next` or
        /// `ask` printed. Your own latest entry by default.
        #[arg(long)]
        since: Option<f64>,
        #[arg(long, default_value_t = PATIENCE)]
        timeout: u64,
    },
    /// Wait for an id's data to change, ignoring bytes that are always changing.
    Watch {
        #[arg(required = true)]
        ids: Vec<IdArg>,
        /// Watch only these bytes, numbered from 0, even if they are always changing.
        #[arg(long, value_delimiter = ',')]
        bytes: Vec<usize>,
        #[arg(long, default_value_t = PATIENCE)]
        timeout: u64,
    },
    /// Make a test of something already marked: what should the right id have done meanwhile?
    Test {
        expect: Expect,
        /// Markers, or a request to use all its tries.
        #[arg(required = true)]
        entries: Vec<EntryNumber>,
        /// Why this helps, shown to the person beside it.
        #[arg(long, default_value = "")]
        why: String,
    },
    /// Show how many ids each test left, and what those did.
    Narrow {
        #[arg(long)]
        investigation: Option<String>,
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
        /// Mark something that already happened, this many seconds into the investigation.
        #[arg(long, requires = "seconds", conflicts_with = "ask")]
        at: Option<f64>,
    },
    /// Move a marker that was made early or late. It stays in the log as it was made, and the
    /// person sees that you moved it. Do it only when the recording shows that it was mistimed.
    Move {
        marker: EntryNumber,
        /// Seconds later, or earlier when negative, than it is now.
        #[arg(long, allow_hyphen_values = true)]
        by: f64,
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

    /// Compare some tries by themselves, without making a test of them.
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
    /// List what buttons on a pad can do, or propose something new.
    Function {
        #[command(subcommand)]
        action: FunctionAction,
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

    /// Connect to a hub, by default the one plugged into this computer.
    Connect {
        #[arg(default_value = "", value_parser = at)]
        address: String,
    },
    /// Do the app's job without a screen, until stopped. Nobody can answer requests.
    Serve {
        /// The hub's address. By default, whichever is plugged into this computer.
        #[arg(long, default_value = "", value_parser = at)]
        hub: String,
    },
}

fn at(written: &str) -> Result<String, Infallible> {
    Ok(address(written))
}

/// Just under the two minutes after which agent harnesses stop a command.
const PATIENCE: u64 = 100;

/// What the right id should do.
#[derive(Clone, Copy, ValueEnum)]
pub enum Expect {
    /// Nothing is touched, which shows what changes by itself.
    Quiet,
    /// It changes every time.
    Change,
    /// It never changes, because this is something else.
    NoChange,
    /// A number in it goes where --between or --settings leads the person.
    Follow,
}

impl From<Expect> for Expects {
    fn from(expect: Expect) -> Self {
        match expect {
            Expect::Quiet => Self::Quiet,
            Expect::Change => Self::Change,
            Expect::NoChange => Self::NoChange,
            Expect::Follow => Self::Follow,
        }
    }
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

#[derive(Subcommand)]
pub enum FunctionAction {
    List,
    /// Copy a short press from a recording, in the form that `propose` reads. Only from K-CAN, as a
    /// pad is on no other bus.
    Copy {
        id: IdArg,
        /// What the button would do. What the id is called by default.
        #[arg(long)]
        name: Option<String>,
        /// The latest by default.
        #[arg(long)]
        investigation: Option<String>,
    },
    /// Read one [[action]] table in TOML from stdin, and ask the person whether to save it. Returns
    /// when they answer.
    Propose {
        /// Why, for them to decide on.
        text: String,
        #[arg(long, default_value_t = PATIENCE)]
        timeout: u64,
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
