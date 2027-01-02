//! A hub with a full car's worth of invented traffic: 300 ids and 9,000 frames a second.
//!
//! Use it to check the app stays smooth:
//!
//! ```sh
//! cargo run -p cancraft-app --example busy-hub
//! cargo run -p cancraft-app
//! ```

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cancraft_core::can::{Access, Bus, CanId, Frame, TimedFrame};
use cancraft_core::hub::{DEFAULT_PORT, HubRole, Link};
use cancraft_hub::buses::{Buses, Health};
use cancraft_hub::server::{Identity, serve};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::interval;

const IDS: u64 = 300;
const PER_TICK: u64 = 90;
const TICK: Duration = Duration::from_millis(10);

struct Busy;

impl Buses for Busy {
    fn set_access(&mut self, _: Bus, _: Access) -> Result<(), String> {
        Ok(())
    }

    fn send(&mut self, _: Frame) -> Result<(), String> {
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

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let address = std::env::args().nth(1);
    let address = address.unwrap_or_else(|| format!("127.0.0.1:{DEFAULT_PORT}"));
    let (frames, received) = mpsc::channel(4096);
    tokio::spawn(async move {
        let mut tick = interval(TICK);
        for count in (0_u64..).step_by(PER_TICK as usize) {
            tick.tick().await;
            for step in count..count + PER_TICK {
                if frames.send(frame(step)).await.is_err() {
                    return;
                }
            }
        }
    });
    let identity = Identity {
        name: "busy".into(),
        role: HubRole::Simulated,
    };
    serve(TcpListener::bind(address).await?, identity, Busy, received).await
}

/// Each id gets a counter, a slow ramp and a byte that flips now and then.
fn frame(step: u64) -> TimedFrame {
    let (index, turn) = (step % IDS, step / IDS);
    let bus = Bus::ALL[(index % 3) as usize];
    let id = CanId::new(0x080 + index as u16 * 5);
    let flips = (turn / (20 + index)) as u8;
    let data = [
        turn as u8,
        (turn / 30) as u8,
        0,
        flips,
        0xFF,
        index as u8,
        0,
        0,
    ];
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    TimedFrame {
        at_us: now.as_micros() as u64,
        frame: Frame {
            bus,
            id,
            data: data.into(),
        },
        sent: false,
    }
}
