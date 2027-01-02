//! Everything wrong right now, in words that say what to do about it.

use cancraft_core::hub::{Link, ON_THE_CABLE};
use cancraft_engine::{Connection, ModuleStatus, State};

use crate::known::module_name;
use crate::live::{buses, sentence};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub what: String,
    pub advice: String,
}

impl Problem {
    fn new(what: impl Into<String>, advice: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            advice: advice.into(),
        }
    }
}

pub fn no_hub_at(address: &str) -> String {
    match address {
        ON_THE_CABLE => "The hub is not answering".into(),
        _ => format!("No hub at {address}"),
    }
}

/// Most urgent first.
pub fn problems(state: &State) -> Vec<Problem> {
    let mut found = Vec::new();
    match &state.connection {
        Connection::Connecting {
            address,
            problem: Some(problem),
        } => found.push(Problem::new(
            no_hub_at(address),
            format!(
                "{} Check the USB-C cable, and give the hub a minute to start.",
                sentence(problem)
            ),
        )),
        // Having no hub plugged in is only wrong when something was meant to be recorded.
        Connection::Connecting { address, .. }
            if address == ON_THE_CABLE && state.is_recording() =>
        {
            found.push(Problem::new(
                "No hub is plugged in",
                "Nothing is recorded until one is. It is found by itself.",
            ));
        }
        _ => {}
    }
    if let Some(reason) = &state.refusal {
        found.push(Problem::new("The hub refused a request", sentence(reason)));
    }
    for status in buses(state) {
        let bus = status.bus.label();
        match status.link {
            Link::Up => {}
            Link::Missing => found.push(Problem::new(
                format!("{bus} is not fitted"),
                "The hub cannot find this bus's CAN hardware.",
            )),
            Link::ErrorPassive => found.push(Problem::new(
                format!("{bus} has too many errors"),
                "Usually swapped wires, a loose connection or the wrong termination.",
            )),
            Link::BusOff => found.push(Problem::new(
                format!("{bus} has shut itself off"),
                "The hub's CAN hardware gave up after too many errors. Check the wiring.",
            )),
        }
        if status.dropped > 0 {
            found.push(Problem::new(
                format!("{} lost on {bus}", frames(status.dropped)),
                "Something could not keep up, so this traffic has gaps.",
            ));
        }
    }
    if let Some(investigation) = &state.investigation {
        if let Some(problem) = &investigation.problem {
            found.push(Problem::new(
                "This investigation is not being recorded".to_owned(),
                sentence(problem),
            ));
        }
        if investigation.lost > 0 {
            found.push(Problem::new(
                format!(
                    "{} missing from this investigation",
                    frames(investigation.lost)
                ),
                "The rest of the recording is complete.",
            ));
        }
    }
    for (address, module) in &state.modules {
        let name = module_name(state, address);
        if let ModuleStatus::Unavailable { problem } = &module.status {
            found.push(Problem::new(
                format!("{name} cannot be opened"),
                sentence(problem),
            ));
        }
        if let ModuleStatus::Offline { .. } = module.status {
            found.push(Problem::new(
                format!("{name} went quiet"),
                "It was here a moment ago. Check its power and K-CAN wiring.",
            ));
        }
        let Some(announcement) = module.announcement() else {
            continue;
        };
        let Some(definition) = state.definition(announcement) else {
            found.push(Problem::new(
                format!("{name} is unknown"),
                format!("No file in modules/ has type {}.", announcement.module_type),
            ));
            continue;
        };
        for fault in &definition.faults {
            if announcement.faults >> fault.bit & 1 == 1 {
                found.push(Problem::new(name.clone(), sentence(&fault.name)));
            }
        }
    }
    found
}

pub fn frames(count: u64) -> String {
    match count {
        1 => "1 frame".into(),
        _ => format!("{} frames", grouped(count)),
    }
}

/// `1234567` as `1,234,567`.
pub fn grouped(count: u64) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, VecDeque};

    use cancraft_core::can::{Access, Bus};
    use cancraft_core::hub::{BusStatus, HubRole};
    use cancraft_core::module::uds::ModuleAddress;
    use cancraft_engine::{HubInfo, Module};

    use super::*;

    fn bus(link: Link, dropped: u64) -> BusStatus {
        BusStatus {
            bus: Bus::Ptcan,
            link,
            access: Access::Listen,
            held_by: None,
            received: 0,
            sent: 0,
            errors: 0,
            dropped,
        }
    }

    fn found(connection: Connection, module: Option<ModuleStatus>) -> Vec<String> {
        let module = module.map(|status| Module {
            status,
            settings: BTreeMap::new(),
            saved: BTreeMap::new(),
            saved_access: None,
            readings: BTreeMap::new(),
            log: VecDeque::new(),
        });
        let address = ModuleAddress::Usb("/dev/port".into());
        let state = State {
            connection,
            modules: module.map(|module| (address, module)).into_iter().collect(),
            ..State::default()
        };
        problems(&state).into_iter().map(|it| it.what).collect()
    }

    fn connected(buses: Vec<BusStatus>) -> Connection {
        Connection::Connected {
            address: "hub".into(),
            hub: HubInfo {
                name: "Hub".into(),
                version: "1".into(),
                role: HubRole::Car,
            },
            buses,
        }
    }

    #[test]
    fn lost_frames_are_a_problem_even_on_a_healthy_bus() {
        assert!(found(connected(vec![bus(Link::Up, 0)]), None).is_empty());
        assert_eq!(
            found(connected(vec![bus(Link::Up, 1234)]), None),
            ["1,234 frames lost on PT-CAN"]
        );
        assert_eq!(
            found(connected(vec![bus(Link::BusOff, 1)]), None),
            ["PT-CAN has shut itself off", "1 frame lost on PT-CAN"]
        );
    }

    #[test]
    fn a_hub_is_only_missing_once_connecting_has_failed() {
        let connecting = |problem| Connection::Connecting {
            address: "hub".into(),
            problem,
        };
        assert!(found(connecting(None), None).is_empty());
        assert_eq!(
            found(connecting(Some("refused".into())), None),
            ["No hub at hub"]
        );
        // None of it is a problem while nothing is plugged in.
        let on_the_cable = |problem| Connection::Connecting {
            address: ON_THE_CABLE.into(),
            problem,
        };
        assert!(found(on_the_cable(None), None).is_empty());
        assert_eq!(
            found(on_the_cable(Some("refused".into())), None),
            ["The hub is not answering"]
        );
    }

    #[test]
    fn a_silent_usb_board_is_not_called_broken() {
        let board = |status| found(Connection::Disconnected, Some(status));
        assert!(board(ModuleStatus::Silent).is_empty());
        let problem = "in use".into();
        assert_eq!(
            board(ModuleStatus::Unavailable { problem }),
            ["port cannot be opened"]
        );
    }
}
