//! The part of UDS (ISO 14229) our modules speak. Messages only; ISO-TP or USB carries them.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::Node;

/// Identifiers every module answers, besides the ones in its definition file.
pub const IDENTITY: u16 = 0xF100;
/// The definition key as text, such as `button-pad`.
pub const MODULE_KEY: u16 = 0xF197;
/// Chip id as text.
pub const SERIAL_NUMBER: u16 = 0xF18C;
/// This module's K-CAN address, one byte.
pub const NODE: u16 = 0xF101;
/// Writable: one byte, see [`crate::can::Access`]. Takes effect immediately.
pub const ACCESS: u16 = 0x0001;
/// Added to a setting's id, or to [`ACCESS`], to read its saved value instead of the one in use.
/// Read-only.
pub const SAVED: u16 = 0x8000;
/// Ids in definition files. They stop where a saved value's id would reach the ones above.
pub const DEFINED: std::ops::Range<u16> = 0x0100..0x7000;

/// The longest UDS message either side may send.
pub const MAX_MESSAGE: usize = 256;
pub const RESPONSE_TIMEOUT_MS: u64 = 1_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Read(u16),
    /// Applies immediately and is lost on restart until [`Routine::Save`].
    Write(u16, Vec<u8>),
    Start(Routine),
    Restart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u16)]
pub enum Routine {
    /// Keep the settings in use across restarts.
    Save = 0x0201,
    /// Go back to the saved settings.
    Revert = 0x0202,
    /// Use the definition file's defaults, without saving them.
    Defaults = 0x0203,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Response {
    Value(u16, Vec<u8>),
    Written(u16),
    Started(Routine),
    Restarting,
    Refused(Refusal),
}

/// UDS negative response codes our modules use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error, Serialize, Deserialize)]
#[repr(u8)]
pub enum Refusal {
    #[error("the module does not support that request")]
    Unsupported = 0x11,
    #[error("the request has the wrong length")]
    Length = 0x13,
    #[error("the module cannot do that in its current state")]
    Conditions = 0x22,
    #[error("the module has no such setting, or the value is out of range")]
    Range = 0x31,
    #[error("the module could not store its settings")]
    Storage = 0x72,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("not a message this platform uses: {0:02X?}")]
pub struct Unrecognised(pub Vec<u8>);

impl Unrecognised {
    /// What a module answers to a message it cannot make sense of. Never empty: neither carrier
    /// delivers an empty message.
    pub fn refuse(&self) -> Vec<u8> {
        let service = self.0.first().copied().unwrap_or_default();
        let refusal = match self.0.as_slice() {
            [0x31, _, _, _] => Refusal::Range,
            [0x22 | 0x2E | 0x31 | 0x11, ..] => Refusal::Length,
            _ => Refusal::Unsupported,
        };
        vec![0x7F, service, refusal as u8]
    }
}

impl Routine {
    fn from_id(id: u16) -> Option<Self> {
        [Routine::Save, Routine::Revert, Routine::Defaults]
            .into_iter()
            .find(|routine| *routine as u16 == id)
    }
}

impl Request {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Request::Read(id) => with_id(&[0x22], *id, &[]),
            Request::Write(id, value) => with_id(&[0x2E], *id, value),
            Request::Start(routine) => with_id(&[0x31, 0x01], *routine as u16, &[]),
            Request::Restart => vec![0x11, 0x01],
        }
    }

    pub fn decode(message: &[u8]) -> Result<Self, Unrecognised> {
        let unrecognised = || Unrecognised(message.to_vec());
        Ok(match message {
            [0x22, high, low] => Request::Read(id(*high, *low)),
            [0x2E, high, low, value @ ..] if !value.is_empty() => {
                Request::Write(id(*high, *low), value.to_vec())
            }
            [0x31, 0x01, high, low] => {
                Request::Start(Routine::from_id(id(*high, *low)).ok_or_else(unrecognised)?)
            }
            [0x11, 0x01] => Request::Restart,
            _ => return Err(unrecognised()),
        })
    }

    fn service(&self) -> u8 {
        self.encode()[0]
    }
}

impl Response {
    /// `request` is needed because a refusal repeats the service it refuses.
    pub fn encode(&self, request: &Request) -> Vec<u8> {
        match self {
            Response::Value(id, value) => with_id(&[0x62], *id, value),
            Response::Written(id) => with_id(&[0x6E], *id, &[]),
            Response::Started(routine) => with_id(&[0x71, 0x01], *routine as u16, &[]),
            Response::Restarting => vec![0x51, 0x01],
            Response::Refused(refusal) => vec![0x7F, request.service(), *refusal as u8],
        }
    }

