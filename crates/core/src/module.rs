//! How our own modules describe themselves and are configured.
//!
//! A module announces itself once a second on K-CAN. Settings, live readings and faults use a
//! small subset of UDS, the diagnostic protocol cars already use, over ISO-TP. The same UDS
//! messages travel over USB as text lines, so one module on a desk needs no CAN bus.

pub mod curve;
mod definition;
pub mod isotp;
pub mod uds;
pub mod usb;

pub use definition::{
    ActionDefinition, Choice, Definition, DefinitionError, Encoding, Fault, Kind, Reading, Setting,
    Value, ValueError,
};

use serde::{Deserialize, Serialize};

use crate::can::{Access, CanId};

pub const PROTOCOL: u8 = 1;
/// [`Announcement::revision`] counts from 0 to one less than this, then starts again.
pub const REVISIONS: u8 = 32;
/// A module that has been quiet this long is shown as offline.
pub const ANNOUNCE_TIMEOUT_MS: u64 = 3_500;

/// A module's address on K-CAN, 1 to 15.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct Node(u8);

/// Reserved ids, `0x700..=0x73F`. None appear in published E9x message lists, and being high
/// numbers they always give way to the car's own messages.
const ANNOUNCE: u16 = 0x700;
const REQUEST: u16 = 0x710;
const RESPONSE: u16 = 0x720;
const COMMAND: u16 = 0x730;

pub fn is_module_id(id: CanId) -> bool {
    (ANNOUNCE..COMMAND + 0x10).contains(&id.raw())
}

impl Node {
    /// # Panics
    /// When `number` is not 1 to 15.
    pub const fn new(number: u8) -> Self {
        assert!(number >= 1 && number <= 15, "module nodes are 1 to 15");
        Self(number)
    }

    pub fn number(self) -> u8 {
        self.0
    }

    pub fn announce_id(self) -> CanId {
        CanId::new(ANNOUNCE + u16::from(self.0))
    }

    /// UDS requests to the module, over ISO-TP.
    pub fn request_id(self) -> CanId {
        CanId::new(REQUEST + u16::from(self.0))
    }

    /// UDS responses from the module, over ISO-TP.
    pub fn response_id(self) -> CanId {
        CanId::new(RESPONSE + u16::from(self.0))
    }

    /// One-frame commands, such as another module's button press. No reply.
    pub fn command_id(self) -> CanId {
        CanId::new(COMMAND + u16::from(self.0))
    }

    pub fn from_announce_id(id: CanId) -> Option<Self> {
        Self::from_id(id, ANNOUNCE)
    }

    pub fn from_response_id(id: CanId) -> Option<Self> {
        Self::from_id(id, RESPONSE)
    }

    fn from_id(id: CanId, base: u16) -> Option<Self> {
        let number = id.raw().checked_sub(base)?;
        u8::try_from(number).ok()?.try_into().ok()
    }
}

impl TryFrom<u8> for Node {
    type Error = String;

    fn try_from(number: u8) -> Result<Self, String> {
        if (1..=15).contains(&number) {
            Ok(Self(number))
        } else {
            Err(format!("module nodes are 1 to 15, not {number}"))
        }
    }
}

impl From<Node> for u8 {
    fn from(node: Node) -> u8 {
        node.0
    }
}

/// The eight bytes a module repeats every second, also readable over USB as [`uds::IDENTITY`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Announcement {
    /// Matches `type` in the module's definition file.
    pub module_type: u8,
    pub version: Version,
    pub access: Access,
    /// Settings have been tried but not saved, so a restart would lose them.
    pub unsaved: bool,
    /// Goes up by one each time a setting, in use or saved, really changes, whoever changed it.
    /// Access is a setting too. So whatever was read at one revision is right until it moves.
    /// Starts from 0 with the module.
    /// Exactly [`REVISIONS`] changes between two announcements would look like none.
    pub revision: u8,
    /// One bit per fault in the definition file.
    pub faults: u8,
    /// Increases by one a second, from 0 when the module starts. It goes from 255 to 1, so 0
    /// always means a restart. Any other jump is a restart or lost frames.
    pub counter: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Version(pub u8, pub u8, pub u8);

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

impl Announcement {
    pub fn encode(&self) -> [u8; 8] {
        let Version(major, minor, patch) = self.version;
        let state =
            self.access.code() | (u8::from(self.unsaved) << 2) | ((self.revision % REVISIONS) << 3);
        [
            PROTOCOL,
            self.module_type,
            major,
            minor,
            patch,
            state,
            self.faults,
            self.counter,
        ]
    }

    /// `None` for anything that is not this protocol version's announcement.
    pub fn decode(data: &[u8]) -> Option<Self> {
        let &[
            PROTOCOL,
            module_type,
            major,
            minor,
            patch,
            state,
            faults,
            counter,
        ] = data
        else {
            return None;
        };
        Some(Self {
            module_type,
            version: Version(major, minor, patch),
            access: Access::from_code(state & 0b11)?,
            unsaved: state & 0b100 != 0,
            revision: state >> 3,
            faults,
            counter,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announcements_round_trip() {
        let announcement = Announcement {
            module_type: 1,
            version: Version(0, 3, 12),
            access: Access::Modules,
            unsaved: true,
            revision: 1,
            faults: 0b10,
            counter: 200,
        };
        let bytes = announcement.encode();
        assert_eq!(bytes, [1, 1, 0, 3, 12, 0b1101, 2, 200]);
        assert_eq!(Announcement::decode(&bytes), Some(announcement));
        assert_eq!(Announcement::decode(&[2, 1, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(Announcement::decode(&bytes[..7]), None);
    }

    #[test]
    fn nodes_own_four_ids_each() {
        let pad = Node::new(1);
        assert_eq!(pad.announce_id(), CanId::new(0x701));
        assert_eq!(pad.command_id(), CanId::new(0x731));
        assert_eq!(Node::from_announce_id(CanId::new(0x701)), Some(pad));
        assert_eq!(Node::from_announce_id(CanId::new(0x710)), None);
        assert!(is_module_id(CanId::new(0x73F)) && !is_module_id(CanId::new(0x740)));
    }
}
