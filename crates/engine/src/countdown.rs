//! Being told when to start and stop, so that nobody has to mark it by hand.
//!
//! What to do at any moment follows from the plan, when it began and the clock. Nothing is written
//! until the end, so one that is stopped leaves nothing behind.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::compare::Try;
use crate::investigation::EntryNumber;

/// Time to get ready before each try.
const READY_US: u64 = 3_000_000;
/// After each try, for the car to settle and the person to hear that it is over.
const LET_GO_US: u64 = 1_000_000;

/// How the app leads the person through what a request asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Countdown {
    /// Do it and keep doing it, several times.
    Hold { times: u32, hold_ms: u32 },
    /// Move something so that it keeps up with a target, which goes to and fro unevenly.
    Follow {
        seconds: u32,
        /// What its two ends are called, such as `Released` and `Halfway down`.
        low: String,
        high: String,
        /// It rests between its ends, as a steering wheel does, and not at the low one.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        from_middle: bool,
    },
    /// Turn something to each of these settings in turn.
    Settings { settings: Vec<i32>, each_ms: u32 },
}

/// Where the target is: how far through, then how far from the low end. Both were searched for so
/// that no wave of any speed is more than 0.65 like them, as [`crate::follow`] measures it, because
/// many things in a car go up and down by themselves.
const ONE_WAY: [(f64, f64); 8] = [
    (0., 0.),
    (0.2, 1.),
    (0.45, 0.),
    (0.57, 0.56),
    (0.67, 0.13),
    (0.89, 0.37),
    (0.97, 0.),
    (1., 0.),
];
const BOTH_WAYS: [(f64, f64); 8] = [
    (0., 0.5),
    (0.08, 0.26),
    (0.22, 0.85),
    (0.41, 0.),
    (0.61, 1.),
    (0.86, 0.79),
    (0.97, 0.5),
    (1., 0.5),
];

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
    /// How long ago this try began, which is below zero until it does.
    pub into_us: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    GetReady,
    /// Do what was asked, for as long as this lasts.
    Now,
    LetGo,
}

impl Countdown {
    pub(crate) fn check(&self) -> Result<(), String> {
        let fine = match self {
            Self::Hold { times, .. } if !(1..=10).contains(times) => {
                Err("a countdown has 1 to 10 tries")
            }
            // Some ids are sent only once or twice a second.
            Self::Hold { hold_ms, .. } if !(500..=60_000).contains(hold_ms) => {
                Err("each try lasts from half a second to a minute")
            }
            Self::Follow { seconds, .. } if !(10..=60).contains(seconds) => {
                Err("a target can be followed for 10 to 60 seconds")
            }
            Self::Follow { low, high, .. } if low.trim().is_empty() || high.trim().is_empty() => {
                Err("say what both ends are called")
            }
            Self::Settings { settings, .. } if !(4..=12).contains(&settings.len()) => {
                Err("go through 4 to 12 settings")
            }
            Self::Settings { settings, .. } if settings.windows(2).any(|it| it[0] == it[1]) => {
                Err("each setting has to differ from the one before it")
            }
            Self::Settings { each_ms, .. } if !(2000..=20_000).contains(each_ms) => {
                Err("each setting lasts from 2 to 20 seconds")
            }
            Self::Settings { settings, .. } => {
                let different: BTreeSet<_> = settings.iter().collect();
                match different.len() {
                    3.. => Ok(()),
                    _ => Err("use at least three different settings"),
                }
            }
            Self::Hold { .. } | Self::Follow { .. } => Ok(()),
        };
        fine.map_err(Into::into)
    }

    pub fn times(&self) -> u32 {
        match self {
            Self::Hold { times, .. } => *times,
            Self::Follow { .. } | Self::Settings { .. } => 1,
        }
    }

    /// How long each try lasts.
    pub fn try_us(&self) -> u64 {
        match self {
            Self::Hold { hold_ms, .. } => u64::from(*hold_ms) * 1000,
            Self::Follow { seconds, .. } => u64::from(*seconds) * 1_000_000,
            Self::Settings { settings, each_ms } => {
                settings.len() as u64 * u64::from(*each_ms) * 1000
            }
        }
    }

    fn turn_us(&self) -> u64 {
        READY_US + self.try_us() + LET_GO_US
    }

    pub fn length_us(&self) -> u64 {
        self.turn_us() * u64::from(self.times())
    }

    /// `None` once it is over.
    pub fn cue(&self, started_us: u64, now_us: u64) -> Option<Cue> {
        let since = now_us.saturating_sub(started_us);
        if since >= self.length_us() {
            return None;
        }
        let (turn, into) = (since / self.turn_us(), since % self.turn_us());
        let over = READY_US + self.try_us();
        let (doing, until) = match into {
            _ if into < READY_US => (Doing::GetReady, READY_US),
            _ if into < over => (Doing::Now, over),
            _ => (Doing::LetGo, self.turn_us()),
        };
        Some(Cue {
            doing,
            number: turn as u32 + 1,
            left_us: until - into,
            into_us: into as i64 - READY_US as i64,
        })
    }

