//! Which ids changed while something was happening in the car?
//!
//! The same thing is tried several times and each try is marked. A bit counts when it changed from
//! its value just before every try, and when that would be surprising given how often it changes the
//! rest of the time. Counters and checksums change constantly, so they rule themselves out.

use cancraft_core::can::{Bus, CanId, TimedFrame};
use serde::{Deserialize, Serialize};

use crate::history::History;
use crate::narrow::{Expects, Window, judge};

/// From when to when something was happening, by frame time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Try {
    pub from_us: u64,
    pub until_us: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Comparison {
    pub tries: Vec<Try>,
    /// Time recorded outside the tries. Under about ten seconds, noise is hard to recognise.
    pub quiet_us: u64,
    /// The least surprising last.
    pub changes: Vec<Change>,
    /// Ids that changed during every try but only as they always do.
    pub usual: Vec<(Bus, CanId)>,
}

/// One id that did something in every try.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change {
    pub bus: Bus,
    pub id: CanId,
    /// It was silent and began sending in every try.
    pub appeared: bool,
    /// The bits that changed in every try.
    pub bytes: Vec<ByteChange>,
    /// How often this also happened outside the tries.
    pub elsewhere: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ByteChange {
    pub index: u8,
    /// The bits that changed. Values show only these.
    pub mask: u8,
    /// One for each try.
    pub values: Vec<Step>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Step {
    pub before: u8,
    pub during: u8,
    /// `None` when the recording stopped first.
    pub after: Option<u8>,
}

/// Frames must be in time order. `tries` may be in any order but should not overlap. `marked` are
/// the other times when something was going on.
pub fn compare(
    frames: impl IntoIterator<Item = TimedFrame>,
    tries: &[Try],
    marked: &[Try],
) -> Comparison {
    let mut tries = tries.to_vec();
    tries.sort_by_key(|it| it.from_us);
    let windows: Vec<Window> = tries
        .iter()
        .map(|when| Window {
            expects: Expects::Change,
            when: *when,
            led_by: None,
        })
        .collect();
    let mut history = History::default();
    frames.into_iter().for_each(|frame| history.add(&frame));
    let judged = judge(&history, &windows, marked);
    let (mut changes, mut usual) = (Vec::new(), Vec::new());
    for id in judged.ids {
        if id.usual_every_time {
            usual.push(id.key());
        } else if id.out.is_none() {
            changes.extend(id.change);
        }
    }
    changes.sort_by_key(|change| change.elsewhere);
    Comparison {
        tries,
        quiet_us: judged.quiet_us,
        changes,
        usual,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cancraft_core::can::{Frame, Payload};

    const SECOND: u64 = 1_000_000;

    /// Repeatable, so a failure can be studied.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % sides
        }
    }

    fn frame(at_us: u64, bus: Bus, id: u16, data: &[u8]) -> TimedFrame {
        TimedFrame {
            at_us,
            frame: Frame {
                bus,
                id: CanId::new(id),
                data: Payload::new(data).unwrap(),
            },
            sent: false,
        }
    }

    /// A busy car for a minute: 90 ids, two thirds of them with counters, checksums and values
    /// that wander, at every rate from 10 ms to 1 s.
    fn noise() -> Vec<TimedFrame> {
        let mut dice = Dice(0x2545_F491_4F6C_DD1D);
        let mut frames = Vec::new();
        for number in 0..90_u16 {
            let bus = Bus::ALL[usize::from(number % 3)];
            let every = [10, 20, 50, 100, 200, 1000][usize::from(number % 6)] * 1000;
            let mut wander = 20_000 + dice.roll(20_000) as u16;
            let fixed = dice.roll(256) as u8;
            let mut at_us = dice.roll(every);
            for count in 0_u32.. {
                if at_us > 60 * SECOND {
                    break;
                }
                let mut data = [fixed; 8];
                if number % 3 != 0 || number % 2 == 0 {
                    wander = wander.wrapping_add(dice.roll(41) as u16).wrapping_sub(20);
                    data[0] = (count % 15) as u8;
                    data[2..4].copy_from_slice(&wander.to_le_bytes());
                    data[6] = count as u8;
                    data[7] = data[..7].iter().fold(0, |sum, byte| byte.wrapping_add(sum));
                }
                frames.push(frame(at_us, bus, 0x100 + number, &data));
                at_us += every + dice.roll(300);
            }
        }
        frames
    }

    /// What was really held, and what the person marked, which is late at both ends.
    fn holds() -> ([(u64, u64); 3], [Try; 3]) {
        let held = [(20, 22), (30, 31), (41, 43)].map(|(a, b)| (a * SECOND, b * SECOND));
        let marked = held.map(|(from, until)| Try {
            from_us: from + 200_000,
            until_us: until + 300_000,
        });
        (held, marked)
    }

    fn sorted(mut frames: Vec<TimedFrame>) -> Vec<TimedFrame> {
        frames.sort_by_key(|frame| frame.at_us);
        frames
    }

    #[test]
    fn a_held_button_a_toggled_light_and_a_wake_up_stand_out_from_noise() {
        let (held, tries) = holds();
        let is_held = |at| {
            held.iter()
                .any(|(from, until)| (*from..*until).contains(&at))
        };
        let presses = |at| held.iter().filter(|(from, _)| *from <= at).count() as u8;
        let mut frames = noise();
        for tick in 0..600_u64 {
            let at = tick * 100_000 + 7;
            let counter = (tick % 15) as u8;
            // The button shares its byte with a counter.
            let button = counter << 4 | 0x0C | u8::from(is_held(at));
            frames.push(frame(at, Bus::Kcan, 0x316, &[button, 0xFF]));
            let light = 0xE0 | (presses(at) % 2) << 2;
            frames.push(frame(at, Bus::Ptcan, 0x19E, &[counter, light]));
            if is_held(at) {
                frames.push(frame(at, Bus::Kcan, 0x0C0, &[1]));
            }
        }
        let found = compare(sorted(frames), &tries, &[]);

        let ids: Vec<u16> = found.changes.iter().map(|it| it.id.raw()).collect();
        assert_eq!(ids, [0x0C0, 0x316, 0x19E], "{:#?}", found.changes);
        assert!(found.changes[0].appeared);
        let step = |before, during, after| Step {
            before,
            during,
            after: Some(after),
        };
        let button = &found.changes[1].bytes;
        assert_eq!(button.len(), 1);
        assert_eq!((button[0].index, button[0].mask), (0, 1));
        assert_eq!(button[0].values, [step(0, 1, 0); 3]);
        let light = &found.changes[2].bytes;
        assert_eq!((light[0].index, light[0].mask), (1, 4));
        assert_eq!(
            light[0].values,
            [step(0, 4, 4), step(4, 0, 0), step(0, 4, 4)]
        );
        assert!(
            found.usual.len() > 30,
            "noise should be recognised as noise"
        );
    }

    #[test]
    fn a_change_missing_from_one_try_does_not_count() {
        let (held, tries) = holds();
        let mut frames = noise();
        for tick in 0..600_u64 {
            let at = tick * 100_000;
            let pressed = held[..2].iter().any(|(a, b)| (*a..*b).contains(&at));
            frames.push(frame(at, Bus::Kcan, 0x316, &[u8::from(pressed)]));
        }
        assert_eq!(compare(sorted(frames), &tries, &[]).changes, []);
    }

    #[test]
    fn an_unmarked_press_is_reported_but_does_not_hide_the_button() {
        let (held, tries) = holds();
        let mut frames = noise();
        for tick in 0..600_u64 {
            let at = tick * 100_000;
            let pressed = held.iter().any(|(a, b)| (*a..*b).contains(&at))
                || (50 * SECOND..51 * SECOND).contains(&at);
            frames.push(frame(at, Bus::Kcan, 0x316, &[u8::from(pressed)]));
        }
        let found = compare(sorted(frames), &tries, &[]);
        assert_eq!(found.changes.len(), 1);
        assert_eq!(found.changes[0].elsewhere, 2);
    }
}
