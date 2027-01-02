//! The app's window onto the engine.
//!
//! The engine owns everything shown here. [`Live`] and [`LiveTrace`] hold its latest snapshots so
//! that pages can observe them, and pass commands back. They are separate because the trace
//! changes thirty times a second and the rest only now and then.

use std::sync::Arc;
use std::time::{Duration, Instant};

use cancraft_core::can::{Access, Bus};
use cancraft_core::hub::{BusStatus, HubRole};
use cancraft_engine::{Command, CommandError, Connection, Done, Engine, State, Trace};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::{App, AppContext as _, Context, Entity, Task, Window};

/// Connection, modules and known messages.
pub struct Live {
    engine: Engine,
    state: Arc<State>,
    flow: [Flow; 3],
    trace: Entity<LiveTrace>,
}

/// The latest frame for every id.
pub struct LiveTrace {
    trace: Arc<Trace>,
    /// When `trace` arrived, by this computer's clock.
    arrived: Instant,
}

/// How busy one bus is, from the hub's own counters.
#[derive(Default)]
struct Flow {
    last: Option<(Instant, u64)>,
    per_second: f32,
}

/// The hub reports once a second. A count that has not moved for longer than this is a silent bus,
/// and not just one that has not been reported on again.
const SILENT: f32 = 1.5;

/// Long enough for every highlight to fade once traffic stops.
const SETTLING: Duration = Duration::from_secs(2);

/// Longer than a working disk needs, and not so long that quitting seems broken.
const ENDING: Duration = Duration::from_secs(5);

impl Live {
    pub fn start(engine: Engine, cx: &mut App) -> Entity<Self> {
        let (mut state, mut trace) = (engine.state(), engine.trace());
        // A Mac ends the process without dropping the engine, which would leave an open
        // investigation looking as if the app had crashed.
        let closing = engine.clone();
        cx.on_app_quit(move |cx| {
            // Waited for here, as gpui gives what this returns only 200 ms and then the process
            // ends. A busy disk can take longer. Fails when no investigation is open, which is just
            // as well.
            let end = closing.run(Command::EndInvestigation);
            let waited = cx.foreground_executor().block_with_timeout(ENDING, end);
            if waited.is_err() {
                eprintln!(
                    "quitting before the investigation could be ended, as the disk is too busy"
                );
            }
            async {}
        })
        .detach();
        let live_trace = cx.new(|cx| {
            let first = trace.borrow_and_update().clone();
            cx.spawn(async move |this, cx| {
                let mut arrived = Instant::now();
                loop {
                    // Time still moves for a moment after the last frame, so that what is shown
                    // settles instead of freezing mid-fade.
                    let settling = arrived.elapsed() < SETTLING;
                    let tick = cx.background_executor().timer(Duration::from_millis(100));
                    tokio::select! {
                        changed = trace.changed() => match changed {
                            Ok(()) => arrived = Instant::now(),
                            Err(_) => return,
                        },
                        () = tick, if settling => {}
                    }
                    let latest = trace.borrow_and_update().clone();
                    let updated = this.update(cx, |this: &mut LiveTrace, cx| {
                        (this.trace, this.arrived) = (latest, arrived);
                        cx.notify();
                    });
                    if updated.is_err() {
                        return;
                    }
                }
            })
            .detach();
            LiveTrace {
                trace: first,
                arrived: Instant::now(),
            }
        });
        cx.new(|cx| {
            let first = state.borrow_and_update().clone();
            cx.spawn(async move |this, cx| {
                while state.changed().await.is_ok() {
                    let latest = state.borrow_and_update().clone();
                    let updated = this.update(cx, |this: &mut Live, cx| {
                        this.show(latest, Instant::now());
                        cx.notify();
                    });
                    if updated.is_err() {
                        return;
                    }
                }
            })
            .detach();
            Live {
                engine,
                state: first,
                flow: Default::default(),
                trace: live_trace,
            }
        })
    }

    fn show(&mut self, state: Arc<State>, now: Instant) {
        for (bus, flow) in Bus::ALL.into_iter().zip(&mut self.flow) {
            match status(&state, bus) {
                Some(status) => flow.count(status.received + status.sent, now),
                None => *flow = Flow::default(),
            }
        }
        self.state = state;
    }

