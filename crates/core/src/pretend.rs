//! What the car's own units say on K-CAN, for our modules when there is no car to say it.
//!
//! As published for similar cars. None of it has been recorded on this one.

use crate::can::{CanId, Payload};

pub const ROAD_SPEED: CanId = CanId::new(0x1A0);
pub const ROAD_SPEED_EVERY_MS: u32 = 20;
pub const ENGINE_SPEED: CanId = CanId::new(0x0AA);
pub const ENGINE_SPEED_EVERY_MS: u32 = 100;
pub const DSC_STATUS: CanId = CanId::new(0x19E);
pub const DSC_STATUS_EVERY_MS: u32 = 200;

/// What the driver has chosen, or that it is broken. Never that it is intervening.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Dsc {
    #[default]
    On,
    /// More wheel spin than usual is allowed.
    Dtc,
    Off,
    Fault,
}

/// To the nearest 0.1 km/h. Only the low four bits of `counter` are sent.
pub fn road_speed(kph: f64, counter: u8) -> Payload {
    let [low, high] = ((kph * 10.0).round().clamp(0.0, 4095.0) as u16).to_le_bytes();
    [low, 0x90 | high, 0, 0x80, 0, 0xFF, counter << 4 | 0x0F, 0].into()
}

/// The speed that [`road_speed`] would have been given.
pub fn kph(road_speed: &Payload) -> Option<f64> {
    let &[low, high, ..] = road_speed.as_slice() else {
        return None;
    };
    Some(f64::from(u16::from_le_bytes([low, high & 0x0F])) / 10.0)
}

pub fn engine_speed(rpm: f64, counter: u8) -> Payload {
    let [low, high] = ((rpm * 4.0).round() as u16).to_le_bytes();
    [0x5F, counter, 0, 0, low, high, 0x80, 0].into()
}

pub fn dsc_status(dsc: Dsc) -> Payload {
    let mode = match dsc {
        Dsc::On => 0,
        Dsc::Off => 1,
        Dsc::Fault => 2,
        Dsc::Dtc => 4,
    };
    [0x00, 0xE0 | mode << 2, 0xB3, 0xFC, 0xF0, 0x43, 0x00, 0x65].into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_have_the_published_bytes() {
        let bytes = |data: Payload| data.to_string();
        assert_eq!(bytes(road_speed(80.0, 0)), "2093008000FF0F00");
        assert_eq!(bytes(road_speed(80.0, 14)), "2093008000FFEF00");
        assert_eq!(bytes(engine_speed(900.0, 3)), "5F030000100E8000");
        assert_eq!(bytes(dsc_status(Dsc::On)), "00E0B3FCF0430065");
        assert_eq!(bytes(dsc_status(Dsc::Off)), "00E4B3FCF0430065");
        assert_eq!(bytes(dsc_status(Dsc::Dtc)), "00F0B3FCF0430065");
    }

    #[test]
    fn a_road_speed_can_be_read_back() {
        for speed in [0.0, 0.1, 80.0, 129.9, 250.0, 409.5] {
            assert_eq!(kph(&road_speed(speed, 7)), Some(speed));
        }
        assert_eq!(kph(&road_speed(-1.0, 0)), Some(0.0));
        assert_eq!(kph(&Payload::new(&[1]).unwrap()), None);
    }
}