    pub(crate) fn tries(&self, started_us: u64) -> impl Iterator<Item = Try> {
        let (turn_us, try_us) = (self.turn_us(), self.try_us());
        (0..u64::from(self.times())).map(move |turn| {
            let from_us = started_us + turn * turn_us + READY_US;
            Try {
                from_us,
                until_us: from_us + try_us,
            }
        })
    }

    /// Whether it says where something should be at each moment, and not only when to do it.
    pub fn leads(&self) -> bool {
        !matches!(self, Self::Hold { .. })
    }

    /// Where it leads to this long after a try began, which may be before it. From 0 at the low end
    /// to 1 at the high end, or a setting. `None` when it does not lead.
    pub fn target(&self, into_us: i64) -> Option<f64> {
        match self {
            Self::Hold { .. } => None,
            Self::Follow { from_middle, .. } => {
                let path = match from_middle {
                    true => &BOTH_WAYS,
                    false => &ONE_WAY,
                };
                let through = (into_us as f64 / self.try_us() as f64).clamp(0., 1.);
                let next = path.partition_point(|(at, _)| *at <= through);
                let (Some(from), Some(to)) = (path.get(next - 1), path.get(next)) else {
                    return path.last().map(|(_, place)| *place);
                };
                let part = (through - from.0) / (to.0 - from.0);
                // Starts and stops gently, as a hand does.
                let eased = part * part * (3. - 2. * part);
                Some(from.1 + (to.1 - from.1) * eased)
            }
            Self::Settings { settings, each_ms } => {
                let index = into_us.max(0) as usize / (*each_ms as usize * 1000);
                let setting = settings.get(index).or(settings.last())?;
                Some(f64::from(*setting))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: Countdown = Countdown::Hold {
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
        assert_eq!(at(30), Some((Doing::Now, 1, 20)));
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
            assert_eq!(doing(when.from_us), Some((Doing::Now, index + 1)));
            assert_eq!(doing(when.until_us - 1), Some((Doing::Now, index + 1)));
            assert_eq!(doing(when.until_us), Some((Doing::LetGo, index + 1)));
        }
    }

    #[test]
    fn a_plan_nobody_could_follow_is_refused() {
        let plan = |times, hold_ms| Countdown::Hold { times, hold_ms }.check();
        assert!(plan(1, 15_000).is_ok());
        assert!(plan(0, 2000).is_err());
        assert!(plan(11, 2000).is_err());
        assert!(plan(3, 100).is_err());
        assert!(plan(3, 61_000).is_err());
    }

    fn follow(seconds: u32, from_middle: bool) -> Countdown {
        Countdown::Follow {
            seconds,
            low: "Left".into(),
            high: "Right".into(),
            from_middle,
        }
    }

    fn settings(settings: &[i32]) -> Countdown {
        Countdown::Settings {
            settings: settings.to_vec(),
            each_ms: 3000,
        }
    }

    #[test]
    fn a_target_visits_both_ends_and_never_jumps() {
        for (from_middle, rest) in [(false, 0.), (true, 0.5)] {
            let plan = follow(20, from_middle);
            let at = |hundredths: i64| plan.target(hundredths * 10_000).unwrap();
            assert_eq!(
                (at(-50), at(0), at(2000), at(2100)),
                (rest, rest, rest, rest)
            );
            let path: Vec<f64> = (0..=2000).map(at).collect();
            assert_eq!(path.iter().copied().fold(1., f64::min), 0.);
            assert_eq!(path.iter().copied().fold(0., f64::max), 1.);
            // Slow enough for a hand: no more than half of its way in a second.
            assert!(path.windows(101).all(|it| (it[100] - it[0]).abs() < 0.5));
        }
        let steps = settings(&[1, 3, 2, 4]);
        let at = |tenths: i64| steps.target(tenths * 100_000);
        assert_eq!((at(-1), at(29), at(30)), (Some(1.), Some(1.), Some(3.)));
        assert_eq!((at(119), at(121)), (Some(4.), Some(4.)));
        assert_eq!(PLAN.target(0), None);
    }

    #[test]
    fn only_what_tells_something_can_be_followed() {
        assert!(follow(20, true).check().is_ok());
        assert!(follow(5, true).check().is_err());
        assert!(settings(&[1, 3, 2, 4]).check().is_ok());
        assert!(settings(&[1, 2, 1, 2]).check().is_err());
        assert!(settings(&[1, 2, 2, 3]).check().is_err());
        assert!(settings(&[1, 2, 3]).check().is_err());
    }

    #[test]
    fn every_kind_of_plan_is_read_back_as_it_was() {
        for plan in [PLAN, follow(20, true), settings(&[1, 3, 2, 4])] {
            let saved = toml::to_string(&plan).unwrap();
            assert_eq!(toml::from_str::<Countdown>(&saved).unwrap(), plan);
        }
        let before = toml::from_str::<Countdown>("times = 2\nhold_ms = 2000").unwrap();
        assert_eq!(before, PLAN);
    }
}
