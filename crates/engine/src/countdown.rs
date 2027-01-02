//! Being told when to start and stop, so that nobody has to mark it by hand.
//!
//! What to do at any moment follows from the plan, when it began and the clock. Nothing is written
//! until the end, so one that is stopped leaves nothing behind.

use serde::{Deserialize, Serialize};

use crate::compare::Try;
use crate::investigation::EntryNumber;

/// Time to get ready before each try.
const READY_US: u64 = 3_000_000;
/// After each try, for the car to settle and the person to hear that it is over.
const LET_GO_US: u64 = 1_000_000;

/// How many times to do what a request asks for, and for how long.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Countdown {
    pub times: u32,
    pub hold_ms: u32,
}

/// The countdown that is under way. There is never more than one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counting {
    /// The request being tried.
    pub ask: EntryNumber,
    pub started_us: u64,
}

/// What to do at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cue {
    pub doing: Doing,
    /// Which try this is or comes next, from 1.
    pub number: u32,
    pub left_us: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    GetReady,
    /// Do what was asked, for as long as this lasts.
    Hold,
    LetGo,
}

impl Countdown {
    pub(crate) fn check(&self) -> Result<(), String> {
        match self {
            Self { times: 1..=10, .. } => {}
            _ => return Err("a countdown has 1 to 10 tries".into()),
        }
        match self.hold_ms {
            // Some ids are sent only once or twice a second.
            500..=60_000 => Ok(()),
            _ => Err("each try lasts from half a second to a minute".into()),
        }
    }

    fn hold_us(&self) -> u64 {
        u64::from(self.hold_ms) * 1000
    }

    fn turn_us(&self) -> u64 {
        READY_US + self.hold_us() + LET_GO_US
    }

    pub fn length_us(&self) -> u64 {
        self.turn_us() * u64::from(self.times)
    }

    /// `None` once it is over.
    pub fn cue(&self, started_us: u64, now_us: u64) -> Option<Cue> {
        let since = now_us.saturating_sub(started_us);
        if since >= self.length_us() {
            return None;
        }
        let (turn, into) = (since / self.turn_us(), since % self.turn_us());
        let held = READY_US + self.hold_us();
        let (doing, until) = match into {
            _ if into < READY_US => (Doing::GetReady, READY_US),
            _ if into < held => (Doing::Hold, held),
            _ => (Doing::LetGo, self.turn_us()),
        };
        Some(Cue {
            doing,
            number: turn as u32 + 1,
            left_us: until - into,
        })
    }

    pub(crate) fn tries(&self, started_us: u64) -> impl Iterator<Item = Try> {
        (0..u64::from(self.times)).map(move |turn| {
            let from_us = started_us + turn * self.turn_us() + READY_US;
            Try {
                from_us,
                until_us: from_us + self.hold_us(),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: Countdown = Countdown {
        times: 2,
        hold_ms: 2000,
    };

    #[test]
    fn every_moment_has_one_thing_to_do() {
        let at = |tenths: u64| {
            let cue = PLAN.cue(50_000_000, 50_000_000 + tenths * 100_000)?;
            Some((cue.doing, cue.number, cue.left_us / 100_000))
        };
        assert_eq!(at(0), Some((Doing::GetReady, 1, 30)));
        assert_eq!(at(29), Some((Doing::GetReady, 1, 1)));
        assert_eq!(at(30), Some((Doing::Hold, 1, 20)));
        assert_eq!(at(50), Some((Doing::LetGo, 1, 10)));
        assert_eq!(at(60), Some((Doing::GetReady, 2, 30)));
        assert_eq!(at(119), Some((Doing::LetGo, 2, 1)));
        assert_eq!(at(120), None);
    }

    #[test]
    fn what_is_marked_is_what_was_shown() {
        let tries: Vec<Try> = PLAN.tries(7).collect();
        assert_eq!(tries.len(), 2);
        for (index, when) in tries.iter().enumerate() {
            let doing = |at| PLAN.cue(7, at).map(|cue| (cue.doing, cue.number as usize));
            assert_eq!(doing(when.from_us - 1), Some((Doing::GetReady, index + 1)));
            assert_eq!(doing(when.from_us), Some((Doing::Hold, index + 1)));
            assert_eq!(doing(when.until_us - 1), Some((Doing::Hold, index + 1)));
            assert_eq!(doing(when.until_us), Some((Doing::LetGo, index + 1)));
        }
    }

    #[test]
    fn a_plan_nobody_could_follow_is_refused() {
        let plan = |times, hold_ms| Countdown { times, hold_ms }.check();
        assert!(plan(1, 15_000).is_ok());
        assert!(plan(0, 2000).is_err());
        assert!(plan(11, 2000).is_err());
        assert!(plan(3, 100).is_err());
        assert!(plan(3, 61_000).is_err());
    }
}
