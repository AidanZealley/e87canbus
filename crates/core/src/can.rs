//! CAN frames as every part of the platform passes them around.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum CanError {
    #[error("{0:#x} is not an 11-bit CAN id")]
    Id(u32),
    #[error("a CAN frame carries at most 8 bytes, not {0}")]
    TooLong(usize),
    #[error("{0:?} is not hex data")]
    Hex(String),
    #[error("{0:?} is not a bus; use kcan, ptcan or fcan")]
    Bus(String),
}

/// The three buses the hub reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bus {
    /// Body bus. Modules live here.
    Kcan,
    /// Powertrain bus.
    Ptcan,
    /// Chassis bus.
    Fcan,
}

impl Bus {
    pub const ALL: [Bus; 3] = [Bus::Kcan, Bus::Ptcan, Bus::Fcan];

    /// The Linux interface name, also used in recordings.
    pub fn interface(self) -> &'static str {
        match self {
            Bus::Kcan => "kcan",
            Bus::Ptcan => "ptcan",
            Bus::Fcan => "fcan",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Bus::Kcan => "K-CAN",
            Bus::Ptcan => "PT-CAN",
            Bus::Fcan => "F-CAN",
        }
    }

    pub fn bitrate(self) -> u32 {
        match self {
            Bus::Kcan => 100_000,
            Bus::Ptcan | Bus::Fcan => 500_000,
        }
    }

    /// The most the hub will ever be allowed to do on this bus.
    pub fn highest_access(self) -> Access {
        match self {
            Bus::Kcan | Bus::Ptcan => Access::Car,
            Bus::Fcan => Access::Listen,
        }
    }
}

impl fmt::Display for Bus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.interface())
    }
}

impl FromStr for Bus {
    type Err = CanError;

    fn from_str(text: &str) -> Result<Self, CanError> {
        Bus::ALL
            .into_iter()
            .find(|bus| bus.interface().eq_ignore_ascii_case(text))
            .ok_or_else(|| CanError::Bus(text.into()))
    }
}

/// What a node may put on a bus. Hubs and modules both start at `Listen`.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    /// Electrically silent: the controller does not even acknowledge frames.
    #[default]
    Listen,
    /// Acknowledges frames and sends only ids reserved for our own modules.
    Modules,
    /// May also send messages that the car's own modules act on.
    Car,
}

impl Access {
    pub fn code(self) -> u8 {
        self as u8
    }

    pub fn from_code(code: u8) -> Option<Self> {
        [Access::Listen, Access::Modules, Access::Car]
            .into_iter()
            .find(|access| access.code() == code)
    }

    pub fn permits(self, id: CanId) -> bool {
        match self {
            Access::Listen => false,
            Access::Modules => crate::module::is_module_id(id),
            Access::Car => true,
        }
    }
}

/// An 11-bit identifier. The E87's buses do not use extended ids.
///
/// Written as hex text, such as `"0x1A0"`, in files and on the wire.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CanId(u16);

impl CanId {
    pub const MAX: u16 = 0x7FF;

    /// For ids known at compile time.
    ///
    /// # Panics
    /// When `raw` does not fit in 11 bits.
    pub const fn new(raw: u16) -> Self {
        assert!(raw <= Self::MAX, "CAN ids are 11 bits");
        Self(raw)
    }

    pub const fn raw(self) -> u16 {
        self.0
    }
}

impl TryFrom<u32> for CanId {
    type Error = CanError;

    fn try_from(raw: u32) -> Result<Self, CanError> {
        match u16::try_from(raw) {
            Ok(id) if id <= Self::MAX => Ok(Self(id)),
            _ => Err(CanError::Id(raw)),
        }
    }
}

impl fmt::Display for CanId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0x{:03X}", self.0)
    }
}

impl fmt::Debug for CanId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl FromStr for CanId {
    type Err = CanError;

    /// Accepts hex with or without `0x`, the way people write CAN ids.
    fn from_str(text: &str) -> Result<Self, CanError> {
        let digits = text.trim_start_matches("0x").trim_start_matches("0X");
        u32::from_str_radix(digits, 16)
            .map_err(|_| CanError::Hex(text.into()))?
            .try_into()
    }
}

