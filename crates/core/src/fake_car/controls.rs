use serde::{Deserialize, Serialize};

use crate::can::CanId;

/// How sure it is that an E90 says it this way. Nothing here is known of the real car.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// In a public recording of an E90 or E92 M3, and checked there.
    Recorded,
    /// Somebody published it. It is not in a recording that was checked.
    Documented,
    /// Made up, to have something to show.
    Guessed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// On while it is held.
    Button,
    /// Stays where it is put.
    Switch,
    /// Anywhere from 0 to 1.
    Dial {
        from: &'static str,
        to: &'static str,
        /// Where it is when nobody touches it.
        rest: f32,
    },
    /// One of these, counted from 0.
    Choice(&'static [&'static str]),
}

impl Kind {
    /// Somewhere else than where it rests.
    pub fn worked(self) -> f32 {
        match self {
            Self::Button | Self::Switch => 1.0,
            Self::Dial { .. } => 0.9,
            Self::Choice(names) => (names.len() - 1) as f32,
        }
    }
}

const fn dial(from: &'static str, to: &'static str, rest: f32) -> Kind {
    Kind::Dial { from, to, rest }
}

/// Something in the car that a person can work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    Ignition,
    Accelerator,
    Brake,
    Clutch,
    Steering,
    Handbrake,
    Reverse,
    Lights,
    MainBeam,
    Indicator,
    Hazards,
    FrontFogs,
    RearFogs,
    Wipers,
    DriversDoor,
    PassengersDoor,
    RearRightDoor,
    RearLeftDoor,
    Boot,
    Bonnet,
    DriversWindow,
    Lock,
    Unlock,
    Dtc,
    MButton,
    SeatHeating,
    Fan,
    DscFault,
}

impl Control {
    pub const ALL: [Self; 28] = [
        Self::Ignition,
        Self::Accelerator,
        Self::Brake,
        Self::Clutch,
        Self::Steering,
        Self::Handbrake,
        Self::Reverse,
        Self::Lights,
        Self::MainBeam,
        Self::Indicator,
        Self::Hazards,
        Self::FrontFogs,
        Self::RearFogs,
        Self::Wipers,
        Self::DriversDoor,
        Self::PassengersDoor,
        Self::RearRightDoor,
        Self::RearLeftDoor,
        Self::Boot,
        Self::Bonnet,
        Self::DriversWindow,
        Self::Lock,
        Self::Unlock,
        Self::Dtc,
        Self::MButton,
        Self::SeatHeating,
        Self::Fan,
        Self::DscFault,
    ];

    fn facts(self) -> (&'static str, Kind, u16, Source) {
        use Kind::{Button, Choice, Switch};
        use Source::{Documented, Guessed, Recorded};
        match self {
            Self::Ignition => {
                let choice = Choice(&["Off", "On", "Running"]);
                ("Ignition", choice, 0x130, Recorded)
            }
            Self::Accelerator => {
                let pedal = dial("released", "floor", 0.0);
                ("Accelerator", pedal, 0x0AA, Recorded)
            }
            Self::Brake => ("Brake", dial("released", "floor", 0.0), 0x0A8, Recorded),
            Self::Clutch => ("Clutch", dial("released", "floor", 0.0), 0x0A8, Recorded),
            Self::Steering => (
                "Steering wheel",
                dial("left", "right", 0.5),
                0x0C4,
                Recorded,
            ),
            Self::Handbrake => ("Handbrake", Switch, 0x34F, Recorded),
            Self::Reverse => ("Reverse gear", Switch, 0x21A, Recorded),
            Self::Lights => {
                let choice = Choice(&["Off", "Side", "Dipped"]);
                ("Lights", choice, 0x21A, Recorded)
            }
            Self::MainBeam => ("Main beam", Switch, 0x21A, Documented),
            Self::Indicator => {
                let choice = Choice(&["Off", "Left", "Right"]);
                ("Indicators", choice, 0x1F6, Documented)
            }
            Self::Hazards => ("Hazards", Button, 0x1F6, Documented),
            Self::FrontFogs => ("Front fogs", Button, 0x21A, Documented),
            Self::RearFogs => ("Rear fogs", Button, 0x21A, Documented),
            Self::Wipers => ("Wipers", Switch, 0x252, Documented),
            Self::DriversDoor => ("Driver's door", Switch, 0x2FC, Recorded),
            Self::PassengersDoor => ("Passenger's door", Switch, 0x2FC, Documented),
            Self::RearRightDoor => ("Rear right door", Switch, 0x2FC, Documented),
            Self::RearLeftDoor => ("Rear left door", Switch, 0x2FC, Documented),
            Self::Boot => ("Boot", Switch, 0x2FC, Documented),
            Self::Bonnet => ("Bonnet", Switch, 0x2FC, Documented),
            Self::DriversWindow => {
                let window = dial("closed", "open", 0.0);
                ("Driver's window", window, 0x3B6, Recorded)
            }
            Self::Lock => ("Lock", Button, 0x23A, Recorded),
            Self::Unlock => ("Unlock", Button, 0x23A, Recorded),
            Self::Dtc => ("DTC", Button, 0x316, Documented),
            Self::MButton => ("M button", Button, 0x1D6, Recorded),
            Self::SeatHeating => ("Seat heating", Button, 0x1E8, Recorded),
            Self::Fan => {
                let choice = Choice(&["Off", "1", "2", "3", "4", "5", "6", "7"]);
                ("Fan speed", choice, 0x242, Guessed)
            }
            Self::DscFault => ("DSC fault", Switch, 0x19E, Documented),
        }
    }

    pub fn name(self) -> &'static str {
        self.facts().0
    }

    pub fn kind(self) -> Kind {
        self.facts().1
    }

    /// The real id, on K-CAN, that says where the control is.
    pub fn id(self) -> CanId {
        CanId::new(self.facts().2)
    }

    pub fn source(self) -> Source {
        self.facts().3
    }
}

/// How the car comes to move.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pace {
    #[default]
    Pedals,
    /// To this many km/h and then held, no faster than a car could.
    Toward(f32),
    /// To this many km/h at once, which no car could do.
    Jump(f32),
}

/// What a person's hands and feet are doing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Controls {
    positions: [f32; Control::ALL.len()],
    pub pace: Pace,
}

/// Parked, with the engine running, the handbrake on and the side lights lit.
impl Default for Controls {
    fn default() -> Self {
        let mut controls = Self {
            positions: Control::ALL.map(|control| match control.kind() {
                Kind::Dial { rest, .. } => rest,
                _ => 0.0,
            }),
            pace: Pace::Pedals,
        };
        controls.set(Control::Ignition, 2.0);
        controls.set(Control::Handbrake, 1.0);
        controls.set(Control::Lights, 1.0);
        controls
    }
}

impl Controls {
    pub fn get(&self, control: Control) -> f32 {
        self.positions[control as usize]
    }

    pub fn set(&mut self, control: Control, position: f32) {
        self.positions[control as usize] = position;
    }

    pub fn is_on(&self, control: Control) -> bool {
        self.get(control) > 0.5
    }

    pub fn choice(&self, control: Control) -> usize {
        self.get(control).round() as usize
    }

    pub(super) fn let_go(mut self) -> Self {
        for control in Control::ALL {
            if control.kind() == Kind::Button {
                self.set(control, 0.0);
            }
        }
        self
    }
}
