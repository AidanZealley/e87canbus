//! Module definition files: everything the app needs to show a module it has never seen.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::curve::Curve;
use super::{Node, uds};
use crate::action::{Action, Button, Sequence, Step, Trigger, decode_button, encode_button};
use crate::can::Payload;

#[derive(Debug, Error)]
pub enum DefinitionError {
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error("{0}")]
    Invalid(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub key: String,
    pub name: String,
    pub description: String,
    /// Sent in announcements, unique across definition files.
    #[serde(rename = "type")]
    pub module_type: u8,
    pub node: Node,
    #[serde(default, rename = "setting")]
    pub settings: Vec<Setting>,
    #[serde(default, rename = "reading")]
    pub readings: Vec<Reading>,
    #[serde(default, rename = "action")]
    pub actions: Vec<ActionDefinition>,
    #[serde(default, rename = "fault")]
    pub faults: Vec<Fault>,
}

/// A value the user can change. Kept by the module, which is its only owner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    pub id: u16,
    pub key: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// More than one makes a numbered series at consecutive ids, such as the pad's buttons.
    #[serde(default = "one")]
    pub count: u16,
    #[serde(flatten)]
    pub kind: Kind,
}

fn one() -> u16 {
    1
}

/// A live value to watch, never written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub id: u16,
    pub key: String,
    pub name: String,
    #[serde(flatten)]
    pub kind: Kind,
}

