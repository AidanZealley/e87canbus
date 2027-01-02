use std::collections::{BTreeMap, BTreeSet};

use cancraft_core::action::Action;
use cancraft_core::can::{Access, Bus, CanId, TimedFrame};
use cancraft_core::catalogue::{Actions, Messages, Units};
use cancraft_core::hub::{BusStatus, HubRole, RepeatingFrame};
use cancraft_core::module::{Announcement, Definition};
use cancraft_core::profile::Profiles;
use serde::{Deserialize, Serialize, Serializer};

use crate::countdown::Counting;
use crate::investigation::{CarKind, Investigation, InvestigationInfo};
use crate::modules::Modules;

/// The default is an engine that knows nothing and is connected to nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub connection: Connection,
    /// What this engine calls itself to the hub, as [`BusStatus::held_by`] would show it.
    pub client: String,
    /// The hub's most recent refusal, until the next command succeeds in reaching it.
    pub refusal: Option<String>,
    /// Modules heard since connecting, whether or not they are still there, and USB boards that
    /// are plugged in now.
    #[serde(with = "pairs")]
    pub modules: Modules,
    /// Whether boards plugged in by USB are being looked for.
    pub usb: bool,
    /// What is known about the real car. Anything added while the car is a fake one is forgotten when
    /// it is left, and a practice car starts with nothing.
    pub messages: Messages,
    pub units: Units,
    /// What a button can make the car do. The same goes for these as for `messages`.
    /// [`Self::button_actions`] adds what it can make our modules do.
    pub actions: Actions,
    /// Layouts for button pads. Only a practice car has its own of these. Any other fake car uses the
    /// real one's, which name nothing that was found there.
    pub profiles: Profiles,
    pub definitions: Vec<Definition>,
    /// Whether someone at the app can see and answer requests.
    pub attended: bool,
    pub agent: Agent,
    pub investigation: Option<Investigation>,
    /// A countdown for one of its unanswered requests. It is over as soon as that is not so.
    pub counting: Option<Counting>,
    /// What the person is repeating. An agent's repeats are in the investigation's approvals.
    pub repeating: Vec<RepeatingFrame>,
    pub stand_in: StandIn,
    /// Every investigation on disk, newest first, including the open one.
    pub investigations: Vec<InvestigationInfo>,
    /// Ids to draw attention to on every screen.
    pub highlights: BTreeSet<(Bus, CanId)>,
}

/// Whether anything is joined through `cancraft`. An agent is joined while it waits for the person,
/// and gone while it thinks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Agent {
    #[default]
    NeverSeen,
    Here {
        since_us: u64,
    },
    Gone {
        since_us: u64,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Connection {
    #[default]
    Disconnected,
    Connecting {
        address: String,
        /// Why the previous attempt failed or the last connection ended.
        problem: Option<String>,
    },
    Connected {
        address: String,
        hub: HubInfo,
        buses: Vec<BusStatus>,
    },
}

/// What is speaking for the car on a bench, which only one thing does at a time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StandIn {
    #[default]
    Nobody,
    /// A saved investigation.
    Recording(Playing),
    FakeCar,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playing {
    /// Its folder in `investigations/`.
    pub investigation: String,
    pub position_us: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubInfo {
    pub name: String,
    pub version: String,
    pub role: HubRole,
}

impl std::fmt::Display for HubInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let role = match self.role {
            HubRole::Car => "in the car",
            HubRole::Bench => "on the bench",
            HubRole::Simulated => "invented traffic",
            HubRole::Practice => "a pretend car",
        };
        write!(f, "{} ({role})", self.name)
    }
}

/// One row per id, as a sniffer shows it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(from = "Vec<TraceRow>")]
pub struct Trace {
    pub rows: BTreeMap<(Bus, CanId), TraceRow>,
}

/// Writes a map as a list, because JSON's keys can only be text.
mod pairs {
    use super::{BTreeMap, Deserialize, Serialize, Serializer};
    use serde::Deserializer;

    pub fn serialize<K: Serialize, V: Serialize, S: Serializer>(
        map: &BTreeMap<K, V>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(map)
    }

    pub fn deserialize<'de, K, V, D>(deserializer: D) -> Result<BTreeMap<K, V>, D::Error>
    where
        K: Deserialize<'de> + Ord,
        V: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Vec::<(K, V)>::deserialize(deserializer).map(|pairs| pairs.into_iter().collect())
    }
}

/// Only the rows, which hold their own keys. JSON has no keys made of two parts.
impl Serialize for Trace {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.rows.values())
    }
}

