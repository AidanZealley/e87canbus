//! What a button would have to send to do what was done by hand, worked out from the recording.

use cancraft_core::action::{MAX_STEPS, Sequence, Step, Trigger};
use cancraft_core::can::{Bus, CanId, Payload, TimedFrame};

use crate::compare::Try;
use crate::history::SILENCE_US;
use crate::investigation::Investigation;
use crate::narrow::Expects;

/// People mark what they do a little early or late.
const SLACK_US: u64 = 500_000;
/// How long after a try to look for the frame that ends it.
const LET_GO_US: u64 = 2_000_000;
/// Waits between frames are kept within what a button pad can time and a person would call a press.
const WAIT_MS: std::ops::RangeInclusive<u64> = 50..=1_000;
/// For an id sent only once in a press.
const USUAL_WAIT_MS: u16 = 100;

/// One press, as it was heard.
#[derive(Debug, PartialEq)]
struct Press {
    held: Payload,
    /// How many times that was sent, up to as many as there is room to copy.
    times: usize,
    wait_ms: u16,
    /// What was sent on letting go. An id that is silent the rest of the time has none.
    released: Option<Payload>,
}

/// Copies a short press of whatever was tried, as `id` on K-CAN said it. Frames must be in time
/// order. Fails with the reason when sending a copy would make no sense.
pub fn copy(
    frames: impl IntoIterator<Item = TimedFrame>,
    investigation: &Investigation,
    id: CanId,
) -> Result<Sequence, String> {
    let steps = investigation.steps().into_iter();
    let steps = steps.filter(|step| step.expects == Expects::Change);
    let tries: Vec<Try> = steps.filter_map(|step| step.when).collect();
    if tries.is_empty() {
        return Err("nothing here was tried and expected to change it".into());
    }
    let frames = frames.into_iter();
    let heard = frames.filter(|it| (it.frame.bus, it.frame.id) == (Bus::Kcan, id));
    let heard: Vec<(u64, Payload)> = heard.map(|it| (it.at_us, it.frame.data)).collect();
    let mut presses = tries.iter().map(|when| press(&heard, *when));
    let first = presses.next().expect("there is a try")?;
    for press in presses {
        let press = press?;
        if (press.held, press.released) != (first.held, first.released) {
            return Err(
                "it said something else each time, so it is more likely to show what happened \
                 than to cause it"
                    .into(),
            );
        }
    }
    let held = Step {
        id,
        data: first.held,
        wait_ms: first.wait_ms,
    };
    let mut steps = vec![held; first.times];
    steps.extend(first.released.map(|data| Step {
        id,
        data,
        wait_ms: 0,
    }));
    Ok(Sequence {
        trigger: Trigger::Press,
        repeat: 1,
        steps,
        blocked_when: None,
        lit_when: None,
    })
}

