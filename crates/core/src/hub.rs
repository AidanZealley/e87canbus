//! The connection between the hub and whatever is plugged into it.
//!
//! One JSON value per line, in both directions, over TCP. The hub owns what may be sent: a
//! client's access and repeating frames belong to its connection and end with it.

use serde::{Deserialize, Serialize};

use crate::can::{Access, Bus, Frame, TimedFrame};

pub const PROTOCOL: u32 = 1;
pub const DEFAULT_PORT: u16 = 8735;

/// Whichever hub is plugged into this computer. The Pi's `rpi-usb-gadget` gives every hub this
/// address on its cable, so there is nothing to search for. The exception is a computer that shares
/// its own internet connection over that cable, where the hub has to be given by name.
pub const ON_THE_CABLE: &str = "10.12.194.1:8735";

/// Where a hub is, as someone wrote it. People remember its address, not its port, and leave it out
/// altogether for the one that is plugged in.
pub fn address(written: &str) -> String {
    match written.trim() {
        "" => ON_THE_CABLE.into(),
        it if it.contains(':') => it.into(),
        it => format!("{it}:{DEFAULT_PORT}"),
    }
}

/// A client that is quiet for this long is treated as gone.
pub const CLIENT_TIMEOUT_MS: u64 = 3_000;
pub const PING_INTERVAL_MS: u64 = 1_000;

/// The fastest a hub repeats a frame. Nothing in the car repeats faster than every 10 ms.
pub const FASTEST_REPEAT_MS: u32 = 5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToHub {
    /// Must be first.
    Hello { protocol: u32, client: String },
    /// Keeps the connection's access alive.
    Ping,
    /// Ask for access to one bus. Only one client can hold more than `Listen` at a time, and any
    /// client may set a bus back to `Listen`.
    SetAccess { bus: Bus, access: Access },
    /// Send each frame once, in order.
    Send { frames: Vec<Frame> },
    /// Replace the full set of frames this client repeats. Bench and simulated hubs only.
    SetRepeating { frames: Vec<RepeatingFrame> },
    /// Send frames from a recording now, standing in for the car. Bench and simulated hubs only.
    Play { frames: Vec<Frame> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromHub {
    Welcome {
        protocol: u32,
        version: String,
        name: String,
        role: HubRole,
        /// The hub's clock, which has no battery and may be days out.
        now_us: u64,
    },
    Pong,
    /// Frames in the order they were seen, batched a few times per screen refresh.
    Frames {
        frames: Vec<TimedFrame>,
    },
    /// Sent on connection, on every change and about once a second.
    Buses {
        buses: Vec<BusStatus>,
    },
    /// Something the client asked for was refused. Nothing was sent.
    Refused {
        reason: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepeatingFrame {
    pub frame: Frame,
    pub every_ms: u32,
}

/// Where this hub lives, set once in its own configuration file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HubRole {
    /// Wired into the car. Refuses to imitate the car's own modules with repeating frames.
    Car,
    /// On the bench, standing in for the car.
    Bench,
    /// No CAN hardware at all: a fake car for developing the app. Nothing found in it is true of the
    /// real one.
    Simulated,
    /// The same with its ids hidden, to learn on.
    Practice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusStatus {
    pub bus: Bus,
    pub link: Link,
    pub access: Access,
    /// The client holding access above `Listen`.
    pub held_by: Option<String>,
    pub received: u64,
    pub sent: u64,
    pub errors: u64,
    /// Frames this client will never see, because the hub or the client could not keep up.
    pub dropped: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    /// The CAN hardware was not found.
    Missing,
    Up,
    /// Too many errors: wrong speed, wiring or termination.
    ErrorPassive,
    /// The controller disconnected itself from the bus.
    BusOff,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hub_needs_no_port_and_the_one_plugged_in_no_address() {
        assert_eq!(address("10.0.0.2"), "10.0.0.2:8735");
        assert_eq!(address(" car-hub.local:9000 "), "car-hub.local:9000");
        assert_eq!(address(""), ON_THE_CABLE);
        assert_eq!(address("10.12.194.1"), ON_THE_CABLE);
    }

    #[test]
    fn messages_are_one_readable_line() {
        let message = ToHub::SetAccess {
            bus: Bus::Kcan,
            access: Access::Modules,
        };
        let line = serde_json::to_string(&message).unwrap();
        assert_eq!(
            line,
            r#"{"type":"set_access","bus":"kcan","access":"modules"}"#
        );
        assert_eq!(serde_json::from_str::<ToHub>(&line).unwrap(), message);
    }
}
