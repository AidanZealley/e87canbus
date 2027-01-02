//! Pretending to be the car, for modules on a desk with no car to listen to.
//!
//! [`Bench`] belongs to the app and not to its page, so it carries on while another page is open
//! and every page can say so. It keeps only what the person asked for. What the modules are hearing
//! now is the engine's to say, and once the engine has ended it, it stays ended.

mod page;

use std::time::Duration;

use cancraft_core::can::{Access, Bus, CanId, Frame, Payload};
use cancraft_core::hub::{HubRole, RepeatingFrame};
use cancraft_core::pretend::{self, Dsc};
use cancraft_engine::{Command, CommandError, Connection, Engine, Investigation, StandIn, State};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::{App, AsyncWindowContext, Context, Entity, Task, WeakEntity, Window};

use crate::live::{Live, sentence};
pub use page::BenchPage;

/// How often the speed moves while it is on its way, and by how much at most. Together they are
/// 20 km/h each second, which a car can do and the steering module believes.
const STEP: Duration = Duration::from_millis(50);
const STEP_KPH: f64 = 1.;

/// Turning over and standing still.
const IDLE_RPM: f64 = 800.;

pub struct Bench {
    live: Entity<Live>,
    pretending: Option<Pretending>,
}

/// Lasts as long as the pretence does.
struct Pretending {
    asked: Asked,
    _driving: Task<()>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Asked {
    pub speed: Speed,
    pub rpm: f64,
    pub dsc: Dsc,
}

/// In km/h.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Speed {
    /// No faster than a car could.
    Toward(f64),
    /// In one message, which no car could do.
    Jump(f64),
}

impl Speed {
    pub fn target(self) -> f64 {
        match self {
            Self::Toward(kph) | Self::Jump(kph) => kph,
        }
    }

    fn after(self, now: f64) -> f64 {
        match self {
            Self::Toward(kph) => now + (kph - now).clamp(-STEP_KPH, STEP_KPH),
            Self::Jump(kph) => kph,
        }
    }
}

impl Default for Asked {
    fn default() -> Self {
        Self {
            speed: Speed::Toward(0.),
            rpm: IDLE_RPM,
            dsc: Dsc::On,
        }
    }
}

impl Asked {
    /// Only on K-CAN, where our modules listen.
    fn frames(&self, kph: f64) -> Vec<RepeatingFrame> {
        let repeating = |(id, every_ms), data: Payload| RepeatingFrame {
            frame: Frame {
                bus: Bus::Kcan,
                id,
                data,
            },
            every_ms,
        };
        let [speed, engine, dsc] = MESSAGES;
        // Nothing here needs the counters to move.
        vec![
            repeating(speed, pretend::road_speed(kph, 0)),
            repeating(engine, pretend::engine_speed(self.rpm, 0)),
            repeating(dsc, pretend::dsc_status(self.dsc)),
        ]
    }
}

/// Everything that is sent, and how many milliseconds apart.
const MESSAGES: [(CanId, u32); 3] = [
    (pretend::ROAD_SPEED, pretend::ROAD_SPEED_EVERY_MS),
    (pretend::ENGINE_SPEED, pretend::ENGINE_SPEED_EVERY_MS),
    (pretend::DSC_STATUS, pretend::DSC_STATUS_EVERY_MS),
];

/// Why nobody can pretend to be the car now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Obstacle {
    /// The hub is in a car, or invents one.
    NotABench,
    /// K-CAN does not allow the car's own messages.
    NoAccess,
    /// Another laptop on the same hub is the one that may send.
    HeldByAnother,
    /// A recording is speaking for the car.
    Playing,
    AgentRepeats(CanId),
}

/// Whether the hub is one that modules are tried on, away from a car.
pub fn is_bench(state: &State) -> bool {
    matches!(
        &state.connection,
        Connection::Connected { hub, .. } if hub.role == HubRole::Bench
    )
}

