//! Our own modules: the ones announcing themselves on K-CAN and the boards plugged in by USB.
//!
//! Both kinds speak the same requests, so everything here works the same way for either. The one
//! exception is what only a cable can do: [`ModuleRequest::Install`] and the debug log need USB.

use std::collections::{BTreeMap, VecDeque};

use e87_core::can::Access;
use e87_core::module::uds::ModuleAddress;
use e87_core::module::{Announcement, Value};
use serde::{Deserialize, Serialize};

/// Log lines kept for each module.
pub const LOG_LINES: usize = 200;

/// A module or a blank board, and the last things it said.
///
/// One board can appear twice, by USB and through the hub. They are separate conversations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Module {
    pub status: ModuleStatus,
    /// By setting id. Empty until [`ModuleRequest::ReadSettings`], then kept up to date: the
    /// engine reads them again after a revert, defaults or a restart.
    pub settings: BTreeMap<u16, Value>,
    /// By reading id, as of the last [`ModuleRequest::ReadReadings`].
    pub readings: BTreeMap<u16, Value>,
    /// The newest [`LOG_LINES`] lines, oldest first. Only USB carries the log.
    pub log: VecDeque<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModuleStatus {
    /// Just plugged in, and being asked what it is. Takes a few seconds.
    Asking,
    Online {
        announcement: Announcement,
    },
    /// Was online and has gone quiet.
    Offline {
        announcement: Announcement,
    },
    /// Plugged in, but nothing answered. It may be a blank board, or something else entirely, so
    /// say that before offering to install firmware on it.
    Silent,
    /// The port could not be opened, usually because another program is using it.
    Unavailable {
        problem: String,
    },
    Installing {
        /// The definition key of the firmware.
        module: String,
        /// From 0 to 1.
        progress: f32,
    },
}

/// What can be asked of a module, one at a time. The answer comes when the module has obeyed and
/// [`crate::State`] shows the result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModuleRequest {
    /// Ask a silent board again. Modules that answer are asked every second without this.
    Identify,
    ReadSettings,
    /// Repeat this for as long as the values are on screen.
    ReadReadings,
    /// Use a value now. A restart loses it unless it is saved.
    Try {
        id: u16,
        value: Value,
    },
    /// What the module itself may send on K-CAN. Like any setting, lost on restart until saved.
    SetAccess {
        access: Access,
    },
    Save,
    Revert,
    Defaults,
    Restart,
    /// USB only. Keeps the module's saved settings.
    Install {
        /// The definition key, such as `button-pad`.
        module: String,
    },
}

impl Module {
    pub(crate) fn new(status: ModuleStatus) -> Self {
        Self {
            status,
            settings: BTreeMap::new(),
            readings: BTreeMap::new(),
            log: VecDeque::new(),
        }
    }

    /// What it last said about itself, if it ever has.
    pub fn announcement(&self) -> Option<&Announcement> {
        match &self.status {
            ModuleStatus::Online { announcement } | ModuleStatus::Offline { announcement } => {
                Some(announcement)
            }
            _ => None,
        }
    }

    pub fn is_online(&self) -> bool {
        matches!(self.status, ModuleStatus::Online { .. })
    }
}

/// Every module the engine knows about.
pub type Modules = BTreeMap<ModuleAddress, Module>;
