//! A parked car to learn on, with about as much to say as a real one.
//!
//! Someone works its controls, and somewhere in the traffic the car says so. Which ids say what is
//! different for every car, so neither a person nor an agent can know the answer beforehand.

use std::f32::consts::TAU;
use std::time::Duration;

use cancraft_core::can::{Bus, CanId, Frame, Payload, TimedFrame};
use fastrand::Rng;
use tokio::sync::{mpsc, watch};

use super::Simulated;
use crate::buses::Received;
use crate::clock::timed;

/// Something in the car that a person can work.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Control {
    pub name: &'static str,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// 1 while it is held, otherwise 0.
    Button,
    /// Anywhere from 0 to 1.
    Dial {
        from: &'static str,
        to: &'static str,
        /// Where it is when nobody touches it.
        rest: f32,
    },
    /// A whole number, from 0 to this.
    Steps(u8),
}

impl Kind {
    pub fn rest(self) -> f32 {
        match self {
            Self::Button | Self::Steps(_) => 0.0,
            Self::Dial { rest, .. } => rest,
        }
    }
}

const fn button(name: &'static str) -> Control {
    Control {
        name,
        kind: Kind::Button,
    }
}

pub const CONTROLS: [Control; 7] = [
    button("Lock"),
    button("Hazards"),
    button("Fog lights"),
    button("Sport"),
    Control {
        name: "Steering wheel",
        kind: Kind::Dial {
            from: "Left",
            to: "Right",
            rest: 0.5,
        },
    },
    Control {
        name: "Accelerator",
        kind: Kind::Dial {
            from: "Released",
            to: "Floor",
            rest: 0.0,
        },
    },
    Control {
        name: "Fan speed",
        kind: Kind::Steps(7),
    },
];

// Their places in `CONTROLS`.
const LOCK: usize = 0;
const HAZARDS: usize = 1;
const FOG: usize = 2;
const SPORT: usize = 3;
const STEERING: usize = 4;
const ACCELERATOR: usize = 5;
const FAN: usize = 6;
const BUTTONS: [usize; 4] = [LOCK, HAZARDS, FOG, SPORT];

/// Where every control is, in the order of [`CONTROLS`].
pub type Positions = [f32; CONTROLS.len()];

/// The person's side of the car. It is theirs to work, and the car only reads it.
pub struct Cockpit {
    pub positions: watch::Sender<Positions>,
    /// For checking a finding, so nobody should see it until they ask.
    pub answers: Vec<Answer>,
}

/// An id that says something about a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    /// Its place in [`CONTROLS`].
    pub control: usize,
    pub bus: Bus,
    pub id: CanId,
    /// It is the control itself, and not something that follows from it.
    pub itself: bool,
}

/// A car that nobody has seen before. Must be started inside a Tokio runtime.
pub fn start_any() -> (Cockpit, Simulated, Received) {
    start(fastrand::u64(..))
}

/// The traffic is the same for the same seed. Must be started inside a Tokio runtime.
pub fn start(seed: u64) -> (Cockpit, Simulated, Received) {
    let (car, answers) = Car::new(seed);
    let rest = CONTROLS.map(|control| control.kind.rest());
    let (positions, cockpit) = watch::channel(rest);
    let (frames, received) = mpsc::channel(4096);
    let (sent, heard) = mpsc::channel(4096);
    tokio::spawn(drive(car, cockpit, frames.clone(), heard));
    let cockpit = Cockpit { positions, answers };
    (cockpit, Simulated { frames, sent }, received)
}

async fn drive(
    mut car: Car,
    cockpit: watch::Receiver<Positions>,
    frames: mpsc::Sender<TimedFrame>,
    mut sent: mpsc::Receiver<Frame>,
) {
    let mut tick = tokio::time::interval(Duration::from_millis(STEP_MS));
    loop {
        tokio::select! {
            _ = tick.tick() => {
                let positions = *cockpit.borrow();
                for frame in car.step(&positions) {
                    if frames.send(timed(frame, false)).await.is_err() {
                        return;
                    }
                }
            }
            // Nothing in this car listens.
            frame = sent.recv() => if frame.is_none() { return },
        }
    }
}

const STEP_MS: u64 = 10;
/// A real unit notices a press however short it is, and says so for at least this long.
const SHORTEST_PRESS: u64 = 300 / STEP_MS;
/// What follows from a press takes a moment.
const FOLLOWS_AFTER: u64 = 120 / STEP_MS;

/// How a message tells the position of a control.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Tells {
    /// One bit, while the button is held.
    Held(usize),
    /// One bit, changed by every press.
    Switched(usize),
    /// One bit, while any button is held.
    AnyButton,
    /// Two bytes, lowest first, with zero in the middle.
    Precisely(usize),
    /// One byte.
    Simply(usize),
    /// One byte, in steps.
    Coarsely(usize),
    /// One byte: how far it is from rest, either way.
    Distance(usize),
    /// One byte: how fast it is moving, either way.
    Movement(usize),
    /// One byte that catches up over a second or two.
    Slowly(usize),
}

