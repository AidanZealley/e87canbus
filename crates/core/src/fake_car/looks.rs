use serde::{Deserialize, Serialize};

use super::{Control, Controls, Pace};

/// What the driver has chosen, or that it is broken. Never that it is intervening.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dsc {
    #[default]
    On,
    /// More wheel spin than usual is allowed.
    Dtc,
    Off,
    Fault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ignition {
    Off,
    On,
    Running,
}

/// Every light that is lit at this moment, so one that flashes is there half of the time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Lamps {
    pub side: bool,
    pub dipped: bool,
    pub main: bool,
    pub front_fogs: bool,
    pub rear_fogs: bool,
    pub brake: bool,
    pub reverse: bool,
    pub left: bool,
    pub right: bool,
}

/// Everything that can be seen of the car. Its messages are made from this and nothing else.
#[derive(Debug, Clone, PartialEq)]
pub struct Looks {
    /// The controls as the car noticed them.
    pub at: Controls,
    pub kph: f32,
    /// Since the last step, in metres a second each second.
    pub acceleration: f32,
    /// How far the car has gone, in metres.
    pub metres: f32,
    pub rpm: f32,
    /// Of the steering wheel. Positive to the left, as the car has it.
    pub steering: f32,
    /// Degrees a second.
    pub steering_speed: f32,
    /// 0 is closed and 1 is open. It takes a moment to follow its control.
    pub window: f32,
    pub reversing: bool,
    pub coolant: f32,
    pub oil: f32,
    pub hazards: bool,
    pub front_fogs: bool,
    pub rear_fogs: bool,
    pub locked: bool,
    /// From 0 to 3.
    pub seat_heating: u8,
    pub m_mode: bool,
    /// As the driver or another unit chose it. [`Self::dsc`] says what it is.
    pub(super) chosen: Dsc,
    /// Lights that another unit asked to flash, as it asked for them.
    pub(super) flashing: u8,
    /// The two front fogs that a diagnostic tool, or something acting as one, holds on.
    pub(super) forced_fogs: [bool; 2],
    /// Since the lights that flash last came on together, and since the wipers last started.
    flash: f32,
    wipe: f32,
}

impl Default for Looks {
    fn default() -> Self {
        Self {
            at: Controls::default(),
            kph: 0.0,
            acceleration: 0.0,
            metres: 0.0,
            rpm: IDLE,
            steering: 0.0,
            steering_speed: 0.0,
            window: 0.0,
            reversing: false,
            coolant: 82.0,
            oil: 88.0,
            hazards: false,
            front_fogs: false,
            rear_fogs: false,
            locked: false,
            seat_heating: 0,
            m_mode: false,
            chosen: Dsc::On,
            flashing: 0,
            forced_fogs: [false; 2],
            flash: 0.0,
            wipe: 0.0,
        }
    }
}

const IDLE: f32 = 780.0;
const MOST_RPM: f32 = 7000.0;
/// From straight ahead to either end.
const LOCK: f32 = 540.0;
/// Steering wheel degrees for each degree of the wheels.
const STEERING_RATIO: f32 = 16.0;
const WHEELBASE: f32 = 2.76;
const TRACK: f32 = 1.5;
/// Turns of the engine for each turn of a wheel, by gear.
const GEARS: [f32; 6] = [14.1, 8.0, 5.2, 4.0, 3.2, 2.7];
const WHEEL_ROUND: f32 = 1.99;
/// How much speed changes by itself on the way to a chosen one.
pub const KPH_PER_SECOND: f32 = 20.0;
/// On for half of this.
const FLASH: f32 = 0.7;
const WIPE: f32 = 2.0;
const WIPING: f32 = 1.3;

fn toward(now: f32, target: f32, most: f32) -> f32 {
    now + (target - now).clamp(-most, most)
}

impl Looks {
    pub fn ignition(&self) -> Ignition {
        match self.at.choice(Control::Ignition) {
            0 => Ignition::Off,
            1 => Ignition::On,
            _ => Ignition::Running,
        }
    }

    pub fn dsc(&self) -> Dsc {
        match self.at.is_on(Control::DscFault) {
            true => Dsc::Fault,
            false => self.chosen,
        }
    }

    pub fn lamps(&self) -> Lamps {
        let on = self.ignition() > Ignition::Off;
        let lights = self.at.choice(Control::Lights);
        let lit = self.flash < FLASH / 2.0;
        let asked = |bit: u8| lit && self.flashing & bit != 0;
        let side = |way: usize| {
            let way = on && self.at.choice(Control::Indicator) == way;
            asked(1) || (lit && (self.hazards || way))
        };
        Lamps {
            side: lights >= 1 || asked(4),
            dipped: on && lights >= 2,
            main: (on && self.at.is_on(Control::MainBeam)) || asked(2),
            front_fogs: self.forced_fogs.contains(&true) || (on && lights >= 1 && self.front_fogs),
            rear_fogs: on && lights >= 1 && self.rear_fogs,
            brake: self.at.get(Control::Brake) > 0.02,
            reverse: on && self.reversing,
            left: side(1),
            right: side(2),
        }
    }

    pub fn is_wiping(&self) -> bool {
        self.ignition() > Ignition::Off && self.at.is_on(Control::Wipers) && self.wipe < WIPING
    }

