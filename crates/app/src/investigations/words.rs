//! What investigations say, as text.

use cancraft_core::can::{Bus, CanId, Frame};
use cancraft_engine::{Author, Entry, InvestigationInfo, Lasted, State, What};

use crate::known::{Key, known};
use crate::live;

/// Everything an agent needs to hear to join in. Paste it into a terminal agent started in the
/// project folder.
pub fn invitation(investigation: &InvestigationInfo) -> String {
    let goal = match investigation.goal.as_str() {
        "" => "Ask me what I want to find out.".to_owned(),
        goal => format!("What I want to find out: {goal}"),
    };
    format!(
        "I am in the car with the app open, and the investigation \"{}\" is recording. Join \
         it and help me.\n\n{goal}\n\nRead docs/sniffing.md first, then run `cancraft help` and \
         `cancraft status`. I see your requests on my screen and answer there.",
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
    let Some(ended_us) = investigation.ended_us else {
        return String::new();
    };
    minutes(ended_us.saturating_sub(investigation.started_us))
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
    fn times_count_from_the_start() {
        let investigation = InvestigationInfo {
            name: String::new(),
            title: "Lights".into(),
            goal: String::new(),
            started_us: 1_000_000,
            ended_us: None,
        };
        assert_eq!(clock(1_000_000, &investigation), "0:00.0");
        assert_eq!(clock(66_250_000, &investigation), "1:05.2");
        assert!(invitation(&investigation).contains("Ask me what"));
    }
}
