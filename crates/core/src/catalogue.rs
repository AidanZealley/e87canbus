//! What is known about the car: its messages, its control units and the actions built on them.

use std::collections::BTreeSet;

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

/// `car/actions.toml`: things a button can make the car do, called functions in the app. Edited
/// there, so it holds its own evidence, as [`Messages`] does.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actions {
    #[serde(default, rename = "action")]
    pub actions: Vec<CarAction>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CarAction {
    /// About what it does when a button sends it, and not about what the car itself was seen to do.
    pub confidence: Confidence,
    /// Links and investigation names that support this entry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    #[serde(flatten)]
    pub action: Action,
}

#[derive(Debug, thiserror::Error)]
pub enum ActionsError {
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error("{0}: {1}")]
    Action(String, ButtonError),
    #[error("{0:?} is not a key: use lower-case letters, digits and hyphens")]
    Key(String),
    #[error("there are two actions called {0:?}")]
    Twice(String),
    #[error("an action needs a name")]
    NoName,
}

impl Actions {
    pub fn parse(text: &str) -> Result<Self, ActionsError> {
        let actions: Self = toml::from_str(text)?;
        let mut keys = BTreeSet::new();
        for action in &actions.actions {
            action.validate()?;
            if !keys.insert(action.key()) {
                return Err(ActionsError::Twice(action.key().into()));
            }
        }
        Ok(actions)
    }

    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    pub fn get(&self, key: &str) -> Option<&CarAction> {
        self.actions.iter().find(|it| it.key() == key)
    }

    /// Adds the action, or replaces the one with the same key where it is.
    pub fn upsert(&mut self, action: CarAction) {
        match self.actions.iter_mut().find(|it| it.key() == action.key()) {
            Some(same) => *same = action,
            None => self.actions.push(action),
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.actions.retain(|it| it.key() != key);
    }

    /// A key for something new of this name, which nothing else has.
    pub fn free_key(&self, name: &str) -> String {
        let words = name.split(|c: char| !c.is_ascii_alphanumeric());
        let words: Vec<_> = words.filter(|it| !it.is_empty()).collect();
        let first = match words.as_slice() {
            [] => "function".into(),
            words => words.join("-").to_ascii_lowercase(),
        };
        let others = (2..).map(|number| format!("{first}-{number}"));
        let mut keys = std::iter::once(first.clone()).chain(others);
        keys.find(|key| self.get(key).is_none())
            .expect("there is always another number")
    }
}

impl CarAction {
    pub fn key(&self) -> &str {
        &self.action.key
    }

    pub fn validate(&self) -> Result<(), ActionsError> {
        let key = self.key();
        // A module's own have a dot in them.
        let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if key.is_empty() || !key.chars().all(allowed) {
            return Err(ActionsError::Key(key.into()));
        }
        if self.action.name.trim().is_empty() {
            return Err(ActionsError::NoName);
        }
        let sequence = self.action.sequence.validate();
        sequence.map_err(|error| ActionsError::Action(key.into(), error))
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
