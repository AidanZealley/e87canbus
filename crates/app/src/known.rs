//! What an id on a bus is, as far as anyone knows.

use e87_core::can::{Bus, CanId, Payload};
use e87_core::catalogue::{Decoded, Message, Signal, Unit};
use e87_core::module::Node;
use e87_core::module::uds::ModuleAddress;
use e87_engine::{Module, State};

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
        (None, ModuleAddress::Usb(port)) => format!("USB board on {port}"),
    }
}

/// Whether the unit has said it is awake on any bus the hub can hear.
pub fn is_awake(trace: &e87_engine::Trace, unit: &Unit) -> bool {
    let id = unit.awake_id();
    Bus::ALL
        .into_iter()
        .any(|bus| trace.rows.contains_key(&(bus, id)))
}

/// `87.4 km/h`, or a value's own name such as `Off`.
pub fn reading(signal: &Signal, data: &Payload) -> Option<String> {
    let Decoded { value, name } = signal.decode(data)?;
    if let Some(name) = name {
        return Some(name);
    }
    let number = number(signal, value);
    Some(if signal.unit.is_empty() {
        number
    } else {
        format!("{number} {}", signal.unit)
    })
}

/// A value without its unit, as precisely as the signal can say it.
pub fn number(signal: &Signal, value: f64) -> String {
    format!("{value:.*}", decimals(signal.scale))
}

/// Enough places to show one step of the signal, up to three.
fn decimals(scale: f64) -> usize {
    (0..3)
        .find(|places| {
            let steps = scale * 10_f64.powi(*places);
            (steps - steps.round()).abs() < 1e-9
        })
        .unwrap_or(3) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_show_one_step_of_the_signal_and_no_more() {
        assert_eq!(decimals(1.0), 0);
        assert_eq!(decimals(0.25), 2);
        assert_eq!(decimals(0.1), 1);
        assert_eq!(decimals(0.0625), 3);
        assert_eq!(decimals(10.0), 0);
    }
}
