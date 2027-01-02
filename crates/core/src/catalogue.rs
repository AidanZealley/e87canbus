//! What is known about the car: its messages, its control units and the actions built on them.

use serde::{Deserialize, Serialize};

use crate::action::{Action, ButtonError};
use crate::can::{Bus, CanId, Payload};

/// `car/messages.toml`. Edited by people and agents through the app, so it holds its own evidence.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Messages {
    #[serde(default, rename = "message")]
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub bus: Bus,
    pub id: CanId,
    pub name: String,
    pub confidence: Confidence,
    /// The control unit that sends it, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Links and investigation names that support this entry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    #[serde(default, rename = "signal", skip_serializing_if = "Vec::is_empty")]
    pub signals: Vec<Signal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    /// Published for a related car. Never seen on this one.
    Reported,
    /// Seen on this car and behaving as described.
    Likely,
    /// Repeated on this car and agreed with the owner.
    Confirmed,
}

/// One value inside a message, using the same bit numbering as DBC files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signal {
    pub name: String,
    pub start: u8,
    pub length: u8,
    #[serde(default)]
    pub order: ByteOrder,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub signed: bool,
    #[serde(default = "unit_scale")]
    pub scale: f64,
    #[serde(default)]
    pub offset: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// Names for particular raw values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<NamedValue>,
}

fn unit_scale() -> f64 {
    1.0
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ByteOrder {
    /// Least significant byte first. `start` is the lowest bit.
    #[default]
    Little,
    /// Most significant byte first. `start` is the highest bit.
    Big,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedValue {
    pub raw: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decoded {
    pub value: f64,
    pub name: Option<String>,
}

impl Messages {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// The file's canonical form: sorted by bus then id, so edits make small diffs.
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        let mut sorted = self.clone();
        sorted
            .messages
            .sort_by_key(|message| (message.bus, message.id));
        toml::to_string_pretty(&sorted)
    }

    pub fn get(&self, bus: Bus, id: CanId) -> Option<&Message> {
        self.messages
            .iter()
            .find(|message| message.bus == bus && message.id == id)
    }

    /// Adds the message or replaces the one with the same bus and id.
    pub fn upsert(&mut self, message: Message) {
        self.remove(message.bus, message.id);
        self.messages.push(message);
    }

    pub fn remove(&mut self, bus: Bus, id: CanId) {
        self.messages
            .retain(|message| (message.bus, message.id) != (bus, id));
    }
}

impl Signal {
    /// `None` when the signal does not fit in the data.
    pub fn decode(&self, data: &Payload) -> Option<Decoded> {
        let raw = self.raw(data.as_slice())?;
        Some(Decoded {
            value: raw as f64 * self.scale + self.offset,
            name: self
                .values
                .iter()
                .find(|named| named.raw == raw)
                .map(|named| named.name.clone()),
        })
    }

    fn raw(&self, data: &[u8]) -> Option<i64> {
        let (start, length) = (usize::from(self.start), usize::from(self.length));
        if !(1..=63).contains(&length) {
            return None;
        }
        let bit = |position: usize| {
            let byte = data.get(position / 8)?;
            Some(u64::from(byte >> (position % 8) & 1))
        };
        let mut raw = 0_u64;
        match self.order {
            ByteOrder::Little => {
                for offset in 0..length {
                    raw |= bit(start + offset)? << offset;
                }
            }
            ByteOrder::Big => {
                // Runs down each byte from its high bit, then on to the next byte.
                let first = start / 8 * 8 + (7 - start % 8);
                for offset in 0..length {
                    let along = first + offset;
                    raw = raw << 1 | bit(along / 8 * 8 + (7 - along % 8))?;
                }
            }
        }
        let negative = self.signed && raw >> (length - 1) & 1 == 1;
        Some(if negative {
            raw as i64 - (1_i64 << length)
        } else {
            raw as i64
        })
    }
}

/// `car/units.toml`: the car's own control units, for the network map.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Units {
    #[serde(default, rename = "unit")]
    pub units: Vec<Unit>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unit {
    pub key: String,
    pub name: String,
    pub buses: Vec<Bus>,
    /// BMW diagnostic address. Units on the network send `0x480 + address` to say they are awake.
    pub address: u8,
}

impl Unit {
    pub fn awake_id(&self) -> CanId {
        CanId::new(0x480 + u16::from(self.address))
    }
}

impl Units {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }
}

/// `car/actions.toml`: things a button can make the car do.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actions {
    #[serde(default, rename = "action")]
    pub actions: Vec<Action>,
}

#[derive(Debug, thiserror::Error)]
pub enum ActionsError {
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error("{0}: {1}")]
    Action(String, ButtonError),
}

impl Actions {
    pub fn parse(text: &str) -> Result<Self, ActionsError> {
        let actions: Self = toml::from_str(text)?;
        for action in &actions.actions {
            action
                .sequence
                .validate()
                .map_err(|error| ActionsError::Action(action.key.clone(), error))?;
        }
        Ok(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal(start: u8, length: u8, order: ByteOrder) -> Signal {
        Signal {
            name: "test".into(),
            start,
            length,
            order,
            signed: false,
            scale: 1.0,
            offset: 0.0,
            unit: String::new(),
            values: vec![],
        }
    }

    #[test]
    fn signals_follow_dbc_bit_numbering() {
        let data: Payload = "9E90E48F00E97F00".parse().unwrap();
        // Road speed: 12 bits, low byte first.
        let little = signal(0, 12, ByteOrder::Little);
        assert_eq!(little.decode(&data).unwrap().value, 158.0);
        let big = signal(7, 16, ByteOrder::Big);
        assert_eq!(big.decode(&data).unwrap().value, f64::from(0x9E90));

        let signed = Signal {
            signed: true,
            ..signal(0, 8, ByteOrder::Little)
        };
        assert_eq!(signed.decode(&data).unwrap().value, -98.0);
        assert!(signal(60, 8, ByteOrder::Little).decode(&data).is_none());
    }
}
