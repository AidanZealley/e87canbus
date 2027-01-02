use std::collections::BTreeSet;
use std::time::Duration;

use cancraft_core::can::{Bus, TimedFrame};
use cancraft_core::fake_car::{Car, Controls, Looks, STEP_MS};
use cancraft_core::hub::ToHub;
use tokio::sync::mpsc;
use tokio::time::{Interval, MissedTickBehavior, interval};

/// The fake car on a bench, for as long as this lasts. It says what its units would through the hub,
/// and hears what the modules there say.
pub struct FakeCar {
    pub buses: BTreeSet<Bus>,
    /// Where the person has them.
    pub controls: Controls,
    car: Car,
    tick: Interval,
    hub: mpsc::Sender<ToHub>,
}

impl FakeCar {
    pub fn start(controls: Controls, buses: BTreeSet<Bus>, hub: mpsc::Sender<ToHub>) -> Self {
        let mut tick = interval(Duration::from_millis(STEP_MS.into()));
        // After the computer has slept, the car must not say all that it missed.
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        Self {
            buses,
            controls,
            car: Car::new(),
            tick,
            hub,
        }
    }

    /// Waits for the next step and takes it. `None` once the hub has gone.
    pub async fn step(&mut self) -> Option<Looks> {
        self.tick.tick().await;
        // While the hub is not keeping up the car waits, rather than lose what it says.
        let hub = self.hub.reserve().await.ok()?;
        let mut frames = self.car.step(&self.controls);
        frames.retain(|frame| self.buses.contains(&frame.bus));
        if !frames.is_empty() {
            hub.send(ToHub::Play { frames });
        }
        Some(self.car.looks().clone())
    }

    /// Whoever sent it. The car reacts to nothing that it says itself.
    pub fn hear(&mut self, frames: &[TimedFrame]) {
        for heard in frames {
            self.car.hear(&heard.frame);
        }
    }
}
