//! The fake car, and the person driving it.
//!
//! [`FakeCar`] belongs to the app and not to its page, so the car carries on while another page is
//! open and every window shows the same one. It alone writes where the controls are. What the car
//! makes of them is the car's own, wherever it runs: in this app behind a hub of its own, or in the
//! engine when it speaks for the car on a bench.

mod bar;
mod deck;
mod drawing;
mod page;

use std::net::{Ipv4Addr, TcpListener};
use std::time::Duration;

use cancraft_core::can::{Access, Bus};
use cancraft_core::fake_car::{Answer, Control, Controls, Looks, Pace};
use cancraft_core::hub::HubRole;
use cancraft_engine::{Command, CommandError, Connection, Engine, StandIn, State};
use cancraft_hub::server::{Identity, serve};
use cancraft_hub::simulated::{Cockpit, Simulated};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::notification::Notification;
use gpui_kit::{App, AppContext as _, AsyncApp, Context, Entity, Task, WeakEntity, Window};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::live::{Live, sentence};
pub use bar::Bar;
pub use page::FakeCarPage;

/// How often what the car looks like is drawn.
const FRAME: Duration = Duration::from_millis(33);

pub struct FakeCar {
    live: Entity<Live>,
    /// A car in this app and its hub run here, on threads of their own.
    runtime: Handle,
    running: Option<Running>,
}

/// Lasts as long as the car does.
struct Running {
    home: Home,
    /// Written here, and read by the car.
    controls: watch::Sender<Controls>,
    /// As last drawn.
    looks: Looks,
    /// Ends with the car, and then clears this away.
    _following: Task<()>,
}

/// Where the car is.
enum Home {
    /// In the engine, speaking for the car on the bench that is connected. Its controls are sent
    /// there by this.
    Bench { _sending: Task<()> },
    /// In this app. The car is gone when this is dropped.
    App {
        /// For a practice car, which hides its ids.
        answers: Option<Vec<Answer>>,
        _hub: JoinSet<()>,
    },
}

/// Which car to have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// One that speaks for the car on the bench that is connected.
    Bench,
    /// One in this app, with our modules in it.
    App,
    /// One in this app with its ids hidden, somewhere new each time.
    Practice,
}

/// What can be done about a fake car now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// It can speak for the car on this bench.
    Bench,
    /// The same, once no bus is silent.
    NeedsAccess,
    /// Another laptop on the same hub is the one that may send.
    HeldByAnother,
    /// There is no real hub to disturb, so one can run in this app.
    App,
    /// The hub is in the real car.
    Never,
}

pub fn offer(state: &State) -> Offer {
    let Connection::Connected { hub, .. } = &state.connection else {
        return Offer::App;
    };
    match hub.role {
        HubRole::Car => Offer::Never,
        HubRole::Simulated | HubRole::Practice => Offer::App,
        HubRole::Bench if state.plays_on().contains(&Bus::Kcan) => Offer::Bench,
        HubRole::Bench if state.access(Bus::Kcan) == Access::Car => Offer::HeldByAnother,
        HubRole::Bench => Offer::NeedsAccess,
    }
}

impl FakeCar {
    pub fn new(live: Entity<Live>, runtime: Handle) -> Self {
        Self {
            live,
            runtime,
            running: None,
        }
    }

    /// What can be seen of it. `None` while there is no car.
    pub fn looks(&self) -> Option<&Looks> {
        self.running.as_ref().map(|it| &it.looks)
    }

    /// Where the person has them, or where they would start.
    pub fn controls(&self) -> Controls {
        let running = self.running.as_ref();
        running.map_or_else(Controls::default, |it| *it.controls.borrow())
    }

    /// Whether it has a hub of its own, whose address is different each time.
    pub fn is_in_this_app(&self) -> bool {
        self.running.is_some() && !self.is_on_bench()
    }

    pub fn is_on_bench(&self) -> bool {
        let running = self.running.as_ref();
        running.is_some_and(|it| matches!(it.home, Home::Bench { .. }))
    }

    /// Where a practice car hides its controls. `None` for any other, as its ids are the usual ones.
    pub fn answers(&self) -> Option<&[Answer]> {
        match &self.running.as_ref()?.home {
            Home::App { answers, .. } => answers.as_deref(),
            Home::Bench { .. } => None,
        }
    }

