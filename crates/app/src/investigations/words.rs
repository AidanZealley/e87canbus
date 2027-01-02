//! What investigations say, as text.

use cancraft_core::can::{Access, Bus, CanId, Frame};
use cancraft_engine::narrow::Expects;
use cancraft_engine::{Author, Entry, InvestigationInfo, Lasted, Playing, State, What};

use crate::known::{Key, known};
use crate::live;

/// Everything an agent needs to hear to join in. Paste it into a terminal agent started in the
/// project folder.
pub fn invitation(investigation: &InvestigationInfo) -> String {
    let goal = match investigation.goal.as_str() {
        "" => "Ask me what I want to find out.".to_owned(),
        goal => format!("What I want to find out: {goal}"),
    };
    let place = if investigation.practice {
        "at a practice car, a pretend one in the app with hidden controls to find,"
    } else {
        "in the car with the app open,"
    };
    format!(
        "I am {place} and the investigation \"{}\" is recording. Join \
         it and help me.\n\n{goal}\n\nRead docs/sniffing.md first, then run `cancraft help` and \
         `cancraft status`. I see your requests on my screen and answer there. Keep \
         `cancraft next` waiting whenever you have nothing else to do, so that you notice what I do \
         without me coming back to this chat.",
        investigation.title
    )
}

