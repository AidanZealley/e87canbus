//! What investigations say, as text.

use cancraft_core::can::{Access, Bus, CanId, Frame};
use cancraft_core::fake_car::Control;
use cancraft_engine::narrow::{Expects, Narrowed, Narrowing, Out, Step, Why};
use cancraft_engine::{
    Agent, Author, CarKind, Dial, Entry, InvestigationInfo, Lasted, Playing, State, What,
};

use crate::known::{Key, known};
use crate::live;

/// Everything an agent needs to hear to join in. Paste it into a terminal agent started in the
/// project folder.
pub fn invitation(investigation: &InvestigationInfo) -> String {
    if investigation.ended_us.is_some() {
        return reinvitation(investigation);
    }
    let goal = match investigation.goal.as_str() {
        "" => "Ask me what I want to find out.".to_owned(),
        goal => format!("What I want to find out: {goal}"),
    };
    let place = match investigation.car {
        CarKind::Real => "in the car with the app open,",
        CarKind::Fake => "at a fake car, which sends what the real one is thought to,",
        CarKind::Practice => "at a practice car, a pretend one in the app with hidden ids to find,",
    };
    // An agent would otherwise ask for buttons that only a real one has.
    let controls = match investigation.car {
        CarKind::Real => String::new(),
        CarKind::Fake | CarKind::Practice => {
            let names = Control::ALL.map(Control::name).join(", ");
            format!("All I can work in it is: {names}.\n\n")
        }
    };
    format!(
        "I am {place} and the investigation \"{}\" is recording. Join \
         it and help me.\n\n{goal}\n\n{controls}Read docs/sniffing.md first, then run `cancraft help` and \
         `cancraft status`. I see your requests on my screen and answer there. Keep \
         `cancraft next` waiting whenever you have nothing else to do, so that you notice what I do \
         without me coming back to this chat.",
        investigation.title
    )
}

/// The same for one that has ended.
fn reinvitation(investigation: &InvestigationInfo) -> String {
    let goal = match investigation.goal.as_str() {
        "" => String::new(),
        goal => format!("What I wanted to find out: {goal}\n\n"),
    };
    format!(
        "I have reopened the investigation \"{}\", recorded on {}, and want you to go through it \
         with me. I am not at the car, so nothing new can be tried, but the whole recording is \
         there.\n\n{goal}Read docs/sniffing.md first, then run `cancraft help`, `cancraft status` and \
         `cancraft log`. Say what you find with `cancraft note`, as I am looking at the app. Keep \
         `cancraft next` waiting whenever you have nothing else to do, so that you notice what I \
         write without me coming back to this chat.",
        investigation.title,
        day(investigation)
    )
}

/// What each step is called. Tries are numbered on from one test to the next, so that no two share
/// a name.
pub fn steps(steps: &[Step]) -> Vec<String> {
    let all = |expects| steps.iter().filter(|it| it.expects == expects).count();
    let (quiet, wrong) = (all(Expects::Quiet), all(Expects::NoChange));
    let followed = all(Expects::Follow);
    let mut counts = [0; 4];
    let names = steps.iter().map(|step| {
        let (kind, name, only) = match step.expects {
            Expects::Quiet => (0, "Quiet time", quiet == 1),
            Expects::Change => (1, "Try", false),
            Expects::NoChange => (2, "Decoy", wrong == 1),
            Expects::Follow => (3, "Sweep", followed == 1),
        };
        counts[kind] += 1;
        match only {
            true => name.into(),
            false => format!("{name} {}", counts[kind]),
        }
    });
    names.collect()
}

/// What a step is for, unless whoever asked for it said so.
pub fn purpose(expects: Expects) -> &'static str {
    match expects {
        Expects::Quiet => {
            "Nothing was touched, so whatever changed here does so by itself and is ignored."
        }
        Expects::Change => "The right ID changes every time. One that missed a try is out.",
        Expects::NoChange => {
            "This was something else, so the right ID stays still. One that changed is out."
        }
        Expects::Follow => {
            "You were led along a path. A number in the right ID went the same way at the same time."
        }
    }
}

