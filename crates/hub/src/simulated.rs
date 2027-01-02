//! Invented traffic and modules, so the app and the command-line tool can be developed without a
//! car. The car is the one in [`cancraft_core::fake_car`].

pub mod module;

use std::f32::consts::TAU;
use std::time::Duration;

use cancraft_core::can::{Access, Bus, CanId, Frame, Payload, TimedFrame};
use cancraft_core::fake_car::{self, Answer, Car, Control, Controls, Looks, Pace, STEP_MS};
use cancraft_core::hub::Link;
use cancraft_core::module::Definition;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::buses::{Buses, Health, Received};
use crate::clock::timed;
use module::{SimulatedModule, Surroundings};

const MODULES: [&str; 2] = [
    include_str!("../../../modules/button-pad.toml"),
    include_str!("../../../modules/steering.toml"),
];
/// Longer than a frame takes at 100 kbit/s, and about how soon the firmware answers.
const ANSWER_AFTER: Duration = Duration::from_millis(2);
/// As long as the firmware believes a road speed.
const SPEED_LASTS: Duration = Duration::from_millis(200);

pub struct Simulated {
    frames: mpsc::Sender<TimedFrame>,
    /// Frames the hub sent, for the car and the modules to hear.
    sent: mpsc::Sender<Frame>,
}

/// The person's side of a car that they drive.
pub struct Cockpit {
    /// Theirs to work, and the car only reads it.
    pub controls: watch::Sender<Controls>,
    /// The car's to write.
    pub looks: watch::Receiver<Looks>,
    /// For checking a finding, so nobody should see it until they ask.
    pub answers: Vec<Answer>,
}

struct Driven {
    car: Car,
    by: Driver,
}

enum Driver {
    /// The same gentle lap again and again.
    Lap,
    Person {
        controls: watch::Receiver<Controls>,
        looks: watch::Sender<Looks>,
    },
}

/// Each must be started inside a Tokio runtime.
impl Simulated {
    /// A car driving a gentle lap, with our modules in it.
    pub fn start() -> (Self, Received) {
        let (car, by) = (Car::new(), Driver::Lap);
        Self::with(Some(Driven { car, by }), our_modules())
    }

    /// Our modules on a bench. Nothing else says anything until someone pretends to be the car.
    pub fn bench() -> (Self, Received) {
        Self::with(None, our_modules())
    }

    /// A parked car for someone to drive, with our modules in it.
    pub fn driven() -> (Cockpit, Self, Received) {
        Self::by_a_person(Car::new(), our_modules())
    }

    /// The same with its ids hidden where the seed says. Our modules would not know it, so it has
    /// none.
    pub fn practice(seed: u64) -> (Cockpit, Self, Received) {
        Self::by_a_person(Car::shuffled(seed), Vec::new())
    }

    fn by_a_person(car: Car, modules: Vec<SimulatedModule>) -> (Cockpit, Self, Received) {
        let (controls, worked) = watch::channel(Controls::default());
        let (looks, seen) = watch::channel(car.looks().clone());
        let cockpit = Cockpit {
            controls,
            looks: seen,
            answers: car.answers(),
        };
        let by = Driver::Person {
            controls: worked,
            looks,
        };
        let (simulated, received) = Self::with(Some(Driven { car, by }), modules);
        (cockpit, simulated, received)
    }

    fn with(car: Option<Driven>, modules: Vec<SimulatedModule>) -> (Self, Received) {
        let (frames, received) = mpsc::channel(4096);
        let (sent, heard) = mpsc::channel(4096);
        tokio::spawn(run(car, modules, frames.clone(), heard));
        (Self { frames, sent }, received)
    }
}

fn our_modules() -> Vec<SimulatedModule> {
    let definitions = MODULES.map(|text| Definition::parse(text).expect("they are tested"));
    definitions.map(SimulatedModule::new).into()
}

