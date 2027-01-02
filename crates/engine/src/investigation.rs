//! One sitting with the car: what was tried, when, and what was learned.

use cancraft_core::can::{Bus, CanId, Frame};
use cancraft_core::hub::RepeatingFrame;
use serde::{Deserialize, Serialize};

use crate::compare::Try;

/// The open investigation. Everything said in it is in `entries`, oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Investigation {
    pub info: InvestigationInfo,
    /// Frames seen since the investigation started.
    pub frames: u64,
    /// Frames known to be missing from the investigation. Never hidden from the user.
    pub lost: u64,
    /// Why frames are being lost right now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// What an agent may send while access allows it. Ends with the investigation.
    #[serde(default)]
    pub approved: Vec<Approved>,
    #[serde(default, rename = "entry")]
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvestigationInfo {
    /// Its folder in `investigations/`, such as `2027-01-02-dtc-button`.
    pub name: String,
    pub title: String,
    /// What the investigation is trying to find out.
    #[serde(default)]
    pub goal: String,
    /// Microseconds since the Unix epoch, like every other time in an investigation.
    pub started_us: u64,
    /// `None` while it is open, or when a crash cut it short.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_us: Option<u64>,
    /// Some of it came from a practice car, so none of it is evidence about the real one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub practice: bool,
}

/// One exact frame an agent may send. Repeating it is part of the approval, so that taking the
/// approval away always stops it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approved {
    #[serde(flatten)]
    pub frame: Frame,
    /// Set while the agent is repeating it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_ms: Option<u32>,
}

/// An entry's place in its investigation, counting from 1. People and agents refer to entries by
/// it.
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
    /// Anything using the `cancraft` command.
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

impl Investigation {
    pub fn entry(&self, number: EntryNumber) -> Option<&Entry> {
        self.entries.get(index(number)?)
    }

    /// Requests still waiting for the person, oldest first.
    pub fn unanswered(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(|entry| matches!(entry.what, What::Ask { answer: None, .. }))
    }

    /// When things were happening: these markers, and every marker that was a try at these
    /// requests.
    pub fn tries(&self, entries: &[EntryNumber]) -> Result<Vec<(EntryNumber, Try)>, String> {
        let mut tries = Vec::new();
        for &number in entries {
            let entry = self
                .entry(number)
                .ok_or_else(|| format!("there is no entry {number}"))?;
            let markers: Vec<&Entry> = match &entry.what {
                What::Marker { .. } => vec![entry],
                What::Ask { .. } => self.tries_at(number).collect(),
                _ => return Err(format!("entry {number} is not a marker or a request")),
            };
            if markers.is_empty() {
                return Err(format!("request {number} has no markers"));
            }
            for marker in markers {
                tries.push((marker.number, marker.when()?));
            }
        }
        tries.sort_by_key(|(number, _)| *number);
        tries.dedup();
        Ok(tries)
    }

    /// The markers made while trying what a request asked for.
    pub fn tries_at(&self, request: EntryNumber) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(
            move |entry| matches!(entry.what, What::Marker { ask: Some(ask), .. } if ask == request),
        )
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
                let before = self.approved.iter().map(|it| it.frame);
                self.approve(before.chain(allowed).collect());
                Ok(())
            }
            Some(What::Ask { .. }) => Err(format!("request {number} is already answered")),
            _ => Err(format!("entry {number} is not a request")),
        }
    }

    pub fn has_approved(&self, frame: &Frame) -> bool {
        self.approved.iter().any(|it| it.frame == *frame)
    }

    /// Replaces what is approved. Frames that stay approved keep repeating.
    pub(crate) fn approve(&mut self, frames: Vec<Frame>) {
        let before = std::mem::take(&mut self.approved);
        for frame in frames {
            if !self.has_approved(&frame) {
                let same = before.iter().find(|it| it.frame == frame);
                let every_ms = same.and_then(|it| it.every_ms);
                self.approved.push(Approved { frame, every_ms });
            }
        }
    }

    /// Replaces what the agent repeats. Only an approved frame has anywhere to keep this.
    pub(crate) fn repeat(&mut self, frames: &[RepeatingFrame]) {
        for approved in &mut self.approved {
            let wanted = frames.iter().find(|it| it.frame == approved.frame);
            approved.every_ms = wanted.map(|it| it.every_ms);
        }
    }

    /// What the agent is repeating.
    pub fn repeats(&self) -> impl Iterator<Item = RepeatingFrame> {
        self.approved.iter().filter_map(|it| {
            let (frame, every_ms) = (it.frame, it.every_ms?);
            Some(RepeatingFrame { frame, every_ms })
        })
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

    fn what_mut(&mut self, number: EntryNumber) -> Option<&mut What> {
        let entry = self.entries.get_mut(index(number)?)?;
        Some(&mut entry.what)
    }
}

impl Entry {
    fn when(&self) -> Result<Try, String> {
        let What::Marker { lasted, .. } = self.what else {
            return Err(format!("entry {} is not a marker", self.number));
        };
        let until_us = match lasted {
            // People tap as something starts, so allow it a moment to show.
            Lasted::Moment => self.at_us + 500_000,
            Lasted::Until(until_us) => until_us,
            Lasted::Ongoing => return Err(format!("marker {} has not ended yet", self.number)),
        };
        Ok(Try {
            from_us: self.at_us,
            until_us,
        })
    }
}

fn index(number: EntryNumber) -> Option<usize> {
    number.checked_sub(1).map(|index| index as usize)
}

/// The folder name for an investigation: the date, then the title in plain lower-case words.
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
        format!("{date}-investigation")
    } else {
        format!("{date}-{slug}")
    }
}
