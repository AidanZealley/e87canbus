//! Which ids changed while something was happening in the car?
//!
//! The same thing is tried several times and each try is marked. A bit counts when it changed from
//! its value just before every try, and when that would be surprising given how often it changes the
//! rest of the time. Counters and checksums change constantly, so they rule themselves out.

use std::collections::BTreeMap;

use cancraft_core::can::{Bus, CanId, Payload, TimedFrame};
use serde::Serialize;

/// People mark what they do a little early or late, so each try is widened by this much.
const SLACK_US: u64 = 500_000;
/// An id quiet for this long has stopped, so its next frame is news.
const SILENCE_US: u64 = 3_000_000;
/// How likely it may be that a bit's changes hit every try by luck. A few hundred bits change now
/// and then, so one or two may slip through. They have changes elsewhere, which ranks them last.
const LUCK: f64 = 0.01;

/// From when to when something was happening, by frame time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

/// What one id did, gathered in a single pass.
struct Seen {
    latest: Option<(u64, Payload)>,
    /// How often each bit changed outside the tries.
    flips: [u32; 64],
    appearances: u32,
    tries: Vec<InTry>,
}

#[derive(Default, Clone)]
struct InTry {
    before: Option<Payload>,
    /// Each new value, in order.
    during: Vec<Payload>,
    after: Option<Payload>,
    appeared: bool,
}

/// Frames must be in time order. `tries` may be in any order but should not overlap.
pub fn compare(frames: impl IntoIterator<Item = TimedFrame>, tries: &[Try]) -> Comparison {
    let mut tries = tries.to_vec();
    tries.sort_by_key(|it| it.from_us);
    let windows: Vec<Try> = tries
        .iter()
        .map(|it| Try {
            from_us: it.from_us.saturating_sub(SLACK_US),
            until_us: it.until_us + SLACK_US,
        })
        .collect();

    let mut seen: BTreeMap<(Bus, CanId), Seen> = BTreeMap::new();
    let (mut first_us, mut last_us) = (None, 0);
    // The first window that has not finished.
    let mut next = 0;
    for frame in frames {
        let at_us = frame.at_us;
        let first_us = *first_us.get_or_insert(at_us);
        last_us = at_us;
        while windows.get(next).is_some_and(|it| it.until_us < at_us) {
            next += 1;
        }
        let inside = windows.get(next).is_some_and(|it| it.from_us <= at_us);
        let id = seen
            .entry((frame.frame.bus, frame.frame.id))
            .or_insert_with(|| Seen::new(windows.len()));
        id.add(
            at_us,
            frame.frame.data,
            first_us,
            next,
            inside.then_some(next),
        );
    }

    let recorded = last_us.saturating_sub(first_us.unwrap_or(0));
    let busy: u64 = windows.iter().map(|it| it.until_us - it.from_us).sum();
    let quiet_us = recorded.saturating_sub(busy);
    let odds = Odds {
        quiet_us,
        windows: &windows,
    };
    let (mut changes, mut usual) = (Vec::new(), Vec::new());
    for ((bus, id), seen) in seen {
        match seen.verdict(&odds) {
            Verdict::Nothing => {}
            Verdict::Usual => usual.push((bus, id)),
            Verdict::Changed {
                appeared,
                bytes,
                elsewhere,
            } => changes.push(Change {
                bus,
                id,
                appeared,
                bytes,
                elsewhere,
            }),
        }
    }
    changes.sort_by_key(|change| change.elsewhere);
    Comparison {
        tries,
        quiet_us,
        changes,
        usual,
    }
}

struct Odds<'a> {
    quiet_us: u64,
    windows: &'a [Try],
}

impl Odds<'_> {
    /// Whether something that happened `elsewhere` times could well have hit every try by luck.
    fn likely_luck(&self, elsewhere: u32) -> bool {
        if elsewhere == 0 {
            return false;
        }
        let rate = f64::from(elsewhere) / self.quiet_us.max(1) as f64;
        let all: f64 = self
            .windows
            .iter()
            .map(|it| 1.0 - (-rate * (it.until_us - it.from_us) as f64).exp())
            .product();
        all > LUCK
    }
}