impl Serialize for CanId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for CanId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// Up to eight data bytes. Serialised as hex text, such as `"CFE7"`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Payload {
    len: u8,
    bytes: [u8; 8],
}

impl Payload {
    pub fn new(data: &[u8]) -> Result<Self, CanError> {
        if data.len() > 8 {
            return Err(CanError::TooLong(data.len()));
        }
        let mut bytes = [0; 8];
        bytes[..data.len()].copy_from_slice(data);
        Ok(Self {
            len: data.len() as u8,
            bytes,
        })
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

impl From<[u8; 8]> for Payload {
    fn from(bytes: [u8; 8]) -> Self {
        Self { len: 8, bytes }
    }
}

impl fmt::Display for Payload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_slice()
            .iter()
            .try_for_each(|byte| write!(f, "{byte:02X}"))
    }
}

impl fmt::Debug for Payload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl FromStr for Payload {
    type Err = CanError;

    /// Spaces are allowed, so data can be pasted from other tools.
    fn from_str(text: &str) -> Result<Self, CanError> {
        Self::new(&parse_hex(text)?)
    }
}

impl Serialize for Payload {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Payload {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

pub(crate) fn parse_hex(text: &str) -> Result<Vec<u8>, CanError> {
    let invalid = || CanError::Hex(text.into());
    let digits: Vec<u8> = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_digit(16).map(|digit| digit as u8))
        .collect::<Option<_>>()
        .ok_or_else(invalid)?;
    if !digits.len().is_multiple_of(2) {
        return Err(invalid());
    }
    Ok(digits
        .chunks(2)
        .map(|pair| pair[0] << 4 | pair[1])
        .collect())
}

/// A frame to put on a bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame {
    pub bus: Bus,
    pub id: CanId,
    pub data: Payload,
}

/// A frame seen on a bus, including the hub's own transmissions.
///
/// Serialised as a tuple because thousands cross the hub connection every second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "FrameTuple", into = "FrameTuple")]
pub struct TimedFrame {
    /// Microseconds since the Unix epoch. By the hub's clock on the wire and the laptop's once
    /// the engine has it.
    pub at_us: u64,
    pub frame: Frame,
    /// Whether the hub sent it.
    pub sent: bool,
}

type FrameTuple = (u64, Bus, CanId, Payload, bool);

impl From<FrameTuple> for TimedFrame {
    fn from((at_us, bus, id, data, sent): FrameTuple) -> Self {
        Self {
            at_us,
            frame: Frame { bus, id, data },
            sent,
        }
    }
}

impl From<TimedFrame> for FrameTuple {
    fn from(timed: TimedFrame) -> Self {
        let Frame { bus, id, data } = timed.frame;
        (timed.at_us, bus, id, data, timed.sent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_payloads_read_the_way_people_write_them() {
        assert_eq!("1a0".parse::<CanId>(), Ok(CanId::new(0x1A0)));
        assert_eq!("0x398".parse::<CanId>(), Ok(CanId::new(0x398)));
        assert_eq!("800".parse::<CanId>(), Err(CanError::Id(0x800)));
        assert_eq!("cf e7".parse(), Payload::new(&[0xCF, 0xE7]));
        assert!("cfe".parse::<Payload>().is_err());
        assert!("001122334455667788".parse::<Payload>().is_err());
    }

    #[test]
    fn a_seen_frame_survives_the_wire() {
        let frame = TimedFrame {
            at_us: 1_790_000_000_000_000,
            frame: Frame {
                bus: Bus::Kcan,
                id: CanId::new(0x398),
                data: "CFE7".parse().unwrap(),
            },
            sent: true,
        };
        let json = serde_json::to_string(&frame).unwrap();
        assert_eq!(json, r#"[1790000000000000,"kcan","0x398","CFE7",true]"#);
        assert_eq!(serde_json::from_str::<TimedFrame>(&json).unwrap(), frame);
    }

    #[test]
    fn access_limits_what_may_be_sent() {
        let dsc = CanId::new(0x398);
        let module = CanId::new(0x711);
        assert!(!Access::Listen.permits(module));
        assert!(Access::Modules.permits(module) && !Access::Modules.permits(dsc));
        assert!(Access::Car.permits(dsc));
        assert_eq!(Bus::Fcan.highest_access(), Access::Listen);
    }
}
