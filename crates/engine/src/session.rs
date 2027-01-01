//! One sitting with the car: what was tried, when, and what was learned.

use e87_core::can::{Bus, CanId, Frame};
use serde::{Deserialize, Serialize};

/// The open session. Everything said in it is in `entries`, oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub info: SessionInfo,
    /// Frames seen since the session started.
    pub frames: u64,
    /// Frames known to be missing from the session. Never hidden from the user.
    pub lost: u64,
    /// Why frames are being lost right now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The exact frames an agent may send while access allows it. Ends with the session.
    #[serde(default)]
    pub approved: Vec<Frame>,
    #[serde(default, rename = "entry")]
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// Its folder in `sessions/`, such as `2027-01-02-dtc-button`.
    pub name: String,
    pub title: String,
    /// What the session is trying to find out.
    #[serde(default)]
    pub goal: String,
    /// Microseconds since the Unix epoch, like every other time in a session.
    pub started_us: u64,
    /// `None` while it is open, or when a crash cut it short.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_us: Option<u64>,
}

/// An entry's place in its session, counting from 1. People and agents refer to entries by it.
pub type EntryNumber = u32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub number: EntryNumber,
    /// Comparable with frame times.
    pub at_us: u64,
    pub by: Author,
    #[serde(flatten)]
    pub what: What,
}

/// Decided by how the command arrived, never by what it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Author {
    /// Someone using the app.
    Person,
    /// Anything using the `e87` command.
    Agent,
    /// The engine itself, noting something such as a lost hub connection.
    Engine,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum What {
    /// Something happened in the car, such as a button being held.
    Marker {
        label: String,
        /// The request this was a try at.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ask: Option<EntryNumber>,
        lasted: Lasted,
    },
    Note {
        text: String,
    },
    /// Something learned about the car, and the ids it is about.
    Finding {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ids: Vec<(Bus, CanId)>,
    },
    /// Something for the person to do or decide.
    Ask {
        text: String,
        /// When present, the question is whether the agent may send these. Yes approves them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        frames: Vec<Frame>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answer: Option<Answer>,
    },
}

/// How long a marker covers, starting from its entry's `at_us`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lasted {
    Moment,
    /// Still going on.
    Ongoing,
    Until(u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub at_us: u64,
    /// Done or allowed, as opposed to could not or refused.
    pub yes: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

impl Session {
    pub fn entry(&self, number: EntryNumber) -> Option<&Entry> {
        self.entries.get(index(number)?)
    }

    /// Requests still waiting for the person, oldest first.
    pub fn unanswered(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(|entry| matches!(entry.what, What::Ask { answer: None, .. }))
    }

    pub(crate) fn add(&mut self, at_us: u64, by: Author, what: What) -> EntryNumber {
        let number = self.entries.len() as EntryNumber + 1;
        self.entries.push(Entry {
            number,
            at_us,
            by,
            what,
        });
        number
    }

    pub(crate) fn check_ask(&self, number: EntryNumber) -> Result<(), String> {
        match self.entry(number).map(|entry| &entry.what) {
            Some(What::Ask { .. }) => Ok(()),
            _ => Err(format!("entry {number} is not a request")),
        }
    }

    pub(crate) fn end_marker(&mut self, number: EntryNumber, at_us: u64) -> Result<(), String> {
        match self.what_mut(number) {
            Some(What::Marker { lasted, .. }) if *lasted == Lasted::Ongoing => {
                *lasted = Lasted::Until(at_us);
                Ok(())
            }
            _ => Err(format!("entry {number} is not a marker in progress")),
        }
    }

    pub(crate) fn answer(&mut self, number: EntryNumber, given: Answer) -> Result<(), String> {
        match self.what_mut(number) {
            Some(What::Ask {
                answer: answer @ None,
                frames,
                ..
            }) => {
                let allowed = if given.yes { frames.clone() } else { vec![] };
                *answer = Some(given);
                self.approve(allowed);
                Ok(())
            }
            Some(What::Ask { .. }) => Err(format!("request {number} is already answered")),
            _ => Err(format!("entry {number} is not a request")),
        }
    }

    pub(crate) fn end(&mut self, at_us: u64) {
        for entry in &mut self.entries {
            if let What::Marker { lasted, .. } = &mut entry.what
                && *lasted == Lasted::Ongoing
            {
                *lasted = Lasted::Until(at_us);
            }
        }
        self.info.ended_us = Some(at_us);
    }

    fn approve(&mut self, frames: Vec<Frame>) {
        for frame in frames {
            if !self.approved.contains(&frame) {
                self.approved.push(frame);
            }
        }
    }

    fn what_mut(&mut self, number: EntryNumber) -> Option<&mut What> {
        let entry = self.entries.get_mut(index(number)?)?;
        Some(&mut entry.what)
    }
}

fn index(number: EntryNumber) -> Option<usize> {
    number.checked_sub(1).map(|index| index as usize)
}

/// The folder name for a session: the date, then the title in plain lower-case words.
pub(crate) fn folder_name(date: &str, title: &str) -> String {
    let words: Vec<String> = title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let mut slug = words.join("-");
    slug.truncate(48);
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        format!("{date}-session")
    } else {
        format!("{date}-{slug}")
    }
}