/// Everything the controls do to the traffic. The first for each control is the control itself.
const TOLD: [(Bus, u64, Tells); 18] = [
    (Bus::Kcan, 100, Tells::Held(LOCK)),
    (Bus::Kcan, 200, Tells::Switched(LOCK)),
    (Bus::Kcan, 100, Tells::Held(HAZARDS)),
    (Bus::Kcan, 200, Tells::Switched(HAZARDS)),
    (Bus::Kcan, 200, Tells::Held(FOG)),
    (Bus::Kcan, 200, Tells::Switched(FOG)),
    (Bus::Kcan, 100, Tells::Held(SPORT)),
    (Bus::Ptcan, 200, Tells::Switched(SPORT)),
    (Bus::Kcan, 200, Tells::AnyButton),
    (Bus::Fcan, 10, Tells::Precisely(STEERING)),
    (Bus::Kcan, 200, Tells::Coarsely(STEERING)),
    (Bus::Ptcan, 20, Tells::Distance(STEERING)),
    (Bus::Fcan, 20, Tells::Movement(STEERING)),
    (Bus::Ptcan, 10, Tells::Simply(ACCELERATOR)),
    (Bus::Ptcan, 100, Tells::Slowly(ACCELERATOR)),
    (Bus::Kcan, 1000, Tells::Coarsely(ACCELERATOR)),
    (Bus::Kcan, 200, Tells::Simply(FAN)),
    (Bus::Kcan, 500, Tells::Slowly(FAN)),
];

/// How many ids each bus has, and how often they may be sent.
const BUSES: [(Bus, usize, &[u64]); 3] = [
    (Bus::Kcan, 76, &[100, 200, 200, 500, 1000, 1000]),
    (Bus::Ptcan, 40, &[10, 20, 50, 100, 100, 200, 500]),
    (Bus::Fcan, 26, &[10, 20, 20, 100]),
];

struct Car {
    messages: Vec<Message>,
    presses: [Press; BUTTONS.len()],
    step: u64,
    rng: Rng,
}

#[derive(Debug, Clone, Copy, Default)]
struct Press {
    down: bool,
    /// The step at which it last went down.
    at: Option<u64>,
    /// Changed by every press.
    on: bool,
}

struct Message {
    bus: Bus,
    id: CanId,
    every: u64,
    /// Which of those steps, so that they are not all sent at once.
    phase: u64,
    data: [u8; 8],
    len: usize,
    counter: Option<usize>,
    /// A measurement that is never quite still.
    measures: Option<usize>,
    /// The byte that changes now and then for reasons of its own, and the chance that it does each
    /// time it is sent.
    wanders: Option<(usize, f32)>,
    tells: Option<(Tells, usize)>,
    /// Where the control was, for what follows slowly or depends on how fast it moves.
    was: f32,
}

impl Car {
    fn new(seed: u64) -> (Self, Vec<Answer>) {
        let mut rng = Rng::with_seed(seed);
        let mut messages = Vec::new();
        let mut answers: Vec<Answer> = Vec::new();
        for (bus, count, rates) in BUSES {
            let mut told = TOLD.iter().filter(|(on, ..)| *on == bus);
            // Ids from 0x700 belong to our own modules.
            let mut ids = rng.choose_multiple(0x080..0x700, count);
            rng.shuffle(&mut ids);
            for id in ids {
                let message = match told.next() {
                    Some(&(_, every_ms, tells)) => {
                        Message::telling(bus, id, every_ms, tells, &mut rng)
                    }
                    None => Message::other(bus, id, rates, &mut rng),
                };
                messages.push(message);
            }
        }
        for (_, _, tells) in TOLD {
            let Some(control) = tells.control() else {
                continue;
            };
            let message = messages
                .iter()
                .find(|message| message.tells.is_some_and(|(it, _)| it == tells))
                .expect("every bus has room for what it tells");
            answers.push(Answer {
                control,
                bus: message.bus,
                id: message.id,
                itself: !answers.iter().any(|answer| answer.control == control),
            });
        }
        let car = Self {
            messages,
            presses: Default::default(),
            step: 0,
            rng,
        };
        (car, answers)
    }

