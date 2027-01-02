//! The last minute of every id, for looking at one of them closely.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use cancraft_core::can::{Payload, TimedFrame};
use gpui_kit::{App, AppContext as _, Context, Entity};
use tokio::sync::broadcast::error::RecvError;

use crate::known::Key;
use crate::live::{Live, buses};

/// How far back an id's history goes. Three full buses fill this with about 15 MB.
pub const SPAN_US: u64 = 60_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    pub at_us: u64,
    pub data: Payload,
}

/// Oldest first. An id that stops talking keeps the last minute of what it said.
pub type Samples = BTreeMap<Key, VecDeque<Sample>>;

#[derive(Default)]
pub struct History {
    /// Shared only while the traffic page is paused on it. Recording then carries on in a copy.
    samples: Arc<Samples>,
    /// When frames last went missing because this window could not keep up.
    gap_us: Option<u64>,
}

impl History {
    /// The only writer of the history, for as long as the entity lives.
    pub fn follow(live: &Entity<Live>, cx: &mut App) -> Entity<Self> {
        let engine = live.read(cx).engine().clone();
        cx.new(|cx: &mut Context<Self>| {
            let (Some(mut frames), mut state) = (engine.frames(), engine.state()) else {
                return Self::default();
            };
            cx.spawn(async move |this, cx| {
                let mut behind = false;
                loop {
                    let heard = tokio::select! {
                        biased;
                        heard = frames.recv() => heard,
                        changed = state.changed() => {
                            if changed.is_err() {
                                return;
                            }
                            // The next hub may be a different car, or a simulated one.
                            if buses(&state.borrow_and_update()).is_empty() {
                                frames = frames.resubscribe();
                                if this.update(cx, |this, _| *this = Self::default()).is_err() {
                                    return;
                                }
                            }
                            continue;
                        }
                    };
                    match heard {
                        Ok(frames) => {
                            let updated = this.update(cx, |this, _| {
                                if std::mem::take(&mut behind) {
                                    this.gap_us = frames.first().map(|frame| frame.at_us);
                                }
                                this.record(&frames);
                            });
                            if updated.is_err() {
                                return;
                            }
                        }
                        Err(RecvError::Lagged(_)) => behind = true,
                        Err(RecvError::Closed) => return,
                    }
                }
            })
            .detach();
            Self::default()
        })
    }

    pub fn samples(&self) -> &Arc<Samples> {
        &self.samples
    }

    pub fn gap_us(&self) -> Option<u64> {
        self.gap_us
    }

    fn record(&mut self, frames: &[TimedFrame]) {
        let all = Arc::make_mut(&mut self.samples);
        for frame in frames {
            let samples = all.entry((frame.frame.bus, frame.frame.id)).or_default();
            samples.push_back(Sample {
                at_us: frame.at_us,
                data: frame.frame.data,
            });
            let oldest = frame.at_us.saturating_sub(SPAN_US);
            while samples.front().is_some_and(|sample| sample.at_us < oldest) {
                samples.pop_front();
            }
        }
    }
}

/// The shape of a value over time in at most `columns` steps, as points from 0 to 1 across.
///
/// Each column keeps its lowest and highest value in the order they happened, so a spike is never
/// lost however many samples share a pixel.
pub fn outline(
    values: impl Iterator<Item = (u64, f64)>,
    from_us: u64,
    columns: usize,
) -> Vec<(f32, f64)> {
    let mut points = Vec::with_capacity(columns * 2);
    let mut current: Option<(u64, [(f32, f64); 2])> = None;
    for (at_us, value) in values {
        let across = at_us.saturating_sub(from_us) as f64 / SPAN_US as f64;
        let column = (across * columns as f64) as u64;
        let point = (across as f32, value);
        match &mut current {
            Some((same, [low, high])) if *same == column => {
                if value < low.1 {
                    *low = point;
                }
                if value > high.1 {
                    *high = point;
                }
            }
            _ => {
                points.extend(current.into_iter().flat_map(in_order));
                current = Some((column, [point, point]));
            }
        }
    }
    points.extend(current.into_iter().flat_map(in_order));
    points
}

fn in_order((_, [low, high]): (u64, [(f32, f64); 2])) -> impl Iterator<Item = (f32, f64)> {
    let (first, last) = if low.0 <= high.0 {
        (low, high)
    } else {
        (high, low)
    };
    std::iter::once(first).chain((first != last).then_some(last))
}

/// How many times each bit changed, by DBC bit number: bit 0 of byte 0 first.
pub fn flips<'a>(samples: impl Iterator<Item = &'a Sample>) -> [u32; 64] {
    let mut counts = [0; 64];
    let mut before: Option<&Sample> = None;
    for sample in samples {
        if let Some(before) = before {
            let pairs = before.data.as_slice().iter().zip(sample.data.as_slice());
            for (byte, (old, new)) in pairs.enumerate() {
                for bit in 0..8 {
                    counts[byte * 8 + bit] += u32::from((old ^ new) >> bit & 1);
                }
            }
        }
        before = Some(sample);
    }
    counts
}

/// How far back [`changes_over_time`] looks.
const RECENT_US: u64 = 30_000_000;
pub const BARS: usize = 40;

