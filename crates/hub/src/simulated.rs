//! Invented traffic and modules, so the app and the command-line tool can be developed without a
//! car.

pub mod module;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use e87_core::can::{Access, Bus, CanId, Frame, Payload, TimedFrame};
use e87_core::hub::Link;
use e87_core::module::{Definition, is_module_id};
use tokio::sync::mpsc;

use crate::buses::{Buses, Health, Received};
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

impl Simulated {
    /// Must be called inside a Tokio runtime.
    pub fn start() -> (Self, Received) {
        let (frames, received) = mpsc::channel(4096);
        let (sent, heard) = mpsc::channel(4096);
        tokio::spawn(drive(frames.clone(), heard));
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
        if frame.bus == Bus::Kcan && is_module_id(frame.id) {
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

/// A gentle lap: speed and engine speed rise and fall together every 40 seconds.
async fn drive(frames: mpsc::Sender<TimedFrame>, mut sent: mpsc::Receiver<Frame>) {
    let mut modules = MODULES.map(|text| {
        SimulatedModule::new(Definition::parse(text).expect("definition files are tested"))
    });
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    let mut step = 0_u64;
    loop {
        let replies = tokio::select! {
            _ = tick.tick() => {
                let mut due = traffic(step);
                if step.is_multiple_of(100) {
                    let announced = modules.iter_mut().filter_map(SimulatedModule::announce);
                    due.extend(announced.map(on_kcan));
                }
                step += 1;
                due
            }
            frame = sent.recv() => {
                let Some(frame) = frame else { return };
                let around = Surroundings {
                    kph: kph(step),
                    seconds: step as f64 / 100.0,
                };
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

/// From standing still to 160 km/h and back.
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

fn timed(frame: Frame, sent: bool) -> TimedFrame {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    TimedFrame {
        at_us: now.as_micros() as u64,
        frame,
        sent,
    }
}
