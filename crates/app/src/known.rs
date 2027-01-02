//! What an id on a bus is, as far as anyone knows.

use std::collections::BTreeSet;

use cancraft_core::can::{Bus, CanId, Payload};
use cancraft_core::catalogue::{Decoded, Message, Signal, Unit};
use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::module::{Definition, Node};
use cancraft_engine::{Module, State, Trace};

use crate::live::LiveTrace;

pub type Key = (Bus, CanId);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Known<'a> {
    /// Listed in `car/messages.toml`.
    Message(&'a Message),
    /// One of a module's four reserved ids.
    Module(Node, &'static str),
    /// A control unit saying it is awake.
    Awake(&'a Unit),
}

pub fn known(state: &State, (bus, id): Key) -> Option<Known<'_>> {
    if let Some(message) = state.messages.get(bus, id) {
        return Some(Known::Message(message));
    }
    if let Some(unit) = state.units.units.iter().find(|it| it.awake_id() == id) {
        return Some(Known::Awake(unit));
    }
    if bus != Bus::Kcan {
        return None;
    }
    (1..=15).map(Node::new).find_map(|node| {
        let uses = [
            (node.announce_id(), "announcement"),
            (node.request_id(), "settings request"),
            (node.response_id(), "settings reply"),
            (node.command_id(), "command"),
        ];
        let (_, purpose) = uses.into_iter().find(|(used, _)| *used == id)?;
        Some(Known::Module(node, purpose))
    })
}

impl Known<'_> {
    pub fn name(&self, state: &State) -> String {
        match self {
            Known::Message(message) => message.name.clone(),
            Known::Module(node, purpose) => {
                let name = module_name(state, &ModuleAddress::Can(*node));
                format!("{name} {purpose}")
            }
            Known::Awake(unit) => format!("{} awake", unit.name),
        }
    }

    /// The name of whatever sends it, when known.
    pub fn sender(&self, state: &State) -> Option<String> {
        match self {
            Known::Message(message) => {
                let key = message.sender.as_ref()?;
                let unit = state.units.units.iter().find(|unit| unit.key == *key);
                Some(unit.map_or_else(|| key.clone(), |unit| unit.name.clone()))
            }
            Known::Module(..) => None,
            Known::Awake(unit) => Some(unit.name.clone()),
        }
    }
}

/// The name of the module at `address`, or of the one that belongs there.
pub fn module_name(state: &State, address: &ModuleAddress) -> String {
    let fitted = state
        .modules
        .get(address)
        .and_then(Module::announcement)
        .and_then(|announcement| state.definition(announcement));
    let definition = fitted.or_else(|| match address {
        ModuleAddress::Can(node) => state.definitions.iter().find(|it| it.node == *node),
        ModuleAddress::Usb(_) => None,
    });
    match (definition, address) {
        (Some(definition), _) => definition.name.clone(),
        (None, ModuleAddress::Can(node)) => format!("Module {}", node.number()),
        (None, ModuleAddress::Usb(port)) => {
            // Its full path is too long for a tab, and its end is what tells two apart.
            port.rsplit('/').next().unwrap_or(port).to_owned()
        }
    }
}

/// Whether a module said it is of this type, whatever state it is in now.
pub fn is_known_type(module: &Module, definition: &Definition) -> bool {
    let announcement = module.announcement();
    announcement.is_some_and(|it| it.module_type == definition.module_type)
}