/// How many a step ruled out, and why. Quiet time only shows which are always changing.
pub fn ruled_out(narrowing: &Narrowing, step: usize) -> (usize, &'static str) {
    if narrowing.steps[step].expects == Expects::Quiet {
        let restless = narrowing.ids.iter().filter(|id| id.restless);
        return (restless.count(), "always changing");
    }
    let outs = narrowing.ids.iter().filter_map(|id| id.out);
    let whys: Vec<Why> = outs
        .filter(|out| out.step == step)
        .map(|out| out.why)
        .collect();
    // Everything ruled out by one step failed in much the same way.
    (
        whys.len(),
        whys.first().map_or("ruled out", |why| failing(*why)),
    )
}

pub fn failing(why: Why) -> &'static str {
    match why {
        Why::Still | Why::Usual => "did not react",
        Why::Missed => "missed this one",
        Why::Also => "changed too",
        Why::Unlike => "did not follow",
    }
}

/// How well a number followed, such as `97% alike`.
pub fn alike(dial: &Dial) -> String {
    format!("{:.0}% alike", (dial.like.abs() * 100.).floor())
}

/// Where a number is and how it went, as a sentence.
fn dial(dial: &Dial) -> String {
    let Dial {
        signal,
        like,
        late_ms,
        ..
    } = dial;
    let byte = signal.start / 8;
    let place = match signal.length {
        4 if signal.start % 8 == 0 => format!("The low half of byte {byte}"),
        4 => format!("The high half of byte {byte}"),
        8 => format!("Byte {byte}"),
        12 => format!(
            "The {} bits across bytes {byte} and {}",
            signal.length,
            byte + 1
        ),
        _ => format!("Bytes {byte} and {} together", byte + 1),
    };
    let way = if *like < 0. {
        ", the other way round"
    } else {
        ""
    };
    let late = match late_ms {
        100.. => format!(", {:.1} s behind", *late_ms as f64 / 1000.),
        _ => String::new(),
    };
    format!(
        "{place} went where you were led{way}, {}{late}.",
        alike(dial)
    )
}

/// What became of one id, as a sentence. `names` are of the steps.
pub fn story(id: &Narrowed, names: &[String]) -> String {
    let ignored = if id.restless {
        " Part of it is always changing, and that part is ignored."
    } else {
        ""
    };
    let Some(Out { step, why }) = id.out else {
        if let Some(found) = &id.dial {
            return format!("Still possible. {}", dial(found));
        }
        return match names {
            [] => format!("Nothing has been tested yet.{ignored}"),
            _ => format!("Still possible. It has done what every test expected.{ignored}"),
        };
    };
    let name = names[step].to_lowercase();
    match why {
        Why::Still => format!("Ruled out by {name}. It did not change."),
        Why::Usual => format!("Ruled out by {name}. It changed, but only as it always does."),
        Why::Missed => format!("Ruled out by {name}. It changed before, but not this time."),
        Why::Also => format!("Ruled out by {name}. It changed for that too."),
        Why::Unlike => format!("Ruled out by {name}. Nothing in it went where you were led."),
    }
}