    /// Everything sent in the next ten milliseconds.
    fn step(&mut self, positions: &Positions) -> Vec<Frame> {
        let step = self.step;
        self.step += 1;
        for (press, button) in self.presses.iter_mut().zip(BUTTONS) {
            let down = positions[button] > 0.5;
            if down && !press.down {
                press.at = Some(step);
                press.on = !press.on;
            }
            press.down = down;
        }
        let Self {
            messages,
            presses,
            rng,
            ..
        } = self;
        let due = messages
            .iter_mut()
            .filter(|message| step % message.every == message.phase);
        due.map(|message| message.say(step, positions, presses, rng))
            .collect()
    }
}

impl Press {
    fn is_held(self, step: u64) -> bool {
        self.down || self.at.is_some_and(|at| step < at + SHORTEST_PRESS)
    }

    fn is_on(self, step: u64) -> bool {
        let too_soon = self.at.is_some_and(|at| step < at + FOLLOWS_AFTER);
        self.on != too_soon
    }
}

impl Message {
    fn telling(bus: Bus, id: u16, every_ms: u64, tells: Tells, rng: &mut Rng) -> Self {
        let mut message = Self::still(bus, id, every_ms, rng);
        // Two bytes may be needed, and the rest shared with something else, as in a real car.
        message.len = 8;
        let places = [0, 2, 4];
        let place = places[rng.usize(..places.len())];
        message.data[place] = 0;
        message.data[place + 1] = 0;
        message.tells = Some((tells, place));
        if rng.bool() {
            message.counter = Some(7);
        }
        if let Some(control) = tells.control() {
            message.was = CONTROLS[control].kind.rest();
        }
        message
    }

    fn other(bus: Bus, id: u16, rates: &[u64], rng: &mut Rng) -> Self {
        let every_ms = rates[rng.usize(..rates.len())];
        let mut message = Self::still(bus, id, every_ms, rng);
        let byte = rng.usize(..message.len);
        // About two in five are never still, two are always still, and one moves now and then.
        match rng.u8(..5) {
            0 => message.counter = Some(byte),
            1 => {
                message.measures = Some(byte);
                if message.len > 2 && rng.bool() {
                    message.counter = Some((byte + 1) % message.len);
                }
            }
            2 => {
                let once_in_seconds = 8.0 + rng.f32() * 40.0;
                message.wanders = Some((byte, every_ms as f32 / 1000.0 / once_in_seconds));
            }
            _ => {}
        }
        message
    }

    fn still(bus: Bus, id: u16, every_ms: u64, rng: &mut Rng) -> Self {
        let every = every_ms / STEP_MS;
        let ordinary = [0x00, 0xFF, 0x00, 0xFF, 0xF0, 0x7F];
        Self {
            bus,
            id: CanId::new(id),
            every,
            phase: rng.u64(..every),
            data: std::array::from_fn(|_| match rng.bool() {
                true => ordinary[rng.usize(..ordinary.len())],
                false => rng.u8(..),
            }),
            len: rng.usize(2..=8),
            counter: None,
            measures: None,
            wanders: None,
            tells: None,
            was: 0.0,
        }
    }

    fn say(&mut self, step: u64, positions: &Positions, presses: &[Press], rng: &mut Rng) -> Frame {
        if let Some(byte) = self.counter {
            let count = (self.data[byte] & 0x0F) + 1;
            self.data[byte] = (self.data[byte] & 0xF0) | (count % 15);
        }
        if let Some(byte) = self.measures {
            let wave = (step as f32 * 0.004 + self.phase as f32)
                .rem_euclid(TAU)
                .sin();
            self.data[byte] = (120.0 + wave * 12.0 + rng.f32() * 6.0) as u8;
        }
        if let Some((byte, chance)) = self.wanders
            && rng.f32() < chance
        {
            self.data[byte] ^= 1 << rng.u8(..8);
        }
        if let Some((tells, place)) = self.tells {
            let seconds = (self.every * STEP_MS) as f32 / 1000.0;
            let value = tells.value(step, seconds, positions, presses, &mut self.was);
            self.data[place..place + 2].copy_from_slice(&value.to_le_bytes());
        }
        Frame {
            bus: self.bus,
            id: self.id,
            data: Payload::new(&self.data[..self.len]).expect("no message is longer than 8 bytes"),
        }
    }
}

impl Tells {
    fn control(self) -> Option<usize> {
        match self {
            Self::Held(control)
            | Self::Switched(control)
            | Self::Precisely(control)
            | Self::Simply(control)
            | Self::Coarsely(control)
            | Self::Distance(control)
            | Self::Movement(control)
            | Self::Slowly(control) => Some(control),
            Self::AnyButton => None,
        }
    }

