//! One sitting with the car: what was tried, when, and what was learned.

use cancraft_core::can::{Bus, CanId, Frame};
use cancraft_core::catalogue::CarAction;
use cancraft_core::hub::RepeatingFrame;
use serde::{Deserialize, Deserializer, Serialize};

use crate::compare::Try;
use crate::countdown::{Countdown, Counting};
use crate::narrow::{Expects, Step};

/// Everything said in an investigation is in `entries`, oldest first. One that has ended can be
/// opened again and added to.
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
    /// The least real one that any of it came from.
    #[serde(
        default,
        alias = "practice",
        skip_serializing_if = "CarKind::is_real",
        deserialize_with = "car_kind"
    )]
    pub car: CarKind,
}

/// Where traffic came from. Nothing but the first is evidence about the real car. From most to least
/// real.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CarKind {
    /// The car, or a bench with only our modules on it.
    #[default]
    Real,
    /// Made up, with the ids that the real one is thought to have.
    Fake,
    /// The same with every id hidden, so nothing known about the real one is right about it.
    Practice,
}

impl CarKind {
    pub fn is_real(&self) -> bool {
        *self == Self::Real
    }
}

/// Before there were other fake cars, this only said whether it was a practice car.
fn car_kind<'de, D: Deserializer<'de>>(read: D) -> Result<CarKind, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Written {
        Kind(CarKind),
        IsPractice(bool),
    }
    Ok(match Written::deserialize(read)? {
        Written::Kind(kind) => kind,
        Written::IsPractice(true) => CarKind::Practice,
        Written::IsPractice(false) => CarKind::Real,
    })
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
    /// A marker was early or late, and this is when it should have been. The last one for a marker
    /// counts, and the marker itself stays as it was made.
    Moved {
        marker: EntryNumber,
        from_us: u64,
        until_us: u64,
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
    /// What the right id should have done while something was tried. Together, in order, these are
    /// the steps that narrow down the ids.
    Test {
        expects: Expects,
        /// The markers that say when, or requests, which stand for every try at them.
        of: Vec<EntryNumber>,
        /// Why this test, for whoever is learning from it.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        why: String,
    },
    /// Something for the person to do or decide.
    Ask {
        text: String,
        /// When present, the question is whether the agent may send these. Yes approves them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        frames: Vec<Frame>,
        /// When present, the question is whether a button may be given this. Yes saves it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<Box<CarAction>>,
        /// How the app can lead the person through it, instead of them marking it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        countdown: Option<Countdown>,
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

    /// Whether frames are still being added to it, and things can still be tried.
    pub fn is_recording(&self) -> bool {
        self.info.ended_us.is_none()
    }

    /// Requests still waiting for the person, oldest first. Those from before it ended will never
    /// be answered.
    pub fn unanswered(&self) -> impl Iterator<Item = &Entry> {
        let current = |at_us| self.info.ended_us.is_none_or(|ended_us| at_us > ended_us);
        self.entries.iter().filter(move |entry| {
            matches!(entry.what, What::Ask { answer: None, .. }) && current(entry.at_us)
        })
    }

    /// What the person has finished since, oldest first.
    pub fn news(&self, since_us: u64) -> Vec<(u64, &Entry)> {
        let finished = |entry| Some((Entry::finished_us(entry)?, entry));
        let entries = self.entries.iter().filter_map(finished);
        let mut news: Vec<_> = entries.filter(|(at_us, _)| *at_us > since_us).collect();
        news.sort_by_key(|(at_us, _)| *at_us);
        news
    }

    /// Whether something is being marked right now.
    pub fn is_marking(&self) -> bool {
        let ongoing = |entry: &Entry| matches!(entry.what, What::Marker { lasted, .. } if lasted == Lasted::Ongoing);
        self.entries.iter().any(ongoing)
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
                return Err(format!(
                    "request {number} was not timed and no try at it was marked"
                ));
            }
            for marker in markers {
                tries.push((marker.number, self.when(marker)?));
            }
        }
        tries.sort_by_key(|(number, _)| *number);
        tries.dedup();
        Ok(tries)
    }

    /// When something marked was going on, as far as is known now.
    pub fn when(&self, marker: &Entry) -> Result<Try, String> {
        let made = marker.made()?;
        let moved = self
            .entries
            .iter()
            .rev()
            .find_map(|entry| match entry.what {
                What::Moved {
                    marker: number,
                    from_us,
                    until_us,
                } if number == marker.number => Some(Try { from_us, until_us }),
                _ => None,
            });
        Ok(moved.unwrap_or(made))
    }

    /// Says that a marker should have been at another time.
    pub(crate) fn move_marker(
        &mut self,
        at_us: u64,
        by: Author,
        number: EntryNumber,
        when: Try,
    ) -> Result<EntryNumber, String> {
        let marker = self.entry(number);
        marker
            .ok_or_else(|| format!("there is no entry {number}"))?
            .made()?;
        self.check_recorded(at_us, when)?;
        let Try { from_us, until_us } = when;
        let marker = number;
        let moved = What::Moved {
            marker,
            from_us,
            until_us,
        };
        Ok(self.add(at_us, by, moved))
    }

    /// Whether this lies within what has been recorded.
    pub(crate) fn check_recorded(&self, now_us: u64, when: Try) -> Result<(), String> {
        let until_us = self.info.ended_us.unwrap_or(now_us);
        let inside = when.from_us >= self.info.started_us && when.until_us <= until_us;
        match when.from_us < when.until_us && inside {
            true => Ok(()),
            false => Err("that is not a time in this recording".into()),
        }
    }

    /// Every test's tries in order, with a place held for one that has none yet.
    pub(crate) fn steps(&self) -> Vec<Step> {
        let mut steps = Vec::new();
        for entry in &self.entries {
            let What::Test { expects, of, .. } = &entry.what else {
                continue;
            };
            let mut number = 0;
            let mut step = |marker, when| {
                number += 1;
                Step {
                    test: entry.number,
                    expects: *expects,
                    number,
                    marker,
                    when,
                    left: 0,
                }
            };
            for &of in of {
                let Some(of) = self.entry(of) else { continue };
                let asked = match &of.what {
                    What::Ask { answer, .. } => Some(answer),
                    _ => None,
                };
                // Whatever was tried did not go as it was meant to.
                if matches!(asked, Some(Some(Answer { yes: false, .. }))) {
                    continue;
                }
                let tries: Vec<Step> = match asked {
                    Some(_) => self.tries_at(of.number).collect(),
                    None => vec![of],
                }
                .into_iter()
                .filter_map(|marker| Some(step(Some(marker.number), Some(self.when(marker).ok()?))))
                .collect();
                match (asked, expects) {
                    (Some(Some(answer)), Expects::Quiet) if tries.is_empty() => {
                        let when = Try {
                            from_us: of.at_us,
                            until_us: answer.at_us,
                        };
                        steps.push(step(None, Some(when)));
                    }
                    (Some(None), _) if tries.is_empty() => steps.push(step(None, None)),
                    _ => steps.extend(tries),
                }
            }
        }
        steps
    }

    /// Every time something was going on in the car. Quiet time is marked too, but is not that.
    pub fn marked(&self) -> Vec<Try> {
        let steps = self.steps().into_iter();
        let quiet = steps.filter(|step| step.expects == Expects::Quiet);
        let quiet: Vec<EntryNumber> = quiet.filter_map(|step| step.marker).collect();
        let markers = self.entries.iter();
        let markers = markers.filter(|entry| !quiet.contains(&entry.number));
        markers.filter_map(|entry| self.when(entry).ok()).collect()
    }

    /// What should come of something that was asked or marked, and why it was tried.
    pub fn test_of(&self, number: EntryNumber) -> Option<(Expects, &str)> {
        self.entries.iter().find_map(|entry| match &entry.what {
            What::Test { expects, of, why } if of.contains(&number) => {
                Some((*expects, why.as_str()))
            }
            _ => None,
        })
    }

    /// The plan of a request that is waiting to be done.
    pub fn countdown(&self, request: EntryNumber) -> Option<&Countdown> {
        match &self.entry(request)?.what {
            What::Ask {
                countdown,
                answer: None,
                ..
            } => countdown.as_ref(),
            _ => None,
        }
    }

    /// What led the person while a marker was made, or will lead them through a request. `None`
    /// when nothing said where anything should be.
    pub fn led_by(&self, number: EntryNumber) -> Option<&Countdown> {
        match &self.entry(number)?.what {
            What::Marker { ask, .. } => self.led_by((*ask)?),
            What::Ask { countdown, .. } => countdown.as_ref().filter(|plan| plan.leads()),
            _ => None,
        }
    }

    /// What a request that is waiting would let a button do.
    pub(crate) fn proposed(&self, request: EntryNumber) -> Option<&CarAction> {
        match &self.entry(request)?.what {
            What::Ask {
                action,
                answer: None,
                ..
            } => action.as_deref(),
            _ => None,
        }
    }

    /// Marks every try of a countdown that ran to its end, and answers its request.
    pub(crate) fn finish(&mut self, counting: Counting) -> Result<(), String> {
        let Counting { ask, started_us } = counting;
        let plan = self
            .countdown(ask)
            .cloned()
            .ok_or_else(|| format!("request {ask} has no countdown to finish"))?;
        for (index, Try { from_us, until_us }) in plan.tries(started_us).enumerate() {
            let marker = What::Marker {
                label: format!("Try {}", index + 1),
                ask: Some(ask),
                lasted: Lasted::Until(until_us),
            };
            self.add(from_us, Author::Person, marker);
        }
        let given = Answer {
            at_us: started_us + plan.length_us(),
            yes: true,
            text: String::new(),
        };
        self.answer(ask, given)
    }

    /// Asks for the same again, with the same test, and takes back that it was done.
    pub(crate) fn again(
        &mut self,
        number: EntryNumber,
        at_us: u64,
        by: Author,
    ) -> Result<EntryNumber, String> {
        let test = self.test_of(number);
        let test = test.map(|(expects, why)| (expects, why.to_owned()));
        let again = match self.what_mut(number) {
            Some(What::Ask {
                text,
                frames,
                action: None,
                countdown,
                answer: Some(answer),
            }) if frames.is_empty() => {
                answer.at_us = at_us;
                answer.yes = false;
                if answer.text.is_empty() {
                    answer.text = "It went wrong, so it is being done again".into();
                }
                What::Ask {
                    text: text.clone(),
                    frames: Vec::new(),
                    action: None,
                    countdown: countdown.clone(),
                    answer: None,
                }
            }
            _ => return Err(format!("entry {number} is not something that was done")),
        };
        let again = self.add(at_us, by, again);
        if let Some((expects, why)) = test {
            self.test(at_us, by, expects, vec![again], why)?;
        }
        Ok(again)
    }

    pub(crate) fn test(
        &mut self,
        at_us: u64,
        by: Author,
        expects: Expects,
        of: Vec<EntryNumber>,
        why: String,
    ) -> Result<EntryNumber, String> {
        if of.is_empty() {
            return Err("name the markers or requests to test".into());
        }
        for &number in &of {
            match self.entry(number).map(|entry| &entry.what) {
                Some(What::Marker { .. }) => {}
                Some(what) if what.is_to_do() => {}
                _ => return Err(format!("entry {number} is not something that was tried")),
            }
            if expects == Expects::Follow && self.led_by(number).is_none() {
                return Err(format!(
                    "nothing in entry {number} was there to be followed"
                ));
            }
            let another = self
                .entries
                .iter()
                .find(|entry| matches!(&entry.what, What::Test { of, .. } if of.contains(&number)));
            if let Some(another) = another {
                let another = another.number;
                return Err(format!("entry {number} is already tested by {another}"));
            }
        }
        Ok(self.add(at_us, by, What::Test { expects, of, why }))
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

    /// Whether a marker can be made by hand for this.
    pub(crate) fn check_ask(&self, number: EntryNumber) -> Result<(), String> {
        match self.entry(number).map(|entry| &entry.what) {
            Some(What::Ask { .. }) if self.led_by(number).is_some() => Err(format!(
                "request {number} has a target to follow, so only its countdown can mark it"
            )),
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

impl What {
    /// Whether it asks for something to be done in the car, and not only for a decision.
    pub fn is_to_do(&self) -> bool {
        matches!(self, Self::Ask { frames, action: None, .. } if frames.is_empty())
    }
}

impl Entry {
    /// When the person had done their part of it, if they have one and it is done.
    fn finished_us(&self) -> Option<u64> {
        match &self.what {
            What::Ask { answer, .. } => answer.as_ref().map(|answer| answer.at_us),
            _ if self.by != Author::Person => None,
            What::Marker { lasted, .. } => match lasted {
                Lasted::Moment => Some(self.at_us),
                Lasted::Until(until_us) => Some(*until_us),
                Lasted::Ongoing => None,
            },
            What::Moved { .. } | What::Note { .. } | What::Finding { .. } | What::Test { .. } => {
                Some(self.at_us)
            }
        }
    }

    /// When a marker was made, whether or not it has been moved since.
    pub fn made(&self) -> Result<Try, String> {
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