    /// Replaces the car that there is, if any. One in this app has a hub of its own, so the app leaves
    /// the one it was connected to and nothing reaches that.
    pub fn start(&mut self, sort: Sort, window: &mut Window, cx: &mut Context<Self>) {
        let engine = self.live.read(cx).engine().clone();
        let practice = sort == Sort::Practice;
        cx.spawn_in(window, async move |this, cx| {
            let started = match sort {
                Sort::Bench => on_bench(this.clone(), engine, cx).await,
                Sort::App | Sort::Practice => in_app(this.clone(), engine, practice, cx).await,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                match started {
                    Ok(running) => this.running = Some(running),
                    Err(error) => {
                        window.push_notification(Notification::error(sentence(&error)), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(running) = self.running.take() else {
            return;
        };
        let command = match running.home {
            Home::Bench { .. } => Command::StopPlaying,
            Home::App { .. } => Command::Disconnect,
        };
        self.live
            .update(cx, |live, cx| live.attempt(command, window, cx));
        cx.notify();
    }

    /// Does nothing without a car.
    pub fn work(&mut self, control: Control, position: f32, cx: &mut Context<Self>) {
        self.change(cx, |controls| {
            controls.set(control, position);
            if matches!(control, Control::Accelerator | Control::Brake) {
                controls.pace = Pace::Pedals;
            }
        });
    }

    pub fn drive(&mut self, pace: Pace, cx: &mut Context<Self>) {
        self.change(cx, |controls| controls.pace = pace);
    }

    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Controls)) {
        if let Some(running) = &self.running {
            running.controls.send_modify(change);
            cx.notify();
        }
    }
}

async fn on_bench(
    this: WeakEntity<FakeCar>,
    engine: Engine,
    cx: &mut AsyncApp,
) -> Result<Running, CommandError> {
    let parked = Controls::default();
    engine
        .run(Command::StartFakeCar { controls: parked })
        .await?;
    let (controls, mut worked) = watch::channel(parked);
    let sending = cx.background_spawn({
        let engine = engine.clone();
        // One at a time, so the car gets them in order and never an old one last.
        async move {
            while worked.changed().await.is_ok() {
                let controls = *worked.borrow_and_update();
                let sent = engine.run(Command::WorkFakeCar { controls }).await;
                if sent.is_err() {
                    return;
                }
            }
        }
    });
    let looks = engine.looks().expect("the app starts the engine itself");
    let here = |state: &State| state.stand_in == StandIn::FakeCar;
    let _following = cx.spawn(async move |cx| {
        follow(this, looks, Clone::clone, &engine, here, cx).await;
    });
    Ok(Running {
        home: Home::Bench { _sending: sending },
        controls,
        looks: Looks::default(),
        _following,
    })
}

async fn in_app(
    this: WeakEntity<FakeCar>,
    engine: Engine,
    practice: bool,
    cx: &mut AsyncApp,
) -> Result<Running, CommandError> {
    let failed = |error: std::io::Error| CommandError::Failed(error.to_string());
    let runtime = this.read_with(cx, |this, _| this.runtime.clone());
    let runtime = runtime.map_err(|_| CommandError::Stopped)?;
    let (cockpit, hub, address) = host(&runtime, practice).map_err(failed)?;
    let Cockpit {
        controls,
        looks,
        answers,
    } = cockpit;
    let connect = Command::Connect {
        address: address.clone(),
    };
    engine.run(connect).await?;
    let first = looks.borrow().clone();
    let here = {
        let mine = address.clone();
        move |state: &State| {
            matches!(&state.connection,
                Connection::Connecting { address, .. } | Connection::Connected { address, .. }
                    if *address == mine)
        }
    };
    let _following = cx.spawn(async move |cx| {
        let seen = |looks: &Looks| Some(looks.clone());
        follow(this, looks, seen, &engine, here, cx).await;
    });
    Ok(Running {
        home: Home::App {
            answers: practice.then_some(answers),
            _hub: hub,
        },
        controls,
        looks: first,
        _following,
    })
}

/// A car behind a hub that only this computer can reach. The engine connects to it like any other.
fn host(runtime: &Handle, practice: bool) -> std::io::Result<(Cockpit, JoinSet<()>, String)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?.to_string();
    let _inside = runtime.enter();
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let (cockpit, buses, received) = match practice {
        true => Simulated::practice(fastrand::u64(..)),
        false => Simulated::driven(),
    };
    let (name, role) = match practice {
        true => ("Practice car", HubRole::Practice),
        false => ("Fake car", HubRole::Simulated),
    };
    let identity = Identity {
        name: name.into(),
        role,
    };
    let mut hub = JoinSet::new();
    hub.spawn(async move {
        if let Err(error) = serve(listener, identity, buses, received).await {
            eprintln!("the fake car stopped: {error}");
        }
    });
    Ok((cockpit, hub, address))
}

/// Shows what the car looks like until it is not here any more, whoever ended it.
async fn follow<T>(
    this: WeakEntity<FakeCar>,
    mut looks: watch::Receiver<T>,
    seen: impl Fn(&T) -> Option<Looks>,
    engine: &Engine,
    is_here: impl Fn(&State) -> bool,
    cx: &mut AsyncApp,
) {
    let mut state = engine.state();
    while is_here(&state.borrow_and_update()) {
        if let Some(latest) = seen(&looks.borrow_and_update()) {
            let shown = this.update(cx, |this, cx| {
                if let Some(running) = &mut this.running {
                    running.looks = latest;
                    cx.notify();
                }
            });
            if shown.is_err() {
                return;
            }
        }
        cx.background_executor().timer(FRAME).await;
        let more = tokio::select! {
            more = looks.changed() => more,
            more = state.changed() => more,
        };
        if more.is_err() {
            break;
        }
    }
    let _ = this.update(cx, |this, cx| {
        this.running = None;
        cx.notify();
    });
}

/// How to get to a fake car from wherever there is no car.
pub fn buttons(start: impl Fn(Sort, &mut Window, &mut App) + Clone + 'static) -> [Button; 2] {
    let practice = start.clone();
    [
        Button::new("use-fake-car")
            .label("Use the fake car")
            .tooltip("A pretend E90 to drive, with simulated modules")
            .on_click(move |_, window, cx| start(Sort::App, window, cx)),
        Button::new("use-practice-car")
            .label("Practise finding messages")
            .tooltip("The same car with its controls hidden somewhere new")
            .on_click(move |_, window, cx| practice(Sort::Practice, window, cx)),
    ]
}
