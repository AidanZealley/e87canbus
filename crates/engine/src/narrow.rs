//! Which ids could still be the one being looked for, step by step.
//!
//! Each test of an investigation says what the right id should have done while something happened in
//! the car. An id that did otherwise is ruled out at that step. Nothing here is saved: it is always
//! worked out from the recording and the tests, so moving a mark or adding a test is enough to
//! change the answer.
//!
//! It is single bits that are followed, because a button often shares its message with a counter.

use std::collections::BTreeMap;
use std::ops::Range;

use cancraft_core::can::{Bus, CanId, Payload, TimedFrame};
use serde::{Deserialize, Serialize};

use crate::compare::{ByteChange, Change, Step as Values, Try};
use crate::investigation::{EntryNumber, Investigation};

/// People mark what they do a little early or late, so each try is widened by this much.
const SLACK_US: u64 = 500_000;
/// An id quiet for this long has stopped, so its next frame is news.
const SILENCE_US: u64 = 3_000_000;
/// How likely it may be that a bit's changes hit every try by luck. A few hundred bits change now
/// and then, so one or two may slip through. They have changes elsewhere, which ranks them last.
const LUCK: f64 = 0.01;
/// Luck is judged as if there will be at least this many tries. Otherwise the first would rule out
/// the button itself for one press that nobody marked.
const ENOUGH_TRIES: usize = 3;
/// About how long a try lasts, until there are any to measure.
const USUAL_TRY_US: u64 = 3_000_000;

/// What the right id should do while something happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Expects {
    /// Nothing is touched. It rules nothing out by itself, but shows what changes by itself.
    Quiet,
    /// It changes.
    Change,
    /// It does not, because this is something else, such as the button beside it.
    NoChange,
}

/// Something that happened, and what should have come of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Window {
    pub expects: Expects,
    pub when: Try,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Narrowing {
    pub steps: Vec<Step>,
    /// Every id that was heard.
    pub ids: Vec<Narrowed>,
    /// Time recorded while nothing was being tried. Under about ten seconds, noise is hard to
    /// recognise.
    pub quiet_us: u64,
}

/// One thing that was tried, or is still to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Step {
    /// The entry with the test that this is part of.
    pub test: EntryNumber,
    pub expects: Expects,
    /// Which try at it this is, from 1.
    pub number: usize,
    /// The marker that says when. Quiet time has none.
    pub marker: Option<EntryNumber>,
    /// `None` until it has happened and been recorded.
    pub when: Option<Try>,
    /// How many ids were still possible after it.
    pub left: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Narrowed {
    pub bus: Bus,
    pub id: CanId,
    /// Some of it changes all the time, so only its other bits can tell anything.
    pub restless: bool,
    /// The bits that changed in any try and do not always change. Worth drawing.
    pub mask: u64,
    pub out: Option<Out>,
    /// What it did in every try, while it is still possible.
    pub change: Option<Change>,
    /// It changed in every try, but only as it always does.
    #[serde(skip)]
    pub(crate) usual_every_time: bool,
}

/// When and why an id was ruled out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Out {
    /// Its place in [`Narrowing::steps`].
    pub step: usize,
    pub why: Why,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// It did not change at the first try.
    Still,
    /// It changed at the first try, but only as it always does.
    Usual,
    /// It changed before, but not this time.
    Missed,
    /// It changed when it should not have.
    Also,
}

/// What every id said, leaving out repeats.
#[derive(Debug, Clone, Default)]
pub struct History {
    ids: BTreeMap<(Bus, CanId), Id>,
    first_us: Option<u64>,
    last_us: u64,
}

#[derive(Debug, Clone)]
struct Id {
    first_us: u64,
    last_us: u64,
    count: u64,
    changes: Vec<Said>,
}

/// New data, or the first frame after a silence.
#[derive(Debug, Clone, Copy)]
struct Said {
    at_us: u64,
    bits: u64,
    appeared: bool,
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