/// Whether an agent is there, and whether that is good news.
pub fn agent(agent: Agent, now_us: u64) -> (Presence, String) {
    /// A command that does one thing is over sooner than this.
    const WAITING_US: u64 = 1_000_000;
    /// How long one may think before it is worth saying.
    const THINKING_US: u64 = 120_000_000;
    let since = |at_us: u64| now_us.saturating_sub(at_us);
    match agent {
        Agent::NeverSeen => (Presence::Absent, "No agent has joined yet".into()),
        Agent::Here { since_us } if since(since_us) > WAITING_US => {
            (Presence::Listening, "The agent is listening".into())
        }
        Agent::Here { .. } => (Presence::Working, "The agent is working".into()),
        Agent::Gone { since_us } if since(since_us) < THINKING_US => {
            (Presence::Working, "The agent is working".into())
        }
        Agent::Gone { since_us } => {
            let minutes = since(since_us) / 60_000_000;
            (
                Presence::Absent,
                format!("The agent was last here {minutes} min ago"),
            )
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// It will notice whatever happens next.
    Listening,
    /// It will notice once it has finished what it is doing.
    Working,
    Absent,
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
    if investigation
        .ended_us
        .is_some_and(|ended_us| at_us > ended_us)
    {
        return "added later".into();
    }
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
pub fn entry(entry: &Entry, investigation: &InvestigationInfo) -> (String, String) {
    match &entry.what {
        // Its author is beside it, and that it was said is plain.
        What::Note { text } => (String::new(), text.clone()),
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
        What::Moved {
            marker,
            from_us,
            until_us,
        } => {
            let long = until_us.saturating_sub(*from_us) as f64 / 1e6;
            let at = clock(*from_us, investigation);
            (
                format!("Marker {marker} moved"),
                format!("It is now at {at}, for {long:.1} s."),
            )
        }
        What::Test { expects, of, why } => {
            let expects = match expects {
                Expects::Quiet => "nothing is touched",
                Expects::Change => "it should change",
                Expects::NoChange => "it should not change",
                Expects::Follow => "it should go where you were led",
            };
            let of: Vec<String> = of.iter().map(u32::to_string).collect();
            let title = format!("Test of {}, {expects}", of.join(", "));
            (title, why.clone())
        }
        What::Ask {
            text,
            action,
            answer,
            ..
        } => {
            let number = entry.number;
            let (yes, no) = match action {
                Some(_) => ("saved", "not saved"),
                None if entry.what.is_to_do() => ("done", "could not"),
                None => ("allowed", "refused"),
            };
            let verdict = match answer {
                None => "waiting",
                Some(answer) if answer.yes => yes,
                Some(_) => no,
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
    fn no_two_steps_share_a_name() {
        let step = |expects| Step {
            test: 1,
            expects,
            number: 1,
            marker: None,
            when: None,
            left: 0,
        };
        let (quiet, change, wrong) = (Expects::Quiet, Expects::Change, Expects::NoChange);
        let names = |all: &[Expects]| steps(&all.iter().copied().map(step).collect::<Vec<_>>());
        assert_eq!(
            names(&[quiet, change, change, wrong, change]),
            ["Quiet time", "Try 1", "Try 2", "Decoy", "Try 3"]
        );
        assert_eq!(names(&[wrong, wrong]), ["Decoy 1", "Decoy 2"]);
    }

    #[test]
    fn an_agent_is_listening_only_while_it_waits() {
        let second = 1_000_000;
        let said = |it, now| agent(it, now * second).0;
        let here = Agent::Here { since_us: second };
        let gone = Agent::Gone { since_us: second };
        assert_eq!(said(Agent::NeverSeen, 9), Presence::Absent);
        assert_eq!(said(here, 1), Presence::Working);
        assert_eq!(said(here, 9), Presence::Listening);
        assert_eq!(said(gone, 60), Presence::Working);
        assert_eq!(said(gone, 200), Presence::Absent);
    }

    #[test]
    fn times_count_from_the_start() {
        let investigation = InvestigationInfo {
            name: String::new(),
            title: "Lights".into(),
            goal: String::new(),
            started_us: 1_000_000,
            ended_us: None,
            car: CarKind::Real,
        };
        assert_eq!(clock(1_000_000, &investigation), "0:00.0");
        assert_eq!(clock(66_250_000, &investigation), "1:05.2");
        assert!(invitation(&investigation).contains("Ask me what"));
        let ended = InvestigationInfo {
            ended_us: Some(70_000_000),
            ..investigation
        };
        assert_eq!(clock(66_250_000, &ended), "1:05.2");
        assert_eq!(clock(90_000_000, &ended), "added later");
        assert!(invitation(&ended).contains("reopened"));
    }
}
