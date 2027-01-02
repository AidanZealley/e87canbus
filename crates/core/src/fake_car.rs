//! A pretend E90, for testing and learning without a car.
//!
//! [`Controls`] go in, and [`Car::step`] moves the car on by [`STEP_MS`] and returns what its units
//! say. What can be seen of it is in [`Looks`], which only the car writes, so a picture of it shows
//! what its messages say and not what somebody asked for.
//!
//! It is as close as public recordings and notes about related cars allow, and every [`Control`]
//! says how sure that is. None of it is known of the real car. `docs/fake-car.md` lists the sources.

mod controls;
mod looks;
mod messages;
mod requests;

use std::collections::BTreeMap;

use fastrand::Rng;

pub use controls::{Control, Controls, Kind, Pace, Source};
pub use looks::{Dsc, Ignition, Lamps, Looks};

use crate::can::{Bus, CanId, Frame, Payload};
use messages::Message;
use requests::Requests;

pub const STEP_MS: u32 = 10;
const STEP: f32 = STEP_MS as f32 / 1000.0;
/// A real unit notices a press however short it is, and says so for at least this long.
const SHORTEST_PRESS: f32 = 0.3;
/// Holding the DTC button for this long turns stability control off.
const LONG_PRESS: f32 = 2.5;

/// The message with the road speed, which modules listen for.
pub const ROAD_SPEED: CanId = CanId::new(0x1A0);

/// The road speed in such a message, in km/h.
pub fn road_speed(data: &Payload) -> Option<f64> {
    let &[low, high, ..] = data.as_slice() else {
        return None;
    };
    Some(f64::from(u16::from_le_bytes([low, high & 0x0F])) / 10.0)
}

/// An id that says something about a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    pub control: Control,
    pub bus: Bus,
    pub id: CanId,
    /// It is the control itself, and not something that follows from it.
    pub itself: bool,
}

pub struct Car {
    looks: Looks,
    /// How long ago each button last went down, and whether it is down still.
    presses: BTreeMap<Control, Press>,
    requests: Requests,
    messages: Vec<Message>,
    step: u64,
    rng: Rng,
}

#[derive(Debug, Clone, Copy)]
struct Press {
    down: bool,
    seconds: f32,
}

impl Default for Car {
    fn default() -> Self {
        Self::new()
    }
}

impl Car {
    /// Uses the ids that a real one does.
    pub fn new() -> Self {
        Self::with(messages::all(), Rng::with_seed(0))
    }

    /// Every id is somewhere new, so that neither a person nor an agent can know it beforehand.
    /// The same seed hides them in the same places.
    pub fn shuffled(seed: u64) -> Self {
        let mut rng = Rng::with_seed(seed);
        let mut messages = messages::all();
        for bus in Bus::ALL {
            let on_bus = || messages::all().into_iter().filter(|it| it.bus == bus);
            // Ids from 0x700 belong to our own modules.
            let mut ids = rng.choose_multiple(0x080..0x700, on_bus().count());
            rng.shuffle(&mut ids);
            let hidden = messages.iter_mut().filter(|it| it.bus == bus);
            for (message, id) in hidden.zip(ids) {
                message.id = CanId::new(id);
            }
        }
        Self::with(messages, rng)
    }

    fn with(mut messages: Vec<Message>, mut rng: Rng) -> Self {
        let looks = Looks::default();
        for message in &mut messages {
            message.start(&looks, &mut rng);
        }
        Self {
            looks,
            presses: BTreeMap::new(),
            requests: Requests::default(),
            messages,
            step: 0,
            rng,
        }
    }

    pub fn looks(&self) -> &Looks {
        &self.looks
    }

    /// Something else on the bus, such as the button pad asking for stability control to be off.
    pub fn hear(&mut self, frame: &Frame) {
        if frame.bus == Bus::Kcan {
            self.requests.hear(frame, &mut self.looks);
        }
    }

    /// Everything sent in the next [`STEP_MS`].
    pub fn step(&mut self, controls: &Controls) -> Vec<Frame> {
        self.work(controls);
        self.requests.pass(STEP, &mut self.looks);
        self.looks.pass(STEP);
        let step = self.step;
        self.step += 1;
        let (looks, rng) = (&self.looks, &mut self.rng);
        let due = self.messages.iter_mut();
        due.filter_map(|message| message.say(step, looks, rng))
            .collect()
    }

    /// Takes the controls as they are now, except that a button stays down for long enough to be
    /// noticed.
    fn work(&mut self, controls: &Controls) {
        let mut at = *controls;
        for button in Control::ALL
            .into_iter()
            .filter(|it| it.kind() == Kind::Button)
        {
            let down = controls.is_on(button);
            let press = self.presses.entry(button).or_insert(Press {
                down: false,
                seconds: f32::INFINITY,
            });
            press.seconds += STEP;
            if down && !press.down {
                press.seconds = 0.0;
                self.looks.pressed(button);
            }
            let long = press.down && press.seconds >= LONG_PRESS;
            if button == Control::Dtc && long {
                self.looks.dsc_held();
            }
            press.down = down;
            if press.seconds < SHORTEST_PRESS {
                at.set(button, 1.0);
            }
        }
        self.looks.at = at;
    }

    /// Which ids say something about each control. Found by working every control of a car like
    /// this one, so it cannot disagree with what the car sends.
    pub fn answers(&self) -> Vec<Answer> {
        let parked = Controls::default();
        let rest = self.said(&parked, 0);
        let mut answers = Vec::new();
        for control in Control::ALL {
            let mut worked = parked;
            let most = control.kind().worked();
            let already = parked.get(control) == most;
            worked.set(control, if already { 0.0 } else { most });
            let during = self.said(&worked, 0);
            let after = match control.kind() {
                Kind::Button => self.said(&worked, 100),
                _ => during.clone(),
            };
            let real = messages::all();
            let told = self.messages.iter().zip(&real).enumerate();
            let told = told.filter(|(index, _)| {
                during[*index] != rest[*index] || after[*index] != rest[*index]
            });
            let mut told: Vec<Answer> = told
                .map(|(_, (message, real))| Answer {
                    control,
                    bus: message.bus,
                    id: message.id,
                    itself: real.bus == Bus::Kcan && real.id == control.id(),
                })
                .collect();
            told.sort_by_key(|answer| !answer.itself);
            answers.extend(told);
        }
        answers
    }

    /// What every message would say a second after the controls were put somewhere, and then
    /// `steps` after any button was let go.
    fn said(&self, controls: &Controls, steps: u32) -> Vec<[u8; 8]> {
        let mut car = Self::with(messages::all(), Rng::with_seed(0));
        for _ in 0..100 {
            car.work(controls);
            car.looks.pass(STEP);
        }
        for _ in 0..steps {
            car.work(&controls.let_go());
            car.looks.pass(STEP);
        }
        let messages = car.messages.iter();
        messages
            .map(|message| message.content(&car.looks))
            .collect()
    }
}

#[cfg(test)]
mod tests;