/// How many times the data changed in each slice of the last 30 seconds, oldest first.
/// Differences only in `ignored` bytes do not count.
pub fn changes_over_time(samples: &VecDeque<Sample>, ignored: u8, now_us: u64) -> [u32; BARS] {
    // Slices start at fixed times, so a bar moves along without changing height.
    let slice = |at_us: u64| at_us / (RECENT_US / BARS as u64);
    let newest = slice(now_us);
    let mut bars = [0; BARS];
    let mut after: Option<&Sample> = None;
    for sample in samples.iter().rev() {
        if let Some(after) = after.replace(sample) {
            let age = newest.saturating_sub(slice(after.at_us)) as usize;
            if age >= BARS {
                break;
            }
            bars[BARS - 1 - age] += u32::from(differs(&sample.data, &after.data, ignored));
        }
    }
    bars
}

/// How many of those slices the id has been around for.
pub fn bars_heard(samples: &VecDeque<Sample>, now_us: u64) -> usize {
    let first = samples.front().map_or(now_us, |sample| sample.at_us);
    let slices = now_us.saturating_sub(first) / (RECENT_US / BARS as u64) + 1;
    BARS.min(slices as usize)
}

fn differs(old: &Payload, new: &Payload, ignored: u8) -> bool {
    (0..8).any(|byte| {
        ignored >> byte & 1 == 0 && old.as_slice().get(byte) != new.as_slice().get(byte)
    })
}

/// The latest different data, newest first. Differences only in `ignored` bytes do not count.
pub fn changes(samples: &VecDeque<Sample>, ignored: u8, limit: usize) -> Vec<Sample> {
    let mut found = Vec::new();
    for index in (0..samples.len()).rev() {
        let sample = samples[index];
        let before = index.checked_sub(1).map(|before| samples[before]);
        if before.is_none_or(|before| differs(&before.data, &sample.data, ignored)) {
            found.push(sample);
            if found.len() == limit {
                break;
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use cancraft_core::can::{Bus, CanId, Frame};

    const KEY: Key = (Bus::Kcan, CanId::new(0x1A0));
    const SECOND: u64 = 1_000_000;

    fn frame(at_us: u64, data: &str) -> TimedFrame {
        let (bus, id) = KEY;
        let data = data.parse().unwrap();
        TimedFrame {
            at_us,
            frame: Frame { bus, id, data },
            sent: false,
        }
    }

    fn samples(frames: &[(u64, &str)]) -> VecDeque<Sample> {
        let mut history = History::default();
        for (at_us, data) in frames {
            history.record(&[frame(*at_us, data)]);
        }
        history.samples()[&KEY].clone()
    }

    #[test]
    fn a_minute_is_kept_and_a_pause_keeps_its_own() {
        let mut history = History::default();
        history.record(&[frame(SECOND, "01"), frame(2 * SECOND, "02")]);
        let paused = history.samples().clone();
        history.record(&[frame(62 * SECOND, "03")]);
        let times = |samples: &Samples| samples[&KEY].iter().map(|it| it.at_us).collect::<Vec<_>>();
        assert_eq!(times(history.samples()), [2 * SECOND, 62 * SECOND]);
        assert_eq!(times(&paused), [SECOND, 2 * SECOND]);
    }

    #[test]
    fn a_short_spike_survives_being_drawn_small() {
        let quiet = (0..6_000).map(|index| (index * 10_000, 0.0));
        let values = quiet.map(|(at, value)| (at, if at == 30_000_000 { 9.0 } else { value }));
        let points = outline(values, 0, 100);
        assert!(points.len() <= 200);
        assert_eq!(points.iter().filter(|point| point.1 == 9.0).count(), 1);
        assert!(points.is_sorted_by(|a, b| a.0 <= b.0));
    }

    #[test]
    fn bits_are_counted_by_their_dbc_number() {
        let samples = samples(&[(1, "00 00"), (2, "01 80"), (3, "00 80")]);
        let counts = flips(samples.iter());
        assert_eq!((counts[0], counts[15]), (2, 1));
        assert_eq!(counts.iter().sum::<u32>(), 3);
    }

    #[test]
    fn bars_show_when_the_data_changed() {
        let samples = samples(&[
            (SECOND, "00 00"),
            (29 * SECOND, "00 01"),
            (30 * SECOND, "01 01"),
        ]);
        let bars = |ignored, now| {
            let bars = changes_over_time(&samples, ignored, now);
            let bars = bars.into_iter().enumerate();
            bars.filter(|(_, count)| *count > 0).collect::<Vec<_>>()
        };
        assert_eq!(bars(0, 30 * SECOND), [(37, 1), (39, 1)]);
        assert_eq!(bars(0b1, 30 * SECOND), [(37, 1)]);
        assert_eq!(bars(0, 59 * SECOND), [(1, 1)]);
    }

    #[test]
    fn ignored_bytes_do_not_fill_the_list_of_changes() {
        let samples = samples(&[(1, "00 AA"), (2, "01 AA"), (3, "02 BB"), (4, "03 BB")]);
        let times = |ignored, limit| {
            let found = changes(&samples, ignored, limit);
            found.iter().map(|it| it.at_us).collect::<Vec<_>>()
        };
        assert_eq!(times(0, 2), [4, 3]);
        assert_eq!(times(0b1, 9), [3, 1]);
    }
}
