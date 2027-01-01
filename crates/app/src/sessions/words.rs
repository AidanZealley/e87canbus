//! What sessions say, as text.

use e87_core::can::{Bus, CanId, Frame};
use e87_engine::{Author, Entry, Lasted, SessionInfo, State, What};

use crate::known::{Key, known};
use crate::live;

/// Everything an agent needs to hear to join in. Paste it into a terminal agent started in the
/// e87canbus folder.
pub fn invitation(session: &SessionInfo) -> String {
    let goal = match session.goal.as_str() {
        "" => "Ask me what I want to find out.".to_owned(),
        goal => format!("What I want to find out: {goal}"),
    };
    format!(
        "I am in the car with the E87 app open, and a session called \"{}\" is recording. Join it \
         and help me.\n\n{goal}\n\nRead docs/sniffing.md first, then run `e87 help` and \
         `e87 status`. I see your requests on my screen and answer there.",
        session.title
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

/// How far into the session something happened, such as `1:05.2`.
pub fn clock(at_us: u64, session: &SessionInfo) -> String {
    let tenths = at_us.saturating_sub(session.started_us) / 100_000;
    let (minutes, tenths) = (tenths / 600, tenths % 600);
    format!("{minutes}:{:02}.{}", tenths / 10, tenths % 10)
}

pub fn author(by: Author) -> &'static str {
    match by {
        Author::Person => "You",
        Author::Agent => "Agent",
        Author::Engine => "E87",
    }
}

/// One entry in the session's log.
pub fn entry(entry: &Entry) -> String {
    match &entry.what {
        What::Note { text } | What::Finding { text, .. } => text.clone(),
        What::Marker { label, ask, lasted } => {
            let label = match ask {
                Some(ask) => format!("{label} at request {ask}"),
                None => label.clone(),
            };
            match lasted {
                Lasted::Moment => label,
                Lasted::Ongoing => format!("{label}, still going"),
                Lasted::Until(until_us) => {
                    let seconds = until_us.saturating_sub(entry.at_us) as f64 / 1e6;
                    format!("{label}, {seconds:.1} s")
                }
            }
        }
        What::Ask {
            text,
            frames,
            answer,
        } => {
            let Some(answer) = answer else {
                return text.clone();
            };
            let verdict = match (answer.yes, frames.is_empty()) {
                (true, true) => "Done",
                (false, true) => "Could not",
                (true, false) => "Allowed",
                (false, false) => "Refused",
            };
            let said = match answer.text.as_str() {
                "" => String::new(),
                said => format!(": {said}"),
            };
            format!("{text} {verdict}{said}")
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
        let session = SessionInfo {
            name: String::new(),
            title: "Lights".into(),
            goal: String::new(),
            started_us: 1_000_000,
            ended_us: None,
        };
        assert_eq!(clock(1_000_000, &session), "0:00.0");
        assert_eq!(clock(66_250_000, &session), "1:05.2");
        assert!(invitation(&session).contains("Ask me what"));
    }
}
