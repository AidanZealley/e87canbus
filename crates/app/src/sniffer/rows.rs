//! Which ids the sniffer shows, in what order, and which of their bytes stand out.
//!
//! Plain data: the page feeds it traces and the table draws what it says.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;

use e87_core::can::Bus;
use e87_engine::{State, Trace, TraceRow};

use super::history::Samples;
use crate::known::{Key, known};

/// How long a changed byte takes to fade back to normal.
const FADE_US: u64 = 1_500_000;
/// How recently a byte must have changed for its id to pass the "changing" filter. Longer than the
/// fade so rows do not jump about.
const CHANGING_US: u64 = 5_000_000;
/// Bytes that changed this recently are what "ignore" means by "changing now".
const BUSY_US: u64 = 10_000_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Listed {
    #[default]
    All,
    Known,
    Unknown,
    /// Only ids the agent has pointed out.
    PointedOut,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filter {
    pub bus: Option<Bus>,
    pub listed: Listed,
    /// Only ids with a byte that changed in the last few seconds.
    pub changing: bool,
    /// Matches ids, names and senders.
    pub text: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    /// By bus, then id, which never moves a row.
    #[default]
    Id,
    Name,
    /// Most frequent first.
    Rate,
    Count,
}

pub struct Rows {
    state: Arc<State>,
    trace: Arc<Trace>,
    /// The present by the clock that stamps frames, or the moment of pausing.
    now_us: u64,
    /// The history as it was on pausing. Present only while paused.
    held: Option<Arc<Samples>>,
    filter: Filter,
    sort: Sort,
    reversed: bool,
    /// Bytes the user asked not to hear about, one bit each.
    ignored: BTreeMap<Key, u8>,
    keys: Vec<Key>,
}

impl Rows {
    pub fn new(state: Arc<State>) -> Self {
        Self {
            state,
            trace: Arc::default(),
            now_us: 0,
            held: None,
            filter: Filter::default(),
            sort: Sort::default(),
            reversed: false,
            ignored: BTreeMap::new(),
            keys: Vec::new(),
        }
    }

    /// Shows a newer trace, unless paused. Returns whether rows came, went or moved.
    pub fn show(&mut self, trace: Arc<Trace>, now_us: u64) -> bool {
        if self.is_paused() {
            return false;
        }
        (self.trace, self.now_us) = (trace, now_us);
        self.arrange()
    }

    pub fn set_state(&mut self, state: Arc<State>) -> bool {
        self.state = state;
        self.arrange()
    }

    /// Keeps the current moment on screen.
    pub fn pause(&mut self, history: Arc<Samples>) {
        self.held = Some(history);
    }

    /// The next trace replaces what was held.
    pub fn resume(&mut self) {
        self.held = None;
    }

    pub fn is_paused(&self) -> bool {
        self.held.is_some()
    }

    pub fn held(&self) -> Option<&Arc<Samples>> {
        self.held.as_ref()
    }

    pub fn now_us(&self) -> u64 {
        self.now_us
    }

    pub fn filter(&self) -> &Filter {
        &self.filter
    }

    pub fn set_filter(&mut self, filter: Filter) -> bool {
        self.filter = filter;
        self.arrange()
    }

    pub fn set_sort(&mut self, sort: Sort, reversed: bool) {
        (self.sort, self.reversed) = (sort, reversed);
        self.arrange();
    }

    /// Stops highlighting everything that is busy now, so that whatever changes next stands out.
    pub fn ignore_busy(&mut self) -> bool {
        for (key, row) in &self.trace.rows {
            let busy = self.changed_within(row, BUSY_US);
            if busy != 0 {
                *self.ignored.entry(*key).or_default() |= busy;
            }
        }
        self.arrange()
    }

    pub fn ignore_nothing(&mut self) -> bool {
        self.ignored.clear();
        self.arrange()
    }

    /// One bit for each of this id's bytes that is ignored.
    pub fn ignored(&self, key: Key) -> u8 {
        self.ignored.get(&key).copied().unwrap_or_default()
    }

    pub fn ignored_bytes(&self) -> u32 {
        self.ignored.values().map(|bytes| bytes.count_ones()).sum()
    }

    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    /// Ids heard, whether or not the filter lets them through.
    pub fn heard(&self) -> usize {
        self.trace.rows.len()
    }

    pub fn row(&self, key: Key) -> Option<&TraceRow> {
        self.trace.rows.get(&key)
    }

    pub fn is_pointed_out(&self, key: Key) -> bool {
        self.state.highlights.contains(&key)
    }

    pub fn state(&self) -> &Arc<State> {
        &self.state
    }

    /// How strongly one byte stands out: 1 when it has just changed, 0 once it has faded.
    pub fn freshness(&self, key: Key, byte: usize) -> f32 {
        let ignored = self.ignored(key);
        let Some(row) = self
            .trace
            .rows
            .get(&key)
            .filter(|_| ignored >> byte & 1 == 0)
        else {
            return 0.0;
        };
        match row.changed_us[byte] {
            0 => 0.0,
            changed => {
                let age = self.now_us.saturating_sub(changed);
                1.0 - (age as f32 / FADE_US as f32).min(1.0)
            }
        }
    }

    /// One bit for each byte that changed in the last `span_us`.
    fn changed_within(&self, row: &TraceRow, span_us: u64) -> u8 {
        let since = self.now_us.saturating_sub(span_us);
        row.changed_us
            .iter()
            .enumerate()
            .filter(|(_, changed)| **changed != 0 && **changed >= since)
            .fold(0, |bytes, (index, _)| bytes | 1 << index)
    }

    fn admits(&self, key: Key, row: &TraceRow) -> bool {
        let filter = &self.filter;
        if filter.bus.is_some_and(|bus| bus != key.0) {
            return false;
        }
        if filter.changing {
            let ignored = self.ignored(key);
            if self.changed_within(row, CHANGING_US) & !ignored == 0 {
                return false;
            }
        }
        if filter.listed == Listed::All && filter.text.is_empty() {
            return true;
        }
        let known = known(&self.state, key);
        match filter.listed {
            Listed::Known if known.is_none() => return false,
            Listed::Unknown if known.is_some() => return false,
            Listed::PointedOut if !self.is_pointed_out(key) => return false,
            Listed::All | Listed::Known | Listed::Unknown | Listed::PointedOut => {}
        }
        let text = filter.text.trim().to_lowercase();
        key.1.to_string().to_lowercase().contains(&text)
            || known.is_some_and(|known| {
                known.name(&self.state).to_lowercase().contains(&text)
                    || known
                        .sender(&self.state)
                        .is_some_and(|sender| sender.to_lowercase().contains(&text))
            })
    }

    fn arrange(&mut self) -> bool {
        let mut keys: Vec<Key> = self
            .trace
            .rows
            .iter()
            .filter(|(key, row)| self.admits(**key, row))
            .map(|(key, _)| *key)
            .collect();
        let rows = &self.trace.rows;
        // These sorts are stable, so ties stay in id order.
        match self.sort {
            Sort::Id => {}
            Sort::Name => keys.sort_by_cached_key(|key| {
                // Unnamed ids go last.
                let name = known(&self.state, *key).map(|it| it.name(&self.state).to_lowercase());
                (name.is_none(), name)
            }),
            Sort::Rate => keys.sort_by(|a, b| {
                let every = |key: &Key| rows[key].every_ms.unwrap_or(f32::INFINITY);
                every(a).partial_cmp(&every(b)).unwrap_or(Ordering::Equal)
            }),
            Sort::Count => keys.sort_by_key(|key| rows[key].count),
        }
        if self.reversed {
            keys.reverse();
        }
        let moved = keys != self.keys;
        self.keys = keys;
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use e87_core::can::{CanId, Frame, TimedFrame};
    use e87_core::catalogue::{Messages, Units};

    const SPEED: Key = (Bus::Kcan, CanId::new(0x1A0));
    const MYSTERY: Key = (Bus::Ptcan, CanId::new(0x0A8));
    const SECOND: u64 = 1_000_000;

    fn state() -> Arc<State> {
        let messages = Messages::parse(
            r#"
            [[message]]
            bus = "kcan"
            id = "0x1A0"
            name = "Road speed"
            confidence = "reported"
            sender = "dsc"
            "#,
        );
        let units = Units::parse(
            r#"
            [[unit]]
            key = "dsc"
            name = "Stability control"
            buses = ["ptcan"]
            address = 0x29
            "#,
        );
        Arc::new(State {
            messages: messages.unwrap(),
            units: units.unwrap(),
            ..crate::tests::state()
        })
    }

    fn row((bus, id): Key, count: u64, changed_us: [u64; 8]) -> TraceRow {
        let data = [0; 8].into();
        TraceRow {
            latest: TimedFrame {
                at_us: 0,
                frame: Frame { bus, id, data },
                sent: false,
            },
            count,
            every_ms: Some(1000.0 / count as f32),
            changed_us,
        }
    }

    /// At ten seconds: byte 0 of the speed changes constantly, byte 2 of the mystery once, at 8 s.
    fn rows() -> Rows {
        let mut rows = Rows::new(state());
        rows.show(trace(10 * SECOND, 8 * SECOND), 10 * SECOND);
        rows
    }

    fn trace(speed_us: u64, mystery_us: u64) -> Arc<Trace> {
        let mut trace = Trace::default();
        let speed = [speed_us, 0, 0, 0, 0, 0, 0, 0];
        let mystery = [0, 0, mystery_us, 0, 0, 0, 0, 0];
        trace.rows.insert(SPEED, row(SPEED, 50, speed));
        trace.rows.insert(MYSTERY, row(MYSTERY, 100, mystery));
        Arc::new(trace)
    }

    fn filtered(filter: Filter) -> Vec<Key> {
        let mut rows = rows();
        rows.set_filter(filter);
        rows.keys().to_vec()
    }

    #[test]
    fn filters_narrow_the_list() {
        assert_eq!(filtered(Filter::default()), [SPEED, MYSTERY]);
        let bus = Some(Bus::Ptcan);
        assert_eq!(
            filtered(Filter {
                bus,
                ..Default::default()
            }),
            [MYSTERY]
        );
        let listed = |listed| {
            filtered(Filter {
                listed,
                ..Default::default()
            })
        };
        assert_eq!(listed(Listed::Known), [SPEED]);
        assert_eq!(listed(Listed::Unknown), [MYSTERY]);
        let text = |text: &str| {
            let text = text.into();
            filtered(Filter {
                text,
                ..Default::default()
            })
        };
        assert_eq!(text("road"), [SPEED]);
        assert_eq!(text("stability"), [SPEED], "by the unit that sends it");
        assert_eq!(text("0a8"), [MYSTERY]);
        assert!(text("nothing like this").is_empty());
    }

    #[test]
    fn a_changed_byte_stands_out_then_fades() {
        let mut rows = rows();
        assert_eq!(rows.freshness(SPEED, 0), 1.0);
        assert_eq!(rows.freshness(SPEED, 1), 0.0, "never changed");
        assert_eq!(rows.freshness(MYSTERY, 2), 0.0, "faded already");
        rows.show(trace(10 * SECOND, 8 * SECOND), 10 * SECOND + FADE_US / 2);
        assert!((rows.freshness(SPEED, 0) - 0.5).abs() < 0.01);
    }

    #[test]
    fn ignoring_what_is_busy_leaves_only_what_changes_next() {
        let mut rows = rows();
        rows.set_filter(Filter {
            changing: true,
            ..Default::default()
        });
        // The mystery byte last changed 40 s ago, so it is not part of the noise.
        rows.show(trace(50 * SECOND, 8 * SECOND), 50 * SECOND);
        assert_eq!(rows.keys(), [SPEED]);
        rows.ignore_busy();
        assert!(rows.keys().is_empty());
        rows.show(trace(51 * SECOND, 51 * SECOND), 51 * SECOND);
        assert_eq!(rows.keys(), [MYSTERY]);
        assert_eq!(rows.freshness(SPEED, 0), 0.0);
        rows.ignore_nothing();
        assert_eq!(rows.keys(), [SPEED, MYSTERY]);
    }

    #[test]
    fn pausing_keeps_the_moment() {
        let mut rows = rows();
        rows.pause(Arc::default());
        rows.show(trace(20 * SECOND, 20 * SECOND), 20 * SECOND);
        assert_eq!(rows.now_us, 10 * SECOND);
        // Filters still work on what is frozen.
        rows.set_filter(Filter {
            bus: Some(Bus::Kcan),
            ..Default::default()
        });
        assert_eq!(rows.keys(), [SPEED]);
        rows.resume();
        rows.show(trace(20 * SECOND, 20 * SECOND), 20 * SECOND);
        assert_eq!(rows.now_us, 20 * SECOND);
    }

    #[test]
    fn sorting_by_rate_puts_the_busiest_first() {
        let mut rows = rows();
        rows.set_sort(Sort::Rate, false);
        assert_eq!(rows.keys(), [MYSTERY, SPEED]);
        rows.set_sort(Sort::Name, false);
        assert_eq!(rows.keys(), [SPEED, MYSTERY]);
    }
}