impl From<Vec<TraceRow>> for Trace {
    fn from(rows: Vec<TraceRow>) -> Self {
        let key = |row: &TraceRow| (row.latest.frame.bus, row.latest.frame.id);
        Self {
            rows: rows.into_iter().map(|row| (key(&row), row)).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TraceRow {
    pub latest: TimedFrame,
    pub count: u64,
    /// Smoothed gap between frames. `None` until the second one.
    pub every_ms: Option<f32>,
    /// When each byte last changed, on the same clock as frames. Zero if it never has.
    pub changed_us: [u64; 8],
}

impl Trace {
    pub(crate) fn record(&mut self, frame: TimedFrame) {
        let key = (frame.frame.bus, frame.frame.id);
        let Some(row) = self.rows.get_mut(&key) else {
            self.rows.insert(
                key,
                TraceRow {
                    latest: frame,
                    count: 1,
                    every_ms: None,
                    changed_us: [0; 8],
                },
            );
            return;
        };
        let (before, after) = (row.latest.frame.data, frame.frame.data);
        for (index, changed) in row.changed_us.iter_mut().enumerate() {
            if before.as_slice().get(index) != after.as_slice().get(index) {
                *changed = frame.at_us;
            }
        }
        let gap = frame.at_us.saturating_sub(row.latest.at_us) as f32 / 1000.0;
        row.every_ms = Some(row.every_ms.map_or(gap, |mean| mean + (gap - mean) * 0.1));
        row.count += 1;
        row.latest = frame;
    }
}

impl From<HubRole> for CarKind {
    fn from(role: HubRole) -> Self {
        match role {
            HubRole::Car | HubRole::Bench => Self::Real,
            HubRole::Simulated => Self::Fake,
            HubRole::Practice => Self::Practice,
        }
    }
}

impl State {
    /// Everything the hub should be repeating, whoever asked for it.
    pub(crate) fn repeats(&self) -> Vec<RepeatingFrame> {
        let agents = self.investigation.iter().flat_map(Investigation::repeats);
        self.repeating.iter().copied().chain(agents).collect()
    }

    /// Where the traffic comes from.
    pub fn car(&self) -> CarKind {
        match &self.connection {
            _ if self.stand_in == StandIn::FakeCar => CarKind::Fake,
            Connection::Connected { hub, .. } => hub.role.into(),
            _ => CarKind::Real,
        }
    }

    /// The saved investigation being sent to a bench.
    pub fn playing(&self) -> Option<&Playing> {
        match &self.stand_in {
            StandIn::Recording(playing) => Some(playing),
            StandIn::Nobody | StandIn::FakeCar => None,
        }
    }

    /// Whether traffic is being recorded, rather than an old investigation being open or none.
    pub fn is_recording(&self) -> bool {
        let open = self.investigation.as_ref();
        open.is_some_and(Investigation::is_recording)
    }

    /// What the hub currently allows on a bus.
    pub fn access(&self, bus: Bus) -> Access {
        self.bus(bus).map_or(Access::Listen, |status| status.access)
    }

    /// What this engine may do on a bus, as the hub last said. [`Self::access`] is the same whoever
    /// holds the bus.
    pub(crate) fn own_access(&self, bus: Bus) -> Access {
        let own = self
            .bus(bus)
            .filter(|it| it.held_by.as_ref() == Some(&self.client));
        own.map_or(Access::Listen, |it| it.access)
    }

    /// The buses that something could speak for the car on, as they allow this engine the car's ids.
    pub fn plays_on(&self) -> BTreeSet<Bus> {
        let buses = Bus::ALL.into_iter();
        buses
            .filter(|bus| self.own_access(*bus) == Access::Car)
            .collect()
    }

    /// Whether the hub would pass this on if this engine sent it.
    pub fn may_send(&self, bus: Bus, id: CanId) -> bool {
        self.own_access(bus).permits(id)
    }

    /// Whether this engine may send to our modules on K-CAN.
    pub fn reaches_modules(&self) -> bool {
        self.own_access(Bus::Kcan) >= Access::Modules
    }

    /// What the hub last said about a bus. `None` while there is no hub.
    pub fn bus(&self, bus: Bus) -> Option<&BusStatus> {
        match &self.connection {
            Connection::Connected { buses, .. } => buses.iter().find(|status| status.bus == bus),
            _ => None,
        }
    }

    /// Everything a button can be pointed at: the car's first, and then our modules' commands.
    pub fn button_actions(&self) -> impl Iterator<Item = Action> {
        let car = self.actions.actions.iter().map(|it| it.action.clone());
        let modules = self.definitions.iter();
        car.chain(modules.flat_map(Definition::button_actions))
    }

    pub fn definition(&self, module: &Announcement) -> Option<&Definition> {
        self.definitions
            .iter()
            .find(|definition| definition.module_type == module.module_type)
    }
}