/// The ids written in some text as `kcan:0x316`.
pub fn ids_in(text: &str) -> Vec<Key> {
    let mut found: Vec<(Bus, CanId)> = text
        .split(|letter: char| !letter.is_alphanumeric() && letter != ':')
        .filter_map(|word| {
            let (bus, id) = word.split_once(':')?;
            Some((bus.parse().ok()?, id.parse().ok()?))
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

/// `K-CAN 0x316, DTC button`.
pub fn id(state: &State, key: Key) -> String {
    let (bus, id) = key;
    match known(state, key) {
        Some(known) => format!("{} {id}, {}", bus.label(), known.name(state)),
        None => format!("{} {id}", bus.label()),
    }
}

pub fn frame(state: &State, frame: &Frame) -> String {
    let data = frame.data.as_slice().iter();
    let data: Vec<String> = data.map(|byte| format!("{byte:02X}")).collect();
    let id = id(state, (frame.bus, frame.id));
    format!("{} on {id}", data.join(" "))
}

/// What would stop these frames from reaching the car even once allowed.
pub fn why_not_sent(state: &State, frames: &[Frame]) -> Option<String> {
    if frames.iter().any(|frame| frame.bus == Bus::Fcan) {
        return Some("Nothing is ever sent on F-CAN, so refuse this one.".into());
    }
    let held_back = frames.iter().find(|frame| {
        live::status(state, frame.bus).is_none_or(|status| !status.access.permits(frame.id))
    })?;
    Some(format!(
        "{} is not open to sending this yet. You choose that on the Car page.",
        held_back.bus.label()
    ))
}

/// How far into the investigation something happened, such as `1:05.2`.
pub fn clock(at_us: u64, investigation: &InvestigationInfo) -> String {
    let tenths = at_us.saturating_sub(investigation.started_us) / 100_000;
    let (minutes, tenths) = (tenths / 600, tenths % 600);
    format!("{minutes}:{:02}.{}", tenths / 10, tenths % 10)
}

pub fn author(by: Author) -> &'static str {
    match by {
        Author::Person => "You",
        Author::Agent => "Agent",
        Author::Engine => "CANcraft",
    }
}

/// The day an investigation was recorded, which its folder is named after.
pub fn day(investigation: &InvestigationInfo) -> String {
    investigation
        .name
        .chars()
        .take("2027-01-02".len())
        .collect()
}

/// How long it was recorded for, such as `04:12`. Nothing when it was cut short, as by a crash.
pub fn length(investigation: &InvestigationInfo) -> String {
    length_us(investigation).map(minutes).unwrap_or_default()
}

pub fn length_us(investigation: &InvestigationInfo) -> Option<u64> {
    let ended_us = investigation.ended_us?;
    Some(ended_us.saturating_sub(investigation.started_us))
}

/// How far playing has got, such as `01:10 of 04:12`.
pub fn played(playing: &Playing, state: &State) -> String {
    let now = minutes(playing.position_us);
    let mut saved = state.investigations.iter();
    let played = saved.find(|it| it.name == playing.investigation);
    match played.and_then(length_us) {
        Some(length) => format!("{now} of {}", minutes(length)),
        None => now,
    }
}

/// What playing a recording does, and on which buses.
pub fn plays_on(state: &State) -> String {
    let buses = state.plays_on();
    let names = |buses: Vec<Bus>| {
        let names: Vec<&str> = buses.into_iter().map(Bus::label).collect();
        names.join(" and ")
    };
    if buses.is_empty() {
        return "To play a recording to the bench, allow the car's messages on a bus first.".into();
    }
    let left_out = Bus::ALL
        .into_iter()
        .filter(|bus| bus.highest_access() == Access::Car && !buses.contains(bus));
    let left_out = names(left_out.collect());
    let left_out = match left_out.as_str() {
        "" => String::new(),
        names => format!(" {names} is left out until the car's messages are allowed there."),
    };
    format!(
        "Play sends a recording to the bench as if the car were there, on {} only.{left_out} \
         Nothing is ever sent on F-CAN.",
        names(buses.into_iter().collect())
    )
}

/// `04:12`.
pub fn minutes(us: u64) -> String {
    let seconds = us / 1_000_000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

/// One entry in the investigation's log: what kind of thing happened, and what was said.
pub fn entry(entry: &Entry) -> (String, String) {
    match &entry.what {
        What::Note { text } => ("Note".into(), text.clone()),
        What::Finding { text, .. } => ("Finding".into(), text.clone()),
        What::Marker { label, ask, lasted } => {
            let lasted = match lasted {
                Lasted::Moment => String::new(),
                Lasted::Ongoing => "Still going.".into(),
                Lasted::Until(until_us) => {
                    let seconds = until_us.saturating_sub(entry.at_us) as f64 / 1e6;
                    format!("Held for {seconds:.1} s.")
                }
            };
            let label = match ask {
                Some(ask) => format!("{label} at request {ask}"),
                None => label.clone(),
            };
            (label, lasted)
        }
        What::Test { expects, of, why } => {
            let expects = match expects {
                Expects::Quiet => "nothing is touched",
                Expects::Change => "it should change",
                Expects::NoChange => "it should not change",
            };
            let of: Vec<String> = of.iter().map(u32::to_string).collect();
            let title = format!("Test of {}, {expects}", of.join(", "));
            (title, why.clone())
        }
        What::Ask {
            text,
            frames,
            answer,
        } => {
            let number = entry.number;
            let verdict = match (answer, frames.is_empty()) {
                (None, _) => "waiting",
                (Some(answer), true) if answer.yes => "done",
                (Some(_), true) => "could not",
                (Some(answer), false) if answer.yes => "allowed",
                (Some(_), false) => "refused",
            };
            let reply = answer.iter().map(|answer| answer.text.as_str());
            let said: Vec<&str> = std::iter::once(text.as_str())
                .chain(reply)
                .filter(|said| !said.is_empty())
                .collect();
            (format!("Request {number}, {verdict}"), said.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use cancraft_core::hub::{BusStatus, HubRole, Link};
    use cancraft_engine::{Connection, HubInfo};

    use super::*;

    #[test]
    fn ids_are_picked_out_of_a_sentence() {
        let key = |bus, id| (bus, CanId::new(id));
        assert_eq!(
            ids_in("The button is kcan:0x316, not (ptcan:1A0). Again: kcan:0x316."),
            [key(Bus::Kcan, 0x316), key(Bus::Ptcan, 0x1A0)]
        );
        assert_eq!(ids_in("Note: lights at 10:30, kcan: 5"), []);
    }

    #[test]
    fn the_buses_left_out_are_named_before_playing() {
        let said = |ours: &[Bus], theirs: &[Bus]| {
            let status = |bus| {
                let held_by = [(ours, "us"), (theirs, "them")]
                    .into_iter()
                    .find(|(held, _)| held.contains(&bus))
                    .map(|(_, by)| by.to_owned());
                BusStatus {
                    bus,
                    link: Link::Up,
                    access: match held_by {
                        Some(_) => Access::Car,
                        None => Access::Listen,
                    },
                    held_by,
                    received: 0,
                    sent: 0,
                    errors: 0,
                    dropped: 0,
                }
            };
            let connection = Connection::Connected {
                address: "hub".into(),
                hub: HubInfo {
                    name: "Hub".into(),
                    version: "1".into(),
                    role: HubRole::Bench,
                },
                buses: Bus::ALL.map(status).into(),
            };
            plays_on(&State {
                connection,
                client: "us".into(),
                ..State::default()
            })
        };
        let first = "To play a recording to the bench, allow the car's messages on a bus first.";
        assert_eq!(said(&[], &[]), first);
        assert_eq!(said(&[], &[Bus::Kcan]), first);
        let one = said(&[Bus::Kcan], &[Bus::Ptcan]);
        assert!(one.contains("on K-CAN only. PT-CAN is left out"), "{one}");
        let both = said(&[Bus::Kcan, Bus::Ptcan], &[]);
        assert!(both.contains("on K-CAN and PT-CAN only. Nothing"), "{both}");
    }

    #[test]
    fn times_count_from_the_start() {
        let investigation = InvestigationInfo {
            name: String::new(),
            title: "Lights".into(),
            goal: String::new(),
            started_us: 1_000_000,
            ended_us: None,
            practice: false,
        };
        assert_eq!(clock(1_000_000, &investigation), "0:00.0");
        assert_eq!(clock(66_250_000, &investigation), "1:05.2");
        assert!(invitation(&investigation).contains("Ask me what"));
    }
}