    /// The value now. `seconds` have passed since the last one, when the control was at `was`.
    fn value(
        self,
        step: u64,
        seconds: f32,
        positions: &Positions,
        presses: &[Press],
        was: &mut f32,
    ) -> u16 {
        let scaled = |control: usize| match CONTROLS[control].kind {
            Kind::Steps(most) => 200.0 / f32::from(most),
            Kind::Button | Kind::Dial { .. } => 200.0,
        };
        let value = match self {
            Self::Held(button) => return u16::from(presses[button].is_held(step)),
            Self::Switched(button) => return u16::from(presses[button].is_on(step)) << 2,
            Self::AnyButton => {
                return u16::from(presses.iter().any(|press| press.is_held(step))) << 4;
            }
            Self::Precisely(control) => {
                let from_rest = positions[control] - CONTROLS[control].kind.rest();
                return ((from_rest * 9000.0).round() as i16).cast_unsigned();
            }
            Self::Simply(control) => match CONTROLS[control].kind {
                Kind::Steps(_) => positions[control],
                Kind::Button | Kind::Dial { .. } => positions[control] * 200.0,
            },
            Self::Coarsely(control) => (positions[control] * 20.0).round() * 10.0,
            Self::Distance(control) => {
                (positions[control] - CONTROLS[control].kind.rest()).abs() * 400.0
            }
            Self::Movement(control) => {
                let speed = (positions[control] - *was).abs() / seconds;
                *was = positions[control];
                speed * 80.0
            }
            Self::Slowly(control) => {
                *was += (positions[control] - *was) * (seconds / 0.8).min(1.0);
                *was * scaled(control)
            }
        };
        u16::from(value.round().clamp(0.0, 255.0) as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    /// Every value each id had, in order, without repeats.
    type Seen = BTreeMap<(Bus, CanId), Vec<Payload>>;

    fn watch(car: &mut Car, positions: &Positions, seconds: u64) -> Seen {
        let mut seen = Seen::new();
        for _ in 0..seconds * 1000 / STEP_MS {
            for frame in car.step(positions) {
                let values = seen.entry((frame.bus, frame.id)).or_default();
                if values.last() != Some(&frame.data) {
                    values.push(frame.data);
                }
            }
        }
        seen
    }

    fn rest() -> Positions {
        CONTROLS.map(|control| control.kind.rest())
    }

    #[test]
    fn it_says_as_much_as_a_real_car() {
        for seed in 0..20 {
            let (mut car, _) = Car::new(seed);
            let seen = watch(&mut car, &rest(), 20);
            assert_eq!(seen.len(), 142, "ids are sent, and none of them twice");
            let busy = seen.values().filter(|values| values.len() > 3).count();
            assert!((30..90).contains(&busy), "{busy} are never still");
        }
    }

    #[test]
    fn every_car_hides_its_controls_somewhere_else() {
        let (_, one) = Car::new(1);
        let (_, same) = Car::new(1);
        let (_, other) = Car::new(2);
        assert_eq!(one, same);
        let ids = |answers: &[Answer]| -> BTreeSet<_> {
            answers.iter().map(|it| (it.bus, it.id)).collect()
        };
        assert!(ids(&one).intersection(&ids(&other)).count() < 3);
    }

    /// What the ids that tell about a control say while it is somewhere, without the counters that
    /// share those messages.
    fn told(car: &mut Car, control: usize, positions: &Positions) -> Vec<BTreeSet<Vec<u8>>> {
        let seen = watch(car, positions, 2);
        let telling = car.messages.iter().filter_map(|message| {
            let (tells, place) = message.tells?;
            let values = &seen[&(message.bus, message.id)];
            let values = values
                .iter()
                .map(|data| data.as_slice()[place..place + 2].to_vec());
            (tells.control() == Some(control)).then(|| values.collect())
        });
        telling.collect()
    }

    #[test]
    fn working_a_control_shows_in_its_ids() {
        for seed in 0..20 {
            for (control, Control { name, kind }) in CONTROLS.into_iter().enumerate() {
                let (mut car, answers) = Car::new(seed);
                let before = told(&mut car, control, &rest());
                assert!(before.iter().all(|values| values.len() == 1), "{name}");
                let mut worked = rest();
                worked[control] = match kind {
                    Kind::Button => 1.0,
                    Kind::Dial { .. } => 0.9,
                    Kind::Steps(most) => most.into(),
                };
                let during = told(&mut car, control, &worked);
                let count = answers.iter().filter(|it| it.control == control).count();
                assert_eq!((before.len(), during.len()), (count, count));
                let changed = before.iter().zip(&during).all(|(a, b)| !b.is_subset(a));
                assert!(changed, "{name} with seed {seed}");
            }
        }
    }

    #[test]
    fn a_press_is_noticed_however_short() {
        let (mut car, _) = Car::new(3);
        told(&mut car, FOG, &rest());
        let mut pressed = rest();
        pressed[FOG] = 1.0;
        car.step(&pressed);
        let after = told(&mut car, FOG, &rest());
        assert!(after.iter().all(|values| values.len() == 2), "{after:?}");
    }
}