/// A command other modules can send this one, offered as a target for buttons.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionDefinition {
    pub key: String,
    pub name: String,
    pub data: Payload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fault {
    pub bit: u8,
    /// What the firmware calls it.
    pub key: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Kind {
    Toggle {
        #[serde(default)]
        default: bool,
    },
    Number {
        encoding: Encoding,
        /// Real value of one raw step.
        #[serde(default = "unit_scale")]
        scale: f64,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        unit: String,
        min: f64,
        max: f64,
        #[serde(default)]
        default: f64,
    },
    Choice {
        options: Vec<Choice>,
        #[serde(default)]
        default: u8,
    },
    Button,
    SteeringCurve {
        default: Curve,
    },
}

fn unit_scale() -> f64 {
    1.0
}

/// Raw numbers are big-endian.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Encoding {
    U8,
    U16,
    I16,
    U32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub value: u8,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Value {
    Toggle(bool),
    Number(f64),
    Choice(u8),
    Button(Option<Button>),
    SteeringCurve(Curve),
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ValueError {
    #[error("{0}")]
    OutOfRange(String),
    #[error("that is the wrong kind of value for this setting")]
    WrongKind,
    #[error("the module sent {0} bytes, which does not fit this value")]
    Length(usize),
}

impl Definition {
    pub fn parse(text: &str) -> Result<Self, DefinitionError> {
        let definition: Self = toml::from_str(text)?;
        definition.validate().map_err(DefinitionError::Invalid)?;
        Ok(definition)
    }

    fn validate(&self) -> Result<(), String> {
        let settings = self
            .settings
            .iter()
            .flat_map(|setting| setting.ids().map(move |id| (id, &setting.key)));
        let readings = self
            .readings
            .iter()
            .map(|reading| (reading.id, &reading.key));
        let mut ids: Vec<_> = settings.chain(readings).collect();
        ids.sort_unstable();
        if let Some(pair) = ids.windows(2).find(|pair| pair[0].0 == pair[1].0) {
            return Err(format!(
                "{}: {} and {} share id {:#06x}",
                self.key, pair[0].1, pair[1].1, pair[0].0
            ));
        }
        if let Some((id, key)) = ids.iter().find(|(id, _)| !uds::DEFINED.contains(id)) {
            return Err(format!("{}: {key} uses reserved id {id:#06x}", self.key));
        }
        for setting in &self.settings {
            let default = setting.kind.default_value();
            setting
                .kind
                .encode(&default)
                .map_err(|error| format!("{}: {} default: {error}", self.key, setting.key))?;
        }
        // The shared firmware raises these two itself.
        for key in ["can", "settings"] {
            if !self.faults.iter().any(|fault| fault.key == key) {
                return Err(format!("{}: there is no {key:?} fault", self.key));
            }
        }
        if let Some(fault) = self.faults.iter().find(|fault| fault.bit > 7) {
            return Err(format!(
                "{}: fault bit {} is not 0 to 7",
                self.key, fault.bit
            ));
        }
        Ok(())
    }

    /// The setting `id` belongs to. For a numbered series, every id in it finds the series.
    pub fn setting(&self, id: u16) -> Option<&Setting> {
        self.settings
            .iter()
            .find(|setting| setting.ids().any(|it| it == id))
    }

    pub fn reading(&self, id: u16) -> Option<&Reading> {
        self.readings.iter().find(|reading| reading.id == id)
    }

    /// This module's commands, as things a button can do.
    pub fn button_actions(&self) -> impl Iterator<Item = Action> {
        self.actions.iter().map(|action| Action {
            key: format!("{}.{}", self.key, action.key),
            name: format!("{}: {}", self.name, action.name),
            description: String::new(),
            sequence: Sequence {
                trigger: Trigger::Press,
                repeat: 1,
                steps: vec![Step {
                    id: self.node.command_id(),
                    data: action.data,
                    wait_ms: 0,
                }],
                blocked_when: None,
                lit_when: None,
            },
        })
    }
}

impl Setting {
    pub fn ids(&self) -> impl Iterator<Item = u16> + use<> {
        let first = self.id;
        (0..self.count).map(move |index| first.saturating_add(index))
    }
}

impl Encoding {
    fn range(self) -> (f64, f64) {
        match self {
            Encoding::U8 => (0.0, f64::from(u8::MAX)),
            Encoding::U16 => (0.0, f64::from(u16::MAX)),
            Encoding::I16 => (f64::from(i16::MIN), f64::from(i16::MAX)),
            Encoding::U32 => (0.0, f64::from(u32::MAX)),
        }
    }

    fn encode(self, raw: f64) -> Vec<u8> {
        match self {
            Encoding::U8 => vec![raw as u8],
            Encoding::U16 => (raw as u16).to_be_bytes().into(),
            Encoding::I16 => (raw as i16).to_be_bytes().into(),
            Encoding::U32 => (raw as u32).to_be_bytes().into(),
        }
    }

    fn decode(self, bytes: &[u8]) -> Option<f64> {
        Some(match self {
            Encoding::U8 => f64::from(u8::from_be_bytes(bytes.try_into().ok()?)),
            Encoding::U16 => f64::from(u16::from_be_bytes(bytes.try_into().ok()?)),
            Encoding::I16 => f64::from(i16::from_be_bytes(bytes.try_into().ok()?)),
            Encoding::U32 => f64::from(u32::from_be_bytes(bytes.try_into().ok()?)),
        })
    }
}

impl Kind {
    pub fn default_value(&self) -> Value {
        match self {
            Kind::Toggle { default } => Value::Toggle(*default),
            Kind::Number { default, .. } => Value::Number(*default),
            Kind::Choice { default, .. } => Value::Choice(*default),
            Kind::Button => Value::Button(None),
            Kind::SteeringCurve { default } => Value::SteeringCurve(default.clone()),
        }
    }

    /// Checks the value and turns it into the bytes the module stores.
    pub fn encode(&self, value: &Value) -> Result<Vec<u8>, ValueError> {
        match (self, value) {
            (Kind::Toggle { .. }, Value::Toggle(on)) => Ok(vec![u8::from(*on)]),
            (
                Kind::Number {
                    encoding,
                    scale,
                    min,
                    max,
                    unit,
                    ..
                },
                Value::Number(number),
            ) => {
                let raw = (number / scale).round();
                let (lowest, highest) = encoding.range();
                if !(*min..=*max).contains(number) || !(lowest..=highest).contains(&raw) {
                    return Err(ValueError::OutOfRange(format!(
                        "{number} is not between {min} and {max} {unit}"
                    )));
                }
                Ok(encoding.encode(raw))
            }
            (Kind::Choice { options, .. }, Value::Choice(chosen)) => options
                .iter()
                .any(|option| option.value == *chosen)
                .then(|| vec![*chosen])
                .ok_or_else(|| ValueError::OutOfRange(format!("{chosen} is not an option"))),
            (Kind::Button, Value::Button(button)) => encode_button(button.as_ref())
                .map_err(|error| ValueError::OutOfRange(error.to_string())),
            (Kind::SteeringCurve { .. }, Value::SteeringCurve(curve)) => Ok(curve.encode()),
            _ => Err(ValueError::WrongKind),
        }
    }

    pub fn decode(&self, bytes: &[u8]) -> Result<Value, ValueError> {
        let wrong_length = || ValueError::Length(bytes.len());
        match self {
            Kind::Toggle { .. } => match bytes {
                [0] => Ok(Value::Toggle(false)),
                [1] => Ok(Value::Toggle(true)),
                _ => Err(wrong_length()),
            },
            Kind::Number {
                encoding, scale, ..
            } => encoding
                .decode(bytes)
                .map(|raw| Value::Number(raw * scale))
                .ok_or_else(wrong_length),
            Kind::Choice { .. } => match bytes {
                [value] => Ok(Value::Choice(*value)),
                _ => Err(wrong_length()),
            },
            Kind::Button => decode_button(bytes)
                .map(Value::Button)
                .map_err(|error| ValueError::OutOfRange(error.to_string())),
            Kind::SteeringCurve { .. } => Curve::decode(bytes)
                .map(Value::SteeringCurve)
                .map_err(|error| ValueError::OutOfRange(error.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_leave_room_for_saved_values() {
        let pad = include_str!("../../../../modules/button-pad.toml");
        let with = |id: &str| Definition::parse(&pad.replace("id = 0x0200", id));
        // Sixteen buttons, so the last is fifteen later.
        assert!(with("id = 0x6FF0").is_ok());
        for id in ["id = 0x6FF1", "id = 0x7000", "id = 0x00F0"] {
            let error = with(id).unwrap_err().to_string();
            assert!(error.contains("reserved id"), "{error}");
        }
        const { assert!(uds::SAVED + uds::DEFINED.end <= uds::IDENTITY) };
    }
}