fn obstacle(state: &State) -> Option<Obstacle> {
    if !is_bench(state) {
        return Some(Obstacle::NotABench);
    }
    if state.stand_in != StandIn::Nobody {
        return Some(Obstacle::Playing);
    }
    if state.access(Bus::Kcan) < Access::Car {
        return Some(Obstacle::NoAccess);
    }
    if !state.may_send(Bus::Kcan, pretend::ROAD_SPEED) {
        return Some(Obstacle::HeldByAnother);
    }
    let agents = state.investigation.iter().flat_map(Investigation::repeats);
    let mut ids = agents.map(|it| (it.frame.bus, it.frame.id));
    let same = ids.find(|it| MESSAGES.iter().any(|(id, _)| *it == (Bus::Kcan, *id)));
    same.map(|(_, id)| Obstacle::AgentRepeats(id))
}

/// The speed the modules are hearing. `None` while nobody is pretending.
fn kph(state: &State) -> Option<f64> {
    let speed = (Bus::Kcan, pretend::ROAD_SPEED);
    let mut frames = state.repeating.iter().map(|it| it.frame);
    let frame = frames.find(|it| (it.bus, it.id) == speed)?;
    pretend::kph(&frame.data)
}

impl Bench {
    pub fn new(live: Entity<Live>) -> Self {
        Self {
            live,
            pretending: None,
        }
    }

    /// What the person wants the modules to hear. `None` while nobody is pretending.
    pub fn asked(&self) -> Option<Asked> {
        self.pretending.as_ref().map(|it| it.asked)
    }

    /// The speed they are hearing now.
    pub fn kph(&self, cx: &App) -> Option<f64> {
        kph(self.live.read(cx).state())
    }

    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let engine = self.live.read(cx).engine().clone();
        if self.pretending.is_some() || obstacle(&engine.state().borrow()).is_some() {
            return;
        }
        let _driving = cx.spawn_in(window, async move |this, cx| {
            let ended = drive(&this, &engine, cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = ended {
                    window.push_notification(Notification::error(sentence(&error)), cx);
                }
                this.stop(cx);
            });
        });
        self.pretending = Some(Pretending {
            asked: Asked::default(),
            _driving,
        });
        cx.notify();
    }

    /// Does nothing unless someone is pretending.
    pub fn change(&mut self, change: impl FnOnce(&mut Asked), cx: &mut Context<Self>) {
        if let Some(pretending) = &mut self.pretending {
            change(&mut pretending.asked);
            cx.notify();
        }
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.pretending.take().is_none() {
            return;
        }
        // On this thread like everything that `drive` asks for, so nothing it asked comes after.
        let engine = self.live.read(cx).engine().clone();
        let frames = Vec::new();
        cx.spawn(async move |_, _| {
            // Fails only without a hub, and then nothing is repeating.
            let _ = engine.run(Command::SetRepeating { frames }).await;
        })
        .detach();
        cx.notify();
    }
}

/// Brings what is being repeated to what was asked for, one believable step at a time. Returns once
/// the engine has ended it, such as because access went or a recording started.
async fn drive(
    bench: &WeakEntity<Bench>,
    engine: &Engine,
    cx: &mut AsyncWindowContext,
) -> Result<(), CommandError> {
    let mut next = 0.;
    loop {
        let Ok(Some(asked)) = bench.read_with(cx, |it, _| it.asked()) else {
            return Ok(());
        };
        let frames = asked.frames(next);
        let differs = engine.state().borrow().repeating != frames;
        if differs {
            engine.run(Command::SetRepeating { frames }).await?;
        }
        cx.background_executor().timer(STEP).await;
        let Some(now) = kph(&engine.state().borrow()) else {
            return Ok(());
        };
        let Ok(Some(asked)) = bench.read_with(cx, |it, _| it.asked()) else {
            return Ok(());
        };
        next = asked.speed.after(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_jump_changes_faster_than_a_car_could() {
        assert_eq!(Speed::Toward(80.).after(0.), 1.);
        assert_eq!(Speed::Toward(0.).after(80.), 79.);
        assert_eq!(Speed::Toward(80.).after(79.5), 80.);
        assert_eq!(Speed::Toward(80.).after(80.), 80.);
        assert_eq!(Speed::Jump(0.).after(80.), 0.);
    }
}