/// Every id heard so far that the unit is known to send, on any bus the hub can hear.
pub fn sends(state: &State, trace: &Trace, unit: &Unit) -> BTreeSet<Key> {
    let listed = state.messages.messages.iter();
    let listed = listed
        .filter(|message| message.sender.as_ref() == Some(&unit.key))
        .map(|message| (message.bus, message.id));
    let awake = Bus::ALL.into_iter().map(|bus| (bus, unit.awake_id()));
    listed
        .chain(awake)
        .filter(|key| trace.rows.contains_key(key))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard {
    Never,
    Before { seconds: u64 },
    Lately,
}

/// Units say they are awake every second or so, and then stop when the car goes to sleep.
const LATELY_S: u64 = 5;

pub fn heard(state: &State, trace: &LiveTrace, unit: &Unit) -> Heard {
    let keys = sends(state, trace.latest(), unit);
    let rows = keys.iter().filter_map(|key| trace.latest().rows.get(key));
    let Some(last_us) = rows.map(|row| row.latest.at_us).max() else {
        return Heard::Never;
    };
    match trace.now_us().saturating_sub(last_us) / 1_000_000 {
        seconds if seconds < LATELY_S => Heard::Lately,
        seconds => Heard::Before { seconds },
    }
}

/// `87.43 km/h` to one step of the signal, or a value's own name such as `Off`.
pub fn reading(signal: &Signal, data: &Payload) -> Option<String> {
    read(signal, data, decimals(signal.scale))
}

fn read(signal: &Signal, data: &Payload, places: usize) -> Option<String> {
    let Decoded { value, name } = signal.decode(data)?;
    if let Some(name) = name {
        return Some(name);
    }
    let number = format!("{value:.places$}");
    Some(if signal.unit.is_empty() {
        number
    } else {
        format!("{number} {}", signal.unit)
    })
}

/// What a message says in a few words, from the first of its signals that means something alone.
/// Numbers are rounded to what can be read while they change.
pub fn says(message: &Message, data: &Payload) -> Option<String> {
    message.signals.iter().find_map(|signal| {
        let Decoded { value, name } = signal.decode(data)?;
        let value = read(signal, data, readable(signal.scale, value))?;
        match name {
            // A name such as `Off` needs to say what is off.
            Some(_) if signal.name != message.name => Some(format!("{}: {value}", signal.name)),
            Some(_) => Some(value),
            // And so does a number with no unit, but it would not help.
            None => (!signal.unit.is_empty()).then_some(value),
        }
    })
}

/// A value without its unit, as precisely as the signal can say it.
pub fn number(signal: &Signal, value: f64) -> String {
    format!("{value:.*}", decimals(signal.scale))
}

/// Places to show of a number that keeps changing: three figures, or one step if that is fewer.
pub fn readable(scale: f64, value: f64) -> usize {
    let places = match value.abs() {
        100.0.. => 0,
        10.0.. => 1,
        _ => 2,
    };
    places.min(decimals(scale))
}

/// Enough places to show one step of the signal, up to three.
pub fn decimals(scale: f64) -> usize {
    (0..3)
        .find(|places| {
            let steps = scale * 10_f64.powi(*places);
            (steps - steps.round()).abs() < 1e-9
        })
        .unwrap_or(3) as usize
}

#[cfg(test)]
mod tests {
    use cancraft_core::catalogue::Messages;

    use super::*;

    #[test]
    fn a_card_rounds_what_traffic_shows_in_full() {
        let message = |scale: f64, unit: &str| {
            let text = format!(
                "[[message]]\nbus = \"kcan\"\nid = \"0x0AA\"\nname = \"Engine\"\n\
                 confidence = \"reported\"\n[[message.signal]]\nname = \"Value\"\nstart = 0\n\
                 length = 16\nscale = {scale}\nunit = \"{unit}\"\n"
            );
            Messages::parse(&text).unwrap().messages.remove(0)
        };
        let data = Payload::new(&10_841_u16.to_le_bytes()).unwrap();
        let engine = message(0.25, "rpm");
        assert_eq!(says(&engine, &data).unwrap(), "2710 rpm");
        assert_eq!(reading(&engine.signals[0], &data).unwrap(), "2710.25 rpm");
        assert_eq!(says(&message(0.001, "V"), &data).unwrap(), "10.8 V");
        assert_eq!(says(&message(1.0, "m"), &data).unwrap(), "10841 m");
    }

    #[test]
    fn numbers_show_one_step_of_the_signal_and_no_more() {
        assert_eq!(decimals(1.0), 0);
        assert_eq!(decimals(0.25), 2);
        assert_eq!(decimals(0.1), 1);
        assert_eq!(decimals(0.0625), 3);
        assert_eq!(decimals(10.0), 0);
    }
}