    pub fn decode(message: &[u8]) -> Result<Self, Unrecognised> {
        let unrecognised = || Unrecognised(message.to_vec());
        Ok(match message {
            [0x62, high, low, value @ ..] => Response::Value(id(*high, *low), value.to_vec()),
            [0x6E, high, low] => Response::Written(id(*high, *low)),
            [0x71, 0x01, high, low] => {
                Response::Started(Routine::from_id(id(*high, *low)).ok_or_else(unrecognised)?)
            }
            [0x51, 0x01] => Response::Restarting,
            [0x7F, _, code] => Response::Refused(
                [
                    Refusal::Unsupported,
                    Refusal::Length,
                    Refusal::Conditions,
                    Refusal::Range,
                    Refusal::Storage,
                ]
                .into_iter()
                .find(|refusal| *refusal as u8 == *code)
                .ok_or_else(unrecognised)?,
            ),
            _ => return Err(unrecognised()),
        })
    }

    /// Whether this answers `request`, so a late reply is never taken for the wrong one.
    pub fn answers(&self, request: &Request) -> bool {
        match (self, request) {
            (Response::Value(got, _), Request::Read(asked))
            | (Response::Written(got), Request::Write(asked, _)) => got == asked,
            (Response::Started(got), Request::Start(asked)) => got == asked,
            (Response::Restarting, Request::Restart) | (Response::Refused(_), _) => true,
            _ => false,
        }
    }
}

/// Where a UDS conversation goes. Written as `can:1` or `usb:/dev/cu.usbmodem101`, which also
/// lets it be a key in JSON.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum ModuleAddress {
    /// Through the hub, over K-CAN.
    Can(Node),
    /// Plugged straight into this computer.
    Usb(String),
}

impl fmt::Display for ModuleAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Can(node) => write!(f, "can:{}", node.number()),
            Self::Usb(port) => write!(f, "usb:{port}"),
        }
    }
}

impl FromStr for ModuleAddress {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match text.split_once(':') {
            Some(("can", node)) => {
                let node: u8 = node
                    .parse()
                    .map_err(|_| format!("{node:?} is not a node"))?;
                Ok(Self::Can(node.try_into()?))
            }
            Some(("usb", port)) if !port.is_empty() => Ok(Self::Usb(port.into())),
            _ => Err(format!(
                "{text:?} is not a module; use can:NODE or usb:PORT"
            )),
        }
    }
}

impl TryFrom<String> for ModuleAddress {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<ModuleAddress> for String {
    fn from(address: ModuleAddress) -> String {
        address.to_string()
    }
}

fn id(high: u8, low: u8) -> u16 {
    u16::from_be_bytes([high, low])
}

fn with_id(service: &[u8], id: u16, value: &[u8]) -> Vec<u8> {
    [service, &id.to_be_bytes(), value].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_and_responses_match_the_uds_standard() {
        let write = Request::Write(0x0100, vec![0x40]);
        assert_eq!(write.encode(), [0x2E, 0x01, 0x00, 0x40]);
        assert_eq!(Request::decode(&write.encode()), Ok(write.clone()));

        let refused = Response::Refused(Refusal::Range);
        assert_eq!(refused.encode(&write), [0x7F, 0x2E, 0x31]);
        assert_eq!(Response::decode(&[0x7F, 0x2E, 0x31]), Ok(refused));

        let save = Request::Start(Routine::Save);
        assert_eq!(save.encode(), [0x31, 0x01, 0x02, 0x01]);
        assert!(Request::decode(&[0x31, 0x01, 0x09, 0x09]).is_err());
        assert!(Request::decode(&[0x2E, 0x01, 0x00]).is_err());
    }

    #[test]
    fn addresses_are_written_as_text() {
        for text in ["can:1", "usb:/dev/cu.usbmodem101"] {
            assert_eq!(text.parse::<ModuleAddress>().unwrap().to_string(), text);
        }
        for text in ["can:16", "can:", "usb:", "1"] {
            assert!(text.parse::<ModuleAddress>().is_err(), "{text}");
        }
    }

    #[test]
    fn a_late_reply_is_not_mistaken_for_the_current_one() {
        let request = Request::Read(0x0300);
        assert!(Response::Value(0x0300, vec![1]).answers(&request));
        assert!(!Response::Value(0x0301, vec![1]).answers(&request));
        assert!(!Response::Written(0x0300).answers(&request));
    }
}