fn press(heard: &[(u64, Payload)], when: Try) -> Result<Press, String> {
    let from_us = when.from_us.saturating_sub(SLACK_US);
    let (before, after) = heard.split_at(heard.partition_point(|(at_us, _)| *at_us < from_us));
    let until_us = when.until_us + LET_GO_US;
    let during = &after[..after.partition_point(|(at_us, _)| *at_us <= until_us)];
    let recent = |(at_us, _): &&(u64, Payload)| from_us - at_us <= SILENCE_US;
    let resting = before.last().filter(recent).map(|(_, data)| *data);
    let start = during.iter().position(|(_, data)| Some(*data) != resting);
    let during = &during[start.ok_or("it did not change at every try")?..];
    let held = during[0].1;
    let times = during.iter().take_while(|(_, data)| *data == held).count();
    let released = during.get(times).map(|(_, data)| *data);
    match (resting, released) {
        (Some(_), None) => {
            return Err(
                "it changed and stayed that way, so it is more likely to show what \
                        happened than to cause it"
                    .into(),
            );
        }
        (Some(resting), Some(released)) if released != resting => {
            return Err(
                "it said several things during one press. Part of it may be a counter, and then \
                 a copy would not be believed"
                    .into(),
            );
        }
        _ => {}
    }
    let wait_ms = match during {
        [(first_us, _), (second_us, _), ..] if times > 1 => {
            let wait_ms = (second_us - first_us + 500) / 1000;
            wait_ms.clamp(*WAIT_MS.start(), *WAIT_MS.end()) as u16
        }
        _ => USUAL_WAIT_MS,
    };
    Ok(Press {
        held,
        // Leaves room for letting go.
        times: times.min(MAX_STEPS - 1),
        wait_ms,
        released,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::investigation::{Author, CarKind, InvestigationInfo, Lasted, What};
    use cancraft_core::can::Frame;

    const SECOND: u64 = 1_000_000;
    const ID: CanId = CanId::new(0x316);

    /// Three tries of two seconds, ten seconds apart.
    fn tried() -> Investigation {
        let mut investigation = Investigation {
            info: InvestigationInfo {
                name: "button".into(),
                title: "Button".into(),
                goal: String::new(),
                started_us: 0,
                ended_us: None,
                car: CarKind::Real,
            },
            frames: 0,
            lost: 0,
            problem: None,
            approved: Vec::new(),
            entries: Vec::new(),
        };
        let markers = [10, 20, 30].map(|at| {
            let marker = What::Marker {
                label: "Held".into(),
                ask: None,
                lasted: Lasted::Until((at + 2) * SECOND),
            };
            investigation.add(at * SECOND, Author::Person, marker)
        });
        let why = String::new();
        let test = investigation.test(
            33 * SECOND,
            Author::Agent,
            Expects::Change,
            markers.into(),
            why,
        );
        test.unwrap();
        investigation
    }

    /// Every 100 ms for 40 s: what it says while held, by which press and frame, and otherwise.
    fn copied(
        says: impl Fn(Option<(u64, u64)>) -> Option<&'static str>,
    ) -> Result<Vec<(String, u16)>, String> {
        let frames = (0..400).filter_map(|index| {
            let at_us = index * SECOND / 10;
            // A little later than it was marked.
            let held = [103, 203, 303].iter().enumerate();
            let held = held.filter(|(_, from)| (**from..*from + 20).contains(&index));
            let held = held
                .map(|(press, from)| (press as u64, index - from))
                .next();
            Some(TimedFrame {
                at_us,
                frame: Frame {
                    bus: Bus::Kcan,
                    id: ID,
                    data: says(held)?.parse().unwrap(),
                },
                sent: false,
            })
        });
        let sequence = copy(frames, &tried(), ID)?;
        let steps = sequence.steps.iter();
        Ok(steps.map(|it| (it.data.to_string(), it.wait_ms)).collect())
    }

    fn step(data: &str, wait_ms: u16) -> (String, u16) {
        (data.into(), wait_ms)
    }

    #[test]
    fn a_held_button_becomes_a_short_press() {
        let button = copied(|held| Some(if held.is_some() { "FDFF" } else { "FCFF" }));
        let held = step("FDFF", 100);
        let press = vec![held.clone(), held.clone(), held, step("FCFF", 0)];
        assert_eq!(button, Ok(press));
    }

    #[test]
    fn an_id_that_is_otherwise_silent_is_sent_as_it_was() {
        let once = copied(|held| held.filter(|(_, frame)| *frame == 0).map(|_| "01"));
        assert_eq!(once, Ok(vec![step("01", 100)]));
    }

    #[test]
    fn what_shows_a_result_is_not_a_press() {
        // A mode that each press turns over.
        let mode = std::cell::Cell::new(false);
        let toggles = copied(|held| {
            if matches!(held, Some((_, 0))) {
                mode.set(!mode.get());
            }
            Some(if mode.get() { "01" } else { "00" })
        });
        assert!(toggles.unwrap_err().contains("stayed that way"));

        let other_each_time = copied(|held| match held {
            Some((press, _)) => Some(["01", "02", "03"][press as usize]),
            None => Some("00"),
        });
        assert!(other_each_time.unwrap_err().contains("something else"));
        assert!(copied(|_| Some("00")).unwrap_err().contains("not change"));
    }

    #[test]
    fn a_counter_cannot_be_copied() {
        let counts = copied(|held| match held {
            Some((_, frame)) => Some(["11", "12", "13"][frame as usize % 3]),
            None => Some("00"),
        });
        assert!(counts.unwrap_err().contains("counter"));
    }
}