enum Verdict {
    Nothing,
    Usual,
    Changed {
        appeared: bool,
        bytes: Vec<ByteChange>,
        elsewhere: u32,
    },
}

impl Seen {
    fn new(tries: usize) -> Self {
        Self {
            latest: None,
            flips: [0; 64],
            appearances: 0,
            tries: vec![InTry::default(); tries],
        }
    }

    fn add(
        &mut self,
        at_us: u64,
        data: Payload,
        first_us: u64,
        finished: usize,
        window: Option<usize>,
    ) {
        let before = self.latest.replace((at_us, data));
        let silent_since = before.map_or(first_us, |(at_us, _)| at_us);
        let appeared = at_us - silent_since > SILENCE_US;
        let before = before.map(|(_, data)| data);
        // Whichever frame comes first after a try shows what it left behind.
        for done in self.tries[..finished].iter_mut().rev() {
            if done.after.is_some() {
                break;
            }
            done.after = Some(data);
        }
        let Some(window) = window else {
            self.appearances += u32::from(appeared);
            let flipped = before.map_or(0, |before| bits(before) ^ bits(data));
            for (bit, count) in self.flips.iter_mut().enumerate() {
                *count += (flipped >> bit & 1) as u32;
            }
            return;
        };
        let this = &mut self.tries[window];
        this.appeared |= appeared;
        if this.during.is_empty() {
            this.before = before;
        }
        if this.during.last() != Some(&data) {
            this.during.push(data);
        }
    }

    fn verdict(&self, odds: &Odds) -> Verdict {
        if self.tries.is_empty() {
            return Verdict::Nothing;
        }
        let in_every = self
            .tries
            .iter()
            .map(|it| {
                let before = it.before.map(bits);
                let changed = |data: &Payload| before.map_or(0, |before| bits(*data) ^ before);
                it.during.iter().map(changed).fold(0, |all, it| all | it)
            })
            .fold(u64::MAX, |all, it| all & it);
        let appeared = self.tries.iter().all(|it| it.appeared);
        if in_every == 0 && !appeared {
            return Verdict::Nothing;
        }
        let surprising: Vec<usize> = (0..64)
            .filter(|bit| in_every >> bit & 1 == 1 && !odds.likely_luck(self.flips[*bit]))
            .collect();
        let appeared = appeared && !odds.likely_luck(self.appearances);
        if surprising.is_empty() && !appeared {
            return Verdict::Usual;
        }
        let mask = surprising.iter().fold(0_u64, |mask, bit| mask | 1 << bit);
        let bytes = (0..8)
            .map(|index| (index, mask.to_le_bytes()[index]))
            .filter(|(_, mask)| *mask != 0)
            .map(|(index, mask)| ByteChange {
                index: index as u8,
                mask,
                values: self.tries.iter().map(|it| it.step(index, mask)).collect(),
            })
            .collect();
        let flips = surprising.iter().map(|bit| self.flips[*bit]).max();
        Verdict::Changed {
            appeared,
            bytes,
            elsewhere: flips.unwrap_or(self.appearances),
        }
    }
}

impl InTry {
    fn step(&self, index: usize, mask: u8) -> Step {
        let byte = |data: Payload| bits(data).to_le_bytes()[index] & mask;
        let before = self.before.map_or(0, byte);
        let during = self.during.iter().map(|data| byte(*data));
        Step {
            before,
            // The value furthest from where it started, when it passed through several.
            during: during
                .max_by_key(|value| (value ^ before).count_ones())
                .unwrap_or(before),
            after: self.after.map(byte),
        }
    }
}

fn bits(data: Payload) -> u64 {
    let mut bytes = [0; 8];
    let data = data.as_slice();
    bytes[..data.len()].copy_from_slice(data);
    u64::from_le_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cancraft_core::can::Frame;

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
        let found = compare(sorted(frames), &tries);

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
        assert_eq!(compare(sorted(frames), &tries).changes, []);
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
        let found = compare(sorted(frames), &tries);
        assert_eq!(found.changes.len(), 1);
        assert_eq!(found.changes[0].elsewhere, 2);
    }
}