    /// Shows a state the engine did not report, such as a board on a USB port that is not there.
    /// Lasts until the engine has something to report.
    #[cfg(test)]
    pub fn pretend(&mut self, state: State, cx: &mut Context<Self>) {
        self.show(Arc::new(state), Instant::now());
        cx.notify();
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn state(&self) -> &Arc<State> {
        &self.state
    }

    pub fn trace(&self) -> &Entity<LiveTrace> {
        &self.trace
    }

    /// Frames a second, as last reported by the hub.
    pub fn rate(&self, bus: Bus) -> f32 {
        self.flow[bus as usize].per_second
    }

    pub fn run(&self, command: Command, cx: &App) -> Task<Result<Done, CommandError>> {
        let engine = self.engine.clone();
        cx.background_spawn(async move { engine.run(command).await })
    }

    /// Runs a command whose success will show in the state, and says so if it fails.
    pub fn attempt(&self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        let task = self.run(command, cx);
        cx.spawn_in(window, async move |_, cx| {
            if let Err(error) = task.await {
                let _ = cx.update(|window, cx| {
                    window.push_notification(Notification::error(sentence(&error)), cx);
                });
            }
        })
        .detach();
    }

    /// Asks for every bus to go back to being electrically silent.
    pub fn stop_sending(&self, window: &mut Window, cx: &mut Context<Self>) {
        let buses: Vec<Bus> = sending(&self.state).map(|status| status.bus).collect();
        for bus in buses {
            let access = Access::Listen;
            self.attempt(Command::SetAccess { bus, access }, window, cx);
        }
    }
}

impl LiveTrace {
    pub fn latest(&self) -> &Arc<Trace> {
        &self.trace
    }

    /// The present moment by the clock that stamps frames.
    pub fn now_us(&self) -> u64 {
        let newest = self.trace.rows.values().map(|row| row.latest.at_us).max();
        newest.unwrap_or_default() + self.arrived.elapsed().as_micros() as u64
    }
}

impl Flow {
    /// Called for every change of state, most of which are not about this bus. The hub reports on it
    /// once a second, and again whenever anything else about it changes.
    fn count(&mut self, total: u64, now: Instant) {
        let Some((at, before)) = self.last else {
            self.last = Some((now, total));
            return;
        };
        let seconds = (now - at).as_secs_f32();
        if seconds < 0.5 || (total == before && seconds < SILENT) {
            return;
        }
        self.per_second = total.saturating_sub(before) as f32 / seconds;
        self.last = Some((now, total));
    }
}

pub fn buses(state: &State) -> &[BusStatus] {
    match &state.connection {
        Connection::Connected { buses, .. } => buses,
        Connection::Disconnected | Connection::Connecting { .. } => &[],
    }
}

pub fn status(state: &State, bus: Bus) -> Option<&BusStatus> {
    buses(state).iter().find(|status| status.bus == bus)
}

/// Every bus that something may send on.
pub fn sending(state: &State) -> impl Iterator<Item = &BusStatus> {
    buses(state)
        .iter()
        .filter(|status| status.access > Access::Listen)
}

/// Whether the hub is one that modules are tried on, away from a car.
pub fn is_bench(state: &State) -> bool {
    matches!(
        &state.connection,
        Connection::Connected { hub, .. } if hub.role == HubRole::Bench
    )
}

/// Where a hub is.
pub fn role(role: HubRole) -> &'static str {
    match role {
        HubRole::Car => "In the car",
        HubRole::Bench => "Bench",
        HubRole::Simulated => "Simulated",
        HubRole::Practice => "Not a real car",
    }
}

/// The engine writes errors as fragments. On their own they read better as a sentence.
pub fn sentence(error: &impl ToString) -> String {
    let text = error.to_string();
    let mut letters = text.chars();
    let first = letters
        .next()
        .map(|letter| letter.to_uppercase().to_string());
    format!("{}{}.", first.unwrap_or_default(), letters.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flow_is_measured_between_the_hubs_regular_reports() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let mut flow = Flow::default();
        flow.count(1_000, start);
        assert_eq!(flow.per_second, 0.0);
        flow.count(1_100, after(1_000));
        assert_eq!(flow.per_second, 100.0);
        // A change of access reports early and must not look like a burst or a lull.
        flow.count(1_110, after(1_100));
        assert_eq!(flow.per_second, 100.0);
        flow.count(1_300, after(2_000));
        assert_eq!(flow.per_second, 200.0);
        // A module's readings change the state several times between reports.
        for ms in [2_250, 2_500, 2_750] {
            flow.count(1_300, after(ms));
        }
        assert_eq!(flow.per_second, 200.0);
        flow.count(1_500, after(3_000));
        assert_eq!(flow.per_second, 200.0);
        for ms in [4_000, 4_600] {
            flow.count(1_500, after(ms));
        }
        assert_eq!(flow.per_second, 0.0);
    }
}
