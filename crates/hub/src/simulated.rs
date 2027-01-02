//! Invented traffic and modules, so the app and the command-line tool can be developed without a
//! car.

pub mod module;

use std::time::Duration;

use cancraft_core::can::{Access, Bus, CanId, Frame, Payload, TimedFrame};
use cancraft_core::hub::Link;
use cancraft_core::module::Definition;
use tokio::sync::mpsc;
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

pub struct Simulated {
    frames: mpsc::Sender<TimedFrame>,
    /// Frames the hub sent, for the modules to hear.
    sent: mpsc::Sender<Frame>,
}

const ROAD_SPEED: CanId = CanId::new(0x1A0);
/// As long as the firmware believes it.
const SPEED_LASTS: Duration = Duration::from_millis(200);

/// Who the modules hear the road speed from.
enum Car {
    /// Invented here, with the rest of a car's traffic.
    Lap,
    /// Whoever pretends to be the car, as on a real bench. Believed however fast it changes, which
    /// the firmware does not.
    Absent { heard: Option<(f64, Instant)> },
}

impl Car {
    fn kph(&self, step: u64) -> Option<f64> {
        match self {
            Self::Lap => Some(kph(step)),
            Self::Absent { heard } => heard
                .filter(|(_, at)| at.elapsed() < SPEED_LASTS)
                .map(|(kph, _)| kph),
        }
    }
}

/// Each must be started inside a Tokio runtime.
impl Simulated {
    /// A car driving a gentle lap, with our modules in it.
    pub fn start() -> (Self, Received) {
        Self::with(Car::Lap)
    }

    /// Our modules on a bench. Nothing else says anything until someone pretends to be the car.
    pub fn bench() -> (Self, Received) {
        Self::with(Car::Absent { heard: None })
    }

    fn with(car: Car) -> (Self, Received) {
        let (frames, received) = mpsc::channel(4096);
        let (sent, heard) = mpsc::channel(4096);
        tokio::spawn(drive(car, frames.clone(), heard));
        (Self { frames, sent }, received)
    }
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

async fn drive(mut car: Car, frames: mpsc::Sender<TimedFrame>, mut sent: mpsc::Receiver<Frame>) {
    let mut modules = MODULES.map(|text| {
        SimulatedModule::new(Definition::parse(text).expect("definition files are tested"))
    });
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    let mut step = 0_u64;
    loop {
        let around = |car: &Car| Surroundings {
            kph: car.kph(step),
            seconds: step as f64 / 100.0,
        };
        let replies = tokio::select! {
            _ = tick.tick() => {
                let mut due = match car {
                    Car::Lap => traffic(step),
                    Car::Absent { .. } => Vec::new(),
                };
                if step.is_multiple_of(100) {
                    let around = around(&car);
                    let announced = modules.iter_mut().filter_map(|it| it.announce(around));
                    due.extend(announced.map(on_kcan));
                }
                step += 1;
                due
            }
            frame = sent.recv() => {
                let Some(frame) = frame else { return };
                if let (Car::Absent { heard }, ROAD_SPEED) = (&mut car, frame.id)
                    && let &[low, high, ..] = frame.data.as_slice()
                {
                    let decikph = u16::from_le_bytes([low, high & 0x0F]);
                    *heard = Some((f64::from(decikph) / 10.0, Instant::now()));
                }
                let around = around(&car);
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
        for frame in replies {
            if frames.send(timed(frame, false)).await.is_err() {
                return;
            }
        }
    }
}

fn on_kcan((id, data): (CanId, Payload)) -> Frame {
    Frame {
        bus: Bus::Kcan,
        id,
        data,
    }
}

/// Speed and engine speed rise and fall together every 40 seconds, from standing still to 160 km/h
/// and back.
fn effort(step: u64) -> f64 {
    0.5 - 0.5 * (step as f64 / 100.0 * std::f64::consts::TAU / 40.0).cos()
}

fn kph(step: u64) -> f64 {
    effort(step) * 160.0
}

fn traffic(step: u64) -> Vec<Frame> {
    let due = |every_ms: u64| step.is_multiple_of(every_ms / 10);
    let seconds = step as f64 / 100.0;
    let effort = effort(step);
    let counter = (step / 2 % 15) as u8;
    let mut frames = Vec::new();
    let mut add = |bus, id, data: &[u8]| {
        frames.push(Frame {
            bus,
            id: CanId::new(id),
            data: Payload::new(data).expect("simulated frames are short"),
        });
    };

    if due(20) {
        let [low, high] = ((kph(step) * 10.0) as u16).to_le_bytes();
        let speed = [low, 0x90 | high, 0, 0x80, 0, 0xFF, counter << 4 | 0x0F, 0];
        add(Bus::Kcan, 0x1A0, &speed);
        add(Bus::Ptcan, 0x1A0, &speed);
    }
    if due(100) {
        let [low, high] = (((900.0 + effort * 5600.0) * 4.0) as u16).to_le_bytes();
        add(Bus::Kcan, 0x0AA, &[0x5F, counter, 0, 0, low, high, 0x80, 0]);
        add(Bus::Kcan, 0x130, &[0x45, 0x41, 0x21, 0x8F, counter]);
        add(Bus::Kcan, 0x316, &[0xFC, 0xFF]);
    }
    if due(10) {
        let [low, high] = ((seconds.sin() * 400.0) as i16).to_le_bytes();
        add(Bus::Fcan, 0x0C4, &[low, high, 0, 0, 0xFC, counter, 0xFF]);
        add(
            Bus::Ptcan,
            0x0A8,
            &[counter, 0xA2, 0x4A, (effort * 255.0) as u8, 0, 0xF0, 0, 0],
        );
    }
    if due(200) {
        add(
            Bus::Kcan,
            0x19E,
            &[0x00, 0xE0, 0xB3, 0xFC, 0xF0, 0x43, 0x00, 0x65],
        );
    }
    if due(1000) {
        for address in [0x00, 0x01, 0x40, 0x60, 0x72] {
            add(
                Bus::Kcan,
                0x480 + address,
                &[0x00, 0x42, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
            );
        }
    }
    frames
}
