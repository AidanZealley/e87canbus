//! Which numbers in an id's data kept up with a target that the person was following.
//!
//! Where a value sits in its message is not known, so every likely place is tried. How alike two
//! curves are is their correlation, which cares neither about the units nor about which way round
//! the value goes.

use cancraft_core::can::Payload;
use cancraft_core::catalogue::{ByteOrder, Signal};
use serde::Serialize;

use crate::compare::Try;
use crate::countdown::Countdown;

/// How often the curves are compared.
const EVERY_US: i64 = 100_000;
/// People are ahead of the target a little, or behind it, and some values are slow to settle. In
/// steps of [`EVERY_US`].
const EARLY: usize = 3;
const LATE: usize = 15;
/// How long after a try something may still be following it.
pub(crate) const LATE_US: u64 = LATE as u64 * EVERY_US as u64;
/// Less alike than this is not alike. A hand that keeps up roughly does better, and something that
/// wanders by itself hardly ever does this well.
const LEAST: f64 = 0.9;
/// Something that only takes two values cannot be seen to follow anything.
const LEAST_VALUES: usize = 3;

/// A number in an id's data that went where the target went.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Dial {
    /// Where it is. It has no name or unit yet.
    pub signal: Signal,
    /// From 1 for exactly alike to 0 for not at all, and below 0 when it goes the other way round.
    pub like: f64,
    /// How far behind the target it was.
    pub late_ms: i64,
    /// How far apart its lowest and highest values were.
    #[serde(skip)]
    pub(crate) span: f64,
    /// Its bits, as [`crate::history::History`] has them.
    #[serde(skip)]
    pub mask: u64,
}

/// Every place a number may be.
pub(crate) fn places() -> Vec<Dial> {
    let little = |length: u8, signed| {
        let starts = (0..=64 - length).step_by(if length == 8 { 8 } else { 4 });
        starts.map(move |start| place(start, length, ByteOrder::Little, signed))
    };
    let big = |signed| (0..7).map(move |byte| place(byte * 8 + 7, 16, ByteOrder::Big, signed));
    let mut places: Vec<Dial> = little(4, false).collect();
    for length in [8, 12] {
        places.extend(little(length, false).chain(little(length, true)));
    }
    let whole = |place: &Dial| place.signal.start.is_multiple_of(8);
    places.extend(little(16, false).chain(little(16, true)).filter(whole));
    places.extend(big(false).chain(big(true)));
    places
}

fn place(start: u8, length: u8, order: ByteOrder, signed: bool) -> Dial {
    let mask = match order {
        ByteOrder::Little => ((1_u64 << length) - 1) << start,
        ByteOrder::Big => 0xFFFF << (start - 7),
    };
    Dial {
        signal: Signal {
            name: String::new(),
            start,
            length,
            order,
            signed,
            scale: 1.,
            offset: 0.,
            unit: String::new(),
            values: Vec::new(),
        },
        like: 1.,
        late_ms: 0,
        span: 0.,
        mask,
    }
}

impl Dial {
    pub fn read(&self, bits: u64) -> f64 {
        let value = self.signal.decode(&Payload::from(bits.to_le_bytes()));
        value.expect("it lies within eight bytes").value
    }

    /// Whether it went far between these, compared with how far it has been seen to go.
    pub(crate) fn moved(&self, said: impl Iterator<Item = u64>) -> bool {
        let values: Vec<f64> = said.map(|bits| self.read(bits)).collect();
        span(&values) * 4. > self.span
    }
}

/// What the target did during one try.
pub(crate) struct Target(Vec<f64>);

impl Target {
    pub(crate) fn of(plan: &Countdown, when: Try) -> Option<Self> {
        let lasted = when.until_us.saturating_sub(when.from_us) as i64;
        let moments = (0..=lasted / EVERY_US).map(|index| plan.target(index * EVERY_US));
        moments.collect::<Option<_>>().map(Self)
    }

    /// When to look at what the car said, to compare it with this.
    pub(crate) fn moments(&self, when: Try) -> impl Iterator<Item = u64> + use<> {
        let before = EARLY as u64 * EVERY_US as u64;
        let count = EARLY + self.0.len() + LATE;
        let first = when.from_us.saturating_sub(before);
        (0..count as u64).map(move |index| first + index * EVERY_US as u64)
    }