    fn in_try(&self, window: Try) -> InTry<'_> {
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
    fn elsewhere(&self, windows: &[Try]) -> ([u32; 64], u32) {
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

struct InTry<'a> {
    before: Option<u64>,
    during: &'a [Said],
    flipped: u64,
    appeared: bool,
    after: Option<u64>,
}

impl InTry<'_> {
    fn values(&self, index: usize, mask: u8) -> Values {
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

/// Works out an investigation from everything recorded in it so far.
pub fn narrow(history: &History, investigation: &Investigation) -> Narrowing {
    let mut steps = investigation.steps();
    // Judging one before its last moment has been heard would rule out ids only to bring them back.
    let heard =
        |when: &Try| !investigation.is_recording() || history.last_us >= when.until_us + SLACK_US;
    for step in &mut steps {
        step.when = step.when.filter(heard);
    }
    let done = steps.iter().filter_map(|step| {
        let (expects, when) = (step.expects, step.when?);
        Some(Window { expects, when })
    });
    let windows: Vec<Window> = done.collect();
    let judged = judge(history, &windows, &investigation.marked());
    // Steps still to come are always last in their test, but another test may have been finished
    // since. Places are found again among all of them.
    let places: Vec<usize> = (0..steps.len())
        .filter(|index| steps[*index].when.is_some())
        .collect();
    let mut ids = judged.ids;
    for id in &mut ids {
        if let Some(out) = &mut id.out {
            out.step = places[out.step];
        }
    }
    for (index, step) in steps.iter_mut().enumerate() {
        let gone = |id: &&Narrowed| id.out.is_some_and(|out| out.step <= index);
        step.left = ids.len() - ids.iter().filter(gone).count();
    }
    Narrowing {
        steps,
        ids,
        quiet_us: judged.quiet_us,
    }
}

pub(crate) struct Judged {
    pub ids: Vec<Narrowed>,
    pub quiet_us: u64,
}

/// `marked` are other times when something was going on, so what happened then is not noise.
pub(crate) fn judge(history: &History, windows: &[Window], marked: &[Try]) -> Judged {
    let wide = |when: Try| Try {
        from_us: when.from_us.saturating_sub(SLACK_US),
        until_us: when.until_us + SLACK_US,
    };
    let tried = windows.iter().filter(|it| it.expects != Expects::Quiet);
    let busy = tried.map(|it| it.when).chain(marked.iter().copied());
    let busy = merged(busy.map(wide).collect());
    let recorded = history
        .last_us
        .saturating_sub(history.first_us.unwrap_or(0));
    let busy_us: u64 = busy.iter().map(|it| it.until_us - it.from_us).sum();
    let quiet_us = recorded.saturating_sub(busy_us);
    let odds = Odds::new(
        quiet_us,
        windows
            .iter()
            .filter(|it| it.expects == Expects::Change)
            .map(|it| wide(it.when)),
    );
    let ids = history.ids.iter().map(|((bus, id), said)| {
        let (flips, appearances) = said.elsewhere(&busy);
        let noise = (0..64)
            .filter(|bit| odds.likely_luck(flips[*bit]))
            .fold(0_u64, |mask, bit| mask | 1 << bit);
        let mut following = Following {
            bits: !noise,
            // An id that comes and goes by itself says nothing by coming.
            appearing: !odds.likely_luck(appearances),
            began: false,
            out: None,
        };
        let (mut mask, mut in_every) = (0, u64::MAX);
        let mut tries = Vec::new();
        for (step, window) in windows.iter().enumerate() {
            if window.expects == Expects::Quiet {
                continue;
            }
            let this = said.in_try(wide(window.when));
            mask |= this.flipped & !noise;
            following.apply(step, window.expects, &this);
            if window.expects == Expects::Change {
                in_every &= this.flipped;
                tries.push(this);
            }
        }
        let change = (following.out.is_none() && !tries.is_empty()).then(|| {
            let bits = following.bits;
            let most = (0..64).filter(|bit| bits >> bit & 1 == 1);
            Change {
                bus: *bus,
                id: *id,
                appeared: following.appearing,
                bytes: bytes(bits, &tries),
                elsewhere: most.map(|bit| flips[bit]).max().unwrap_or(appearances),
            }
        });
        let only_usual = following.out.is_some() && in_every & noise != 0 && in_every & !noise == 0;
        Narrowed {
            bus: *bus,
            id: *id,
            restless: noise != 0,
            mask,
            out: following.out,
            change,
            usual_every_time: !tries.is_empty() && only_usual,
        }
    });
    Judged {
        ids: ids.collect(),
        quiet_us,
    }
}

/// What could still be the answer within one id.
struct Following {
    bits: u64,
    /// Whether it could be that the id is sent only while it happens.
    appearing: bool,
    /// Whether anything that should change it has been tried.
    began: bool,
    out: Option<Out>,
}

impl Following {
    fn apply(&mut self, step: usize, expects: Expects, this: &InTry) {
        if self.out.is_some() {
            return;
        }
        let why = match expects {
            Expects::Quiet => return,
            Expects::Change => {
                self.bits &= this.flipped;
                self.appearing &= this.appeared;
                match (std::mem::replace(&mut self.began, true), this.flipped) {
                    (true, _) => Why::Missed,
                    (false, 0) => Why::Still,
                    (false, _) => Why::Usual,
                }
            }
            Expects::NoChange => {
                self.bits &= !this.flipped;
                self.appearing &= !this.appeared;
                Why::Also
            }
        };
        if self.bits == 0 && !self.appearing {
            self.out = Some(Out { step, why });
        }
    }
}

fn bytes(bits: u64, tries: &[InTry]) -> Vec<ByteChange> {
    (0..8)
        .map(|index| (index, bits.to_le_bytes()[index]))
        .filter(|(_, mask)| *mask != 0)
        .map(|(index, mask)| ByteChange {
            index: index as u8,
            mask,
            values: tries.iter().map(|it| it.values(index, mask)).collect(),
        })
        .collect()
}

/// In order, with those that overlap made into one.
fn merged(mut windows: Vec<Try>) -> Vec<Try> {
    windows.sort_by_key(|it| it.from_us);
    let mut merged: Vec<Try> = Vec::new();
    for window in windows {
        match merged.last_mut() {
            Some(last) if window.from_us <= last.until_us => {
                last.until_us = last.until_us.max(window.until_us);
            }
            _ => merged.push(window),
        }
    }
    merged
}

struct Odds {
    quiet_us: u64,
    /// How long each try lasts.
    tries: Vec<u64>,
}

impl Odds {
    fn new(quiet_us: u64, tries: impl Iterator<Item = Try>) -> Self {
        let mut tries: Vec<u64> = tries.map(|it| it.until_us - it.from_us).collect();
        let usual = match tries.len() as u64 {
            0 => USUAL_TRY_US,
            count => tries.iter().sum::<u64>() / count,
        };
        tries.resize(tries.len().max(ENOUGH_TRIES), usual);
        Self { quiet_us, tries }
    }

    /// Whether something that happened `elsewhere` times could well have hit every try by luck.
    fn likely_luck(&self, elsewhere: u32) -> bool {
        if elsewhere == 0 {
            return false;
        }
        let rate = f64::from(elsewhere) / self.quiet_us.max(1) as f64;
        let hit = |length: &u64| 1.0 - (-rate * *length as f64).exp();
        self.tries.iter().map(hit).product::<f64>() > LUCK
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
    use crate::investigation::{Answer, Author, InvestigationInfo, Lasted, What};
    use cancraft_core::can::Frame;

    const SECOND: u64 = 1_000_000;

    fn empty() -> Investigation {
        Investigation {
            info: InvestigationInfo {
                name: "lock".into(),
                title: "Lock".into(),
                goal: String::new(),
                started_us: 0,
                ended_us: None,
                practice: false,
            },
            frames: 0,
            lost: 0,
            problem: None,
            approved: Vec::new(),
            entries: Vec::new(),
        }
    }

    impl Investigation {
        fn ask(&mut self, at: u64) -> EntryNumber {
            let ask = What::Ask {
                text: String::new(),
                frames: Vec::new(),
                countdown: None,
                answer: None,
            };
            self.add(at * SECOND, Author::Agent, ask)
        }

        fn press(&mut self, at: u64, ask: Option<EntryNumber>) -> EntryNumber {
            let marker = What::Marker {
                label: String::new(),
                ask,
                lasted: Lasted::Until((at + 1) * SECOND),
            };
            self.add(at * SECOND, Author::Person, marker)
        }

        fn done(&mut self, ask: EntryNumber, at: u64, yes: bool) {
            let text = String::new();
            let at_us = at * SECOND;
            self.answer(ask, Answer { at_us, yes, text }).unwrap();
        }

        fn expect(&mut self, expects: Expects, of: &[EntryNumber]) {
            self.test(0, Author::Agent, expects, of.to_vec(), String::new())
                .unwrap();
        }
    }

    /// An id, and its only byte at each tenth of a second.
    type Sent = (u16, fn(u64) -> u8);

    /// Ten times a second for a minute.
    fn history(ids: &[Sent]) -> History {
        let mut history = History::default();
        for tick in 0..600 {
            for (id, value) in ids {
                history.add(&TimedFrame {
                    at_us: tick * SECOND / 10,
                    frame: Frame {
                        bus: Bus::Kcan,
                        id: CanId::new(*id),
                        data: Payload::new(&[value(tick)]).unwrap(),
                    },
                    sent: false,
                });
            }
        }
        history
    }

    fn held(tick: u64, seconds: &[u64]) -> u8 {
        u8::from(
            seconds
                .iter()
                .any(|at| (at * 10..at * 10 + 10).contains(&tick)),
        )
    }

    const RIGHT: u16 = 0x100;
    const STILL: u16 = 0x101;
    const COUNTER: u16 = 0x102;
    const BOTH: u16 = 0x103;
    const ONCE: u16 = 0x104;

    fn car() -> History {
        history(&[
            (RIGHT, |tick| held(tick, &[20, 25, 30])),
            (STILL, |_| 7),
            (COUNTER, |tick| tick as u8),
            (BOTH, |tick| held(tick, &[20, 25, 30, 40])),
            (ONCE, |tick| held(tick, &[20])),
        ])
    }

    fn lefts(narrowing: &Narrowing) -> Vec<usize> {
        narrowing.steps.iter().map(|step| step.left).collect()
    }

    fn out(narrowing: &Narrowing, id: u16) -> Option<(usize, Why)> {
        let id = CanId::new(id);
        let found = narrowing.ids.iter().find(|it| it.id == id).unwrap();
        found.out.map(|out| (out.step, out.why))
    }

    #[test]
    fn each_step_leaves_fewer_and_says_why_the_others_went() {
        let mut investigation = empty();
        let quiet = investigation.ask(1);
        investigation.expect(Expects::Quiet, &[quiet]);
        investigation.done(quiet, 16, true);
        let right = investigation.ask(18);
        investigation.expect(Expects::Change, &[right]);
        for at in [20, 25, 30] {
            investigation.press(at, Some(right));
        }
        investigation.done(right, 33, true);
        let wrong = investigation.ask(36);
        investigation.expect(Expects::NoChange, &[wrong]);
        let waiting = narrow(&car(), &investigation);
        assert_eq!(waiting.steps.last().unwrap().when, None);
        assert_eq!(lefts(&waiting), [5, 3, 2, 2, 2]);

        investigation.press(40, Some(wrong));
        let found = narrow(&car(), &investigation);
        assert_eq!(lefts(&found), [5, 3, 2, 2, 1]);
        assert_eq!(out(&found, RIGHT), None);
        assert_eq!(out(&found, STILL), Some((1, Why::Still)));
        assert_eq!(out(&found, COUNTER), Some((1, Why::Usual)));
        assert_eq!(out(&found, ONCE), Some((2, Why::Missed)));
        assert_eq!(out(&found, BOTH), Some((4, Why::Also)));
        let counter = &found.ids[2];
        assert!(counter.restless);
        let change = found.ids[0].change.as_ref().unwrap();
        assert_eq!(change.bytes[0].values.len(), 3);
        assert_eq!(change.elsewhere, 0);
    }

    #[test]
    fn marking_quiet_time_does_not_make_it_busy() {
        let quiet = |mark: bool| {
            let mut investigation = empty();
            let request = investigation.ask(1);
            if mark {
                investigation.press(2, Some(request));
            }
            investigation.expect(Expects::Quiet, &[request]);
            investigation.done(request, 15, true);
            narrow(&car(), &investigation)
        };
        assert_eq!(quiet(true).quiet_us, quiet(false).quiet_us);
        assert_eq!(quiet(true).steps.len(), 1);
    }

    #[test]
    fn what_could_not_be_done_proves_nothing() {
        let mut investigation = empty();
        let wrong = investigation.ask(18);
        investigation.expect(Expects::NoChange, &[wrong]);
        investigation.press(20, Some(wrong));
        investigation.done(wrong, 22, false);
        let found = narrow(&car(), &investigation);
        assert_eq!(found.steps, []);
        assert!(found.ids.iter().all(|id| id.out.is_none()));
    }

    #[test]
    fn a_mark_made_late_is_put_right_by_moving_it() {
        let mut investigation = empty();
        investigation.info.ended_us = Some(60 * SECOND);
        let presses: Vec<EntryNumber> = [20, 25, 33].map(|at| investigation.press(at, None)).into();
        investigation.expect(Expects::Change, &presses);
        let narrowing = narrow(&car(), &investigation);
        assert_eq!(out(&narrowing, RIGHT), Some((2, Why::Missed)));

        let mut place = |from: u64, until: u64| {
            let when = Try {
                from_us: from * SECOND,
                until_us: until * SECOND,
            };
            investigation.move_marker(90 * SECOND, Author::Person, presses[2], when)?;
            Ok::<_, String>(narrow(&car(), &investigation))
        };
        let narrowing = place(30, 31).unwrap();
        assert_eq!(out(&narrowing, RIGHT), None);
        assert_eq!(narrowing.steps.len(), 3);
        // Only within the recording, and the last one counts.
        assert!(place(59, 61).is_err());
        assert!(place(31, 31).is_err());
        let narrowing = place(33, 34).unwrap();
        assert_eq!(out(&narrowing, RIGHT), Some((2, Why::Missed)));
    }

    #[test]
    fn a_test_still_to_come_does_not_shift_the_ones_after_it() {
        let mut investigation = empty();
        let later = investigation.ask(1);
        investigation.expect(Expects::Quiet, &[later]);
        let markers = [20, 25, 30].map(|at| investigation.press(at, None));
        investigation.expect(Expects::Change, &markers);
        let found = narrow(&car(), &investigation);
        assert_eq!(out(&found, ONCE), Some((2, Why::Missed)));
        assert_eq!(lefts(&found), [5, 3, 2, 2]);
    }

    #[test]
    fn values_are_drawn_from_what_they_were_at_the_start() {
        let drawn = car().values(Bus::Kcan, CanId::new(RIGHT), 1, 22 * SECOND..27 * SECOND);
        let drawn: Vec<_> = drawn
            .iter()
            .map(|(at, value)| (at / 1_000_000, *value))
            .collect();
        assert_eq!(drawn, [(22, 0), (25, 1), (26, 0)]);
    }
}