impl Buses for Simulated {
    fn set_access(&mut self, _: Bus, _: Access) -> Result<(), String> {
        Ok(())
    }

    fn send(&mut self, frame: Frame) -> Result<(), String> {
        let full = "the simulated bus is full";
        self.frames.try_send(timed(frame, true)).map_err(|_| full)?;
        if frame.bus == Bus::Kcan {
            self.sent.try_send(frame).map_err(|_| full)?;
        }
        Ok(())
    }

    fn health(&mut self, _: Bus) -> Health {
        Health {
            link: Link::Up,
            errors: 0,
            dropped: 0,
        }
    }
}

impl Driven {
    fn step(&mut self, step: u64) -> Vec<Frame> {
        match &self.by {
            Driver::Lap => self.car.step(&lap(step)),
            Driver::Person { controls, looks } => {
                let controls = *controls.borrow();
                let frames = self.car.step(&controls);
                looks.send_replace(self.car.looks().clone());
                frames
            }
        }
    }
}

/// From standing still to 160 km/h and back every 40 seconds, weaving a little.
fn lap(step: u64) -> Controls {
    let seconds = (step * u64::from(STEP_MS)) as f32 / 1000.0;
    let mut controls = Controls::default();
    controls.set(Control::Handbrake, 0.0);
    controls.set(Control::Steering, 0.5 + 0.02 * seconds.sin());
    controls.pace = Pace::Toward(80.0 - 80.0 * (seconds * TAU / 40.0).cos());
    controls
}

async fn run(
    mut car: Option<Driven>,
    mut modules: Vec<SimulatedModule>,
    frames: mpsc::Sender<TimedFrame>,
    mut sent: mpsc::Receiver<Frame>,
) {
    let mut tick = tokio::time::interval(Duration::from_millis(STEP_MS.into()));
    let mut step = 0_u64;
    // What the modules last heard, from this car or whoever pretends to be it. Believed however
    // fast it changes, which the firmware does not.
    let mut speed: Option<(f64, Instant)> = None;
    loop {
        let around = |speed: Option<(f64, Instant)>| Surroundings {
            kph: speed
                .filter(|(_, at)| at.elapsed() < SPEED_LASTS)
                .map(|(kph, _)| kph),
            seconds: (step * u64::from(STEP_MS)) as f64 / 1000.0,
        };
        let said = tokio::select! {
            _ = tick.tick() => {
                let mut due = car.as_mut().map_or_else(Vec::new, |car| car.step(step));
                speed = due.iter().find_map(road_speed).or(speed);
                if step.is_multiple_of(100) {
                    let around = around(speed);
                    let announced = modules.iter_mut().filter_map(|it| it.announce(around));
                    due.extend(announced.map(on_kcan));
                }
                step += 1;
                due
            }
            frame = sent.recv() => {
                let Some(frame) = frame else { return };
                speed = road_speed(&frame).or(speed);
                if let Some(driven) = &mut car {
                    driven.car.hear(&frame);
                }
                let around = around(speed);
                let heard = modules
                    .iter_mut()
                    .flat_map(|module| module.hear(frame.id, frame.data.as_slice(), around));
                let replies: Vec<Frame> = heard.map(on_kcan).collect();
                if !replies.is_empty() {
                    tokio::time::sleep(ANSWER_AFTER).await;
                }
                replies
            }
        };
        for frame in said {
            if frames.send(timed(frame, false)).await.is_err() {
                return;
            }
        }
    }
}

fn road_speed(frame: &Frame) -> Option<(f64, Instant)> {
    let says = (frame.bus, frame.id) == (Bus::Kcan, fake_car::ROAD_SPEED);
    let kph = says.then(|| fake_car::road_speed(&frame.data)).flatten()?;
    Some((kph, Instant::now()))
}

fn on_kcan((id, data): (CanId, Payload)) -> Frame {
    Frame {
        bus: Bus::Kcan,
        id,
        data,
    }
}
