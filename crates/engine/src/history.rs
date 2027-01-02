//! What every id said in a recording, kept so that any moment of it can be looked up quickly.
//! [`crate::narrow`] judges it.

use std::collections::BTreeMap;
use std::ops::Range;

use cancraft_core::can::{Bus, CanId, Payload, TimedFrame};

use crate::compare::{Step as Values, Try};

/// An id quiet for this long has stopped, so its next frame is news.
pub(crate) const SILENCE_US: u64 = 3_000_000;

/// What every id said, leaving out repeats.
#[derive(Debug, Clone, Default)]
pub struct History {
    pub(crate) ids: BTreeMap<(Bus, CanId), Id>,
    pub(crate) first_us: Option<u64>,
    pub(crate) last_us: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct Id {
    first_us: u64,
    last_us: u64,
    count: u64,
    changes: Vec<Said>,
}

/// New data, or the first frame after a silence.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Said {
    pub at_us: u64,
    pub bits: u64,
    pub appeared: bool,
}

impl History {
    /// Frames must be in time order.
    pub fn add(&mut self, frame: &TimedFrame) {
        let at_us = frame.at_us;
        let first_us = *self.first_us.get_or_insert(at_us);
        self.last_us = at_us;
        let key = (frame.frame.bus, frame.frame.id);
        let id = self.ids.entry(key).or_insert_with(|| Id {
            first_us: at_us,
            last_us: first_us,
            count: 0,
            changes: Vec::new(),
        });
        let appeared = at_us.saturating_sub(id.last_us) > SILENCE_US;
        let bits = bits(frame.frame.data);
        if appeared || id.changes.last().is_none_or(|last| last.bits != bits) {
            id.changes.push(Said {
                at_us,
                bits,
                appeared,
            });
        }
        id.last_us = at_us;
        id.count += 1;
    }

    pub fn last_us(&self) -> u64 {
        self.last_us
    }

    /// The values of some of an id's bits over a while, from the one it began with.
    pub fn values(&self, bus: Bus, id: CanId, mask: u64, between: Range<u64>) -> Vec<(u64, u64)> {
        let Some(id) = self.ids.get(&(bus, id)) else {
            return Vec::new();
        };
        let mut values: Vec<(u64, u64)> = Vec::new();
        let before = id.before(between.start);
        for said in before.iter().chain(id.during(between.start, between.end)) {
            let value = said.bits & mask;
            if values.last().is_none_or(|(_, last)| *last != value) {
                values.push((said.at_us.max(between.start), value));
            }
        }
        values
    }
}

impl Id {
    fn before(&self, at_us: u64) -> Option<Said> {
        let index = self.changes.partition_point(|said| said.at_us < at_us);
        index.checked_sub(1).map(|index| self.changes[index])
    }

    fn during(&self, from_us: u64, until_us: u64) -> &[Said] {
        let from = self.changes.partition_point(|said| said.at_us < from_us);
        let until = self.changes.partition_point(|said| said.at_us <= until_us);
        &self.changes[from..until.max(from)]
    }

    /// Its data at each of these moments, which are in order. `None` unless it was heard from the
    /// first of them.
    pub fn at(&self, moments: impl Iterator<Item = u64>) -> Option<Vec<u64>> {
        let mut next = 0;
        let said = moments.map(|at_us| {
            while self.changes.get(next).is_some_and(|it| it.at_us <= at_us) {
                next += 1;
            }
            Some(self.changes[next.checked_sub(1)?].bits)
        });
        said.collect()
    }

    pub fn in_try(&self, window: Try) -> InTry<'_> {
        let before = self.before(window.from_us).map(|said| said.bits);
        let during = self.during(window.from_us, window.until_us);
        let flipped = during.iter().fold(0, |all, said| {
            all | before.map_or(0, |before| before ^ said.bits)
        });
        // Whatever comes first after it shows what it left behind. Repeats are not kept, so this is
        // where a repeat would have been.
        let every = (self.last_us - self.first_us) / self.count.saturating_sub(1).max(1);
        let settled = window.until_us + every + every / 2;
        let after = self.before(settled + 1).map(|said| said.bits);
        InTry {
            before,
            during,
            flipped,
            appeared: during.iter().any(|said| said.appeared),
            after: after.filter(|_| self.last_us > window.until_us),
        }
    }

    /// How often each bit changed, and how often it began sending, outside these windows.
    pub fn elsewhere(&self, windows: &[Try]) -> ([u32; 64], u32) {
        let (mut flips, mut appearances) = ([0; 64], 0);
        let mut next = 0;
        let mut before: Option<u64> = None;
        for said in &self.changes {
            while windows.get(next).is_some_and(|it| it.until_us < said.at_us) {
                next += 1;
            }
            let was = before.replace(said.bits);
            if windows.get(next).is_some_and(|it| it.from_us <= said.at_us) {
                continue;
            }
            appearances += u32::from(said.appeared);
            let mut flipped = was.map_or(0, |was| was ^ said.bits);
            while flipped != 0 {
                flips[flipped.trailing_zeros() as usize] += 1;
                flipped &= flipped - 1;
            }
        }
        (flips, appearances)
    }
}

pub(crate) struct InTry<'a> {
    pub before: Option<u64>,
    pub during: &'a [Said],
    /// The bits that were ever other than before.
    pub flipped: u64,
    pub appeared: bool,
    pub after: Option<u64>,
}

impl InTry<'_> {
    pub fn values(&self, index: usize, mask: u8) -> Values {
        let byte = |bits: u64| bits.to_le_bytes()[index] & mask;
        let before = self.before.map_or(0, byte);
        Values {
            before,
            // The value furthest from where it started, when it passed through several.
            during: self
                .during
                .iter()
                .map(|said| byte(said.bits))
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