    /// Those of these places that kept up with it, best first. `said` is from [`Self::moments`].
    pub(crate) fn follow(&self, places: &[Dial], said: &[u64]) -> Vec<Dial> {
        let first = said.first().copied().unwrap_or_default();
        let flipped = said.iter().fold(0, |all, bits| all | bits ^ first);
        let mut found: Vec<Dial> = Vec::new();
        for place in places {
            if place.mask & flipped == 0 {
                continue;
            }
            let values: Vec<f64> = said.iter().map(|bits| place.read(*bits)).collect();
            if !several(&values) {
                continue;
            }
            let shifts = values.windows(self.0.len()).enumerate();
            let alike = shifts.map(|(shift, values)| (shift, alike(&self.0, values)));
            let best = alike.max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
            let Some((shift, like)) = best else { continue };
            if like.abs() < LEAST {
                continue;
            }
            found.push(Dial {
                // It is only as good as it was the worst time.
                like: match like.abs() < place.like.abs() {
                    true => like,
                    false => place.like.abs() * like.signum(),
                },
                late_ms: (shift as i64 - EARLY as i64) * EVERY_US / 1000,
                span: span(&values),
                ..place.clone()
            });
        }
        // When two do equally well, as a byte does and a pair that has it beside one that is still,
        // the one in which more changed is meant, and then the smaller one.
        let order = |dial: &Dial| {
            let like = (dial.like.abs() * 1e6) as i64;
            let used = (dial.mask & flipped).count_ones();
            (-like, 64 - used, dial.signal.length)
        };
        found.sort_by_key(order);
        found
    }
}

fn several(values: &[f64]) -> bool {
    let mut seen: Vec<f64> = Vec::new();
    values.iter().any(|value| {
        if !seen.contains(value) {
            seen.push(*value);
        }
        seen.len() == LEAST_VALUES
    })
}

fn span(values: &[f64]) -> f64 {
    let low = values.iter().copied().fold(f64::INFINITY, f64::min);
    let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    (high - low).max(0.)
}

/// Pearson's correlation. Nothing is like something that stays the same.
fn alike(a: &[f64], b: &[f64]) -> f64 {
    let middle = |values: &[f64]| values.iter().sum::<f64>() / values.len() as f64;
    let (middle_a, middle_b) = (middle(a), middle(b));
    let (mut both, mut only_a, mut only_b) = (0., 0., 0.);
    for (a, b) in a.iter().zip(b) {
        let (a, b) = (a - middle_a, b - middle_b);
        both += a * b;
        only_a += a * a;
        only_b += b * b;
    }
    match only_a * only_b {
        0. => 0.,
        product => both / product.sqrt(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: u64 = 1_000_000;

    fn led(from_middle: bool) -> (Countdown, Try) {
        let plan = Countdown::Follow {
            seconds: 20,
            low: "Low".into(),
            high: "High".into(),
            from_middle,
        };
        let when = Try {
            from_us: 10 * SECOND,
            until_us: 30 * SECOND,
        };
        (plan, when)
    }

    /// What a byte says at each moment, from 0 to 1.
    fn follow(plan: &Countdown, when: Try, value: impl Fn(f64) -> f64) -> Vec<Dial> {
        let target = Target::of(plan, when).unwrap();
        let moments = target.moments(when);
        let seconds = moments.map(|at_us| (at_us as f64 - when.from_us as f64) / SECOND as f64);
        let said: Vec<u64> = seconds.map(|at| (value(at) * 200.) as u64).collect();
        target.follow(&places(), &said)
    }

    #[test]
    fn nothing_that_goes_up_and_down_by_itself_follows() {
        for from_middle in [false, true] {
            let (plan, when) = led(from_middle);
            for period in (3..90).map(f64::from) {
                for phase in (0..8).map(|eighth| f64::from(eighth) / 8.) {
                    let wave =
                        |at: f64| 0.5 + 0.4 * ((at / period + phase) * std::f64::consts::TAU).sin();
                    assert_eq!(follow(&plan, when, wave), [], "{period} s");
                }
            }
            assert_eq!(follow(&plan, when, |at| (at + 1.) / 30.), []);
        }
    }

    #[test]
    fn a_clumsy_hand_still_follows() {
        for from_middle in [false, true] {
            let (plan, when) = led(from_middle);
            let hand = |at: f64| {
                let place = plan.target(((at - 0.6) * 1e6) as i64).unwrap();
                0.1 + place * 0.8 + (at * 2.3).sin() * 0.08
            };
            let found = follow(&plan, when, hand);
            assert_eq!(found[0].signal.length, 8, "{found:?}");
            assert!((400..=800).contains(&found[0].late_ms), "{found:?}");
        }
    }
}
