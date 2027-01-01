//! Invented traffic, so the app and the command-line tool can be developed without a car.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use e87_core::can::{Access, Bus, CanId, Frame, Payload, TimedFrame};
use e87_core::hub::Link;
use e87_core::module::{Announcement, Node, Version};
use tokio::sync::mpsc;

use crate::buses::{Buses, Health, Received};

pub struct Simulated {
    frames: mpsc::Sender<TimedFrame>,
}

impl Simulated {
    /// Must be called inside a Tokio runtime.
    pub fn start() -> (Self, Received) {
        let (frames, received) = mpsc::channel(4096);
        tokio::spawn(drive(frames.clone()));
        (Self { frames }, received)
    }
}

impl Buses for Simulated {
    fn set_access(&mut self, _: Bus, _: Access) -> Result<(), String> {
        Ok(())
    }

    fn send(&mut self, frame: Frame) -> Result<(), String> {
        self.frames
            .try_send(timed(frame, true))
            .map_err(|_| "the simulated bus is full".into())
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
async fn drive(frames: mpsc::Sender<TimedFrame>) {
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    for step in 0_u64.. {
        tick.tick().await;
        for frame in traffic(step) {
            if frames.send(timed(frame, false)).await.is_err() {
                return;
            }
        }
    }
}

fn traffic(step: u64) -> Vec<Frame> {
    let due = |every_ms: u64| step.is_multiple_of(every_ms / 10);
    let seconds = step as f64 / 100.0;
    let effort = 0.5 - 0.5 * (seconds * std::f64::consts::TAU / 40.0).cos();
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
        let [low, high] = ((effort * 1600.0) as u16).to_le_bytes();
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
        let pad = Announcement {
            module_type: 1,
            version: Version(0, 1, 0),
            access: Access::Modules,
            unsaved: false,
            faults: 0,
            counter: (step / 100) as u8,
        };
        add(Bus::Kcan, Node::new(1).announce_id().raw(), &pad.encode());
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