    /// How far across the screen the wipers are, from 0 to 1.
    pub fn wiper(&self) -> f32 {
        match self.is_wiping() {
            true => (self.wipe / WIPING * std::f32::consts::PI).sin(),
            false => 0.0,
        }
    }

    /// Of the front wheels. Positive to the left.
    pub fn wheel_angle(&self) -> f32 {
        self.steering / STEERING_RATIO
    }

    /// Degrees a second. Positive to the left.
    pub fn yaw(&self) -> f32 {
        let way = if self.reversing { -1.0 } else { 1.0 };
        let turn = self.kph / 3.6 * self.wheel_angle().to_radians().tan() / WHEELBASE;
        way * turn.to_degrees()
    }

    /// Front left, front right, rear left and rear right, in km/h.
    pub fn wheels(&self) -> [f32; 4] {
        let across = self.yaw().abs().to_radians() * TRACK / 2.0 * 3.6;
        let [left, right] = match self.steering > 0.0 {
            true => [self.kph - across, self.kph + across],
            false => [self.kph + across, self.kph - across],
        };
        [left, right, left, right].map(|kph| kph.max(0.0))
    }

    /// In newton metres, roughly.
    pub fn torque(&self) -> f32 {
        match self.ignition() {
            Ignition::Running => self.at.get(Control::Accelerator) * 300.0,
            _ => 0.0,
        }
    }

    pub(super) fn pressed(&mut self, button: Control) {
        match button {
            Control::Hazards => self.hazards = !self.hazards,
            Control::FrontFogs => self.front_fogs = !self.front_fogs,
            Control::RearFogs => self.rear_fogs = !self.rear_fogs,
            Control::Lock => self.locked = true,
            Control::Unlock => self.locked = false,
            Control::SeatHeating => self.seat_heating = (self.seat_heating + 3) % 4,
            Control::MButton => self.m_mode = !self.m_mode,
            Control::Dtc => {
                self.chosen = match self.chosen {
                    Dsc::On | Dsc::Fault => Dsc::Dtc,
                    Dsc::Dtc | Dsc::Off => Dsc::On,
                };
            }
            _ => {}
        }
    }

    pub(super) fn dsc_held(&mut self) {
        self.chosen = Dsc::Off;
    }

    pub(super) fn pass(&mut self, seconds: f32) {
        self.flash = (self.flash + seconds) % FLASH;
        self.wipe = (self.wipe + seconds) % WIPE;
        if self.ignition() == Ignition::Off {
            // Starting the car always turns it back on.
            self.chosen = Dsc::On;
        }
        let before = self.steering;
        self.steering = (0.5 - self.at.get(Control::Steering)) * 2.0 * LOCK;
        self.steering_speed = (self.steering - before) / seconds;
        let open = self.at.get(Control::DriversWindow);
        self.window = toward(self.window, open, seconds * 0.35);
        self.drive(seconds);
        self.warm(seconds);
    }

    fn drive(&mut self, seconds: f32) {
        if self.kph == 0.0 {
            self.reversing = self.at.is_on(Control::Reverse);
        }
        let running = self.ignition() == Ignition::Running;
        let clutch = self.at.is_on(Control::Clutch);
        let pedal = self.at.get(Control::Accelerator);
        let parked = self.at.is_on(Control::Handbrake);
        let before = self.kph;
        self.kph = match self.at.pace {
            Pace::Jump(kph) => kph.max(0.0),
            Pace::Toward(kph) => toward(self.kph, kph.max(0.0), KPH_PER_SECOND * seconds),
            Pace::Pedals => {
                let push = match running && !clutch && !parked {
                    true => pedal * 5.0 * (1.0 - self.kph / 260.0).max(0.0),
                    false => 0.0,
                };
                let hold = match parked {
                    true => 4.0,
                    false => 0.3,
                };
                let drag = hold + self.kph * self.kph * 0.00002;
                let brake = self.at.get(Control::Brake) * 9.0;
                (self.kph + (push - brake - drag) * 3.6 * seconds).max(0.0)
            }
        };
        if self.reversing && self.at.pace == Pace::Pedals {
            self.kph = self.kph.min(30.0);
        }
        self.acceleration = (self.kph - before) / 3.6 / seconds;
        self.metres += self.kph / 3.6 * seconds;

        let turning = match self.gear() {
            _ if !running => 0.0,
            Some(gear) if !clutch => {
                let wheel = self.kph / 3.6 / WHEEL_ROUND * 60.0;
                (wheel * GEARS[gear]).max(IDLE)
            }
            _ => IDLE + pedal * 5500.0,
        };
        self.rpm = toward(self.rpm, turning.min(MOST_RPM), 6000.0 * seconds);
    }

    /// Counted from 0. `None` while standing still.
    pub fn gear(&self) -> Option<usize> {
        let fits = |gear: &usize| self.kph < [30.0, 60.0, 95.0, 130.0, 170.0][*gear];
        let gear = (0..5).find(fits).unwrap_or(5);
        (self.kph > 0.5).then_some(gear)
    }

    fn warm(&mut self, seconds: f32) {
        let (water, oil) = match self.ignition() {
            Ignition::Running => (95.0, 92.0 + self.rpm / 400.0),
            _ => (20.0, 20.0),
        };
        self.coolant += (water - self.coolant) * seconds / 150.0;
        self.oil += (oil - self.oil) * seconds / 300.0;
    }
}
