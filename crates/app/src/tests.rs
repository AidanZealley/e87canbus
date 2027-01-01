//! The whole app in a headless window, connected to a simulated hub over real TCP.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use e87_core::can::{Access, Bus};
use e87_core::catalogue::{Messages, Units};
use e87_core::hub::HubRole;
use e87_engine::{Command, Connection, Engine, Modules, Project, State};
use e87_hub::server::{Identity, serve};
use e87_hub::simulated::Simulated;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::runtime::Runtime;

use crate::live::{self, Live};
use crate::preferences::Preferences;
use crate::shell::Shell;
use crate::startup::Startup;

/// Nothing connected, nothing known.
pub fn state() -> State {
    State {
        connection: Connection::Disconnected,
        refusal: None,
        usb: false,
        modules: Modules::default(),
        messages: Messages::default(),
        units: Units::default(),
        actions: Vec::new(),
        definitions: Vec::new(),
        session: None,
        sessions: Vec::new(),
        highlights: BTreeSet::new(),
    }
}

/// A copy of the repository's data files, so tests can write to it and run side by side.
fn project_folder() -> TempDir {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let copy = TempDir::new().unwrap();
    for folder in ["car", "modules"] {
        fs::create_dir(copy.path().join(folder)).unwrap();
        for entry in fs::read_dir(repository.join(folder)).unwrap() {
            let file = entry.unwrap();
            fs::copy(file.path(), copy.path().join(folder).join(file.file_name())).unwrap();
        }
    }
    copy
}

struct App<'a> {
    cx: &'a mut VisualTestContext,
    live: Entity<Live>,
    engine: Engine,
    runtime: Runtime,
    _folder: TempDir,
}

impl<'a> App<'a> {
    /// Opens the window on a hub that is already connected and busy.
    fn open(cx: &'a mut TestAppContext) -> Self {
        // The engine and hub run on real threads, in real time.
        cx.executor().allow_parking();
        let runtime = Runtime::new().unwrap();
        let folder = project_folder();
        let (engine, address) = runtime.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap().to_string();
            let (buses, received) = Simulated::start();
            let identity = Identity {
                name: "test hub".into(),
                role: HubRole::Simulated,
            };
            tokio::spawn(serve(listener, identity, buses, received));
            (
                Engine::start(Project::open(folder.path()).unwrap()),
                address,
            )
        });
        cx.update(crate::init);
        let live = cx.update(|cx| Live::start(engine.clone(), cx));
        let (_, cx) = cx.add_window_view(|window, cx| {
            let shell = cx.new(|cx| Shell::new(live.clone(), Preferences::default(), window, cx));
            Root::new(shell, window, cx)
        });
        let mut app = Self {
            cx,
            live,
            engine,
            runtime,
            _folder: folder,
        };
        app.run(Command::Connect { address });
        app.wait("the hub to connect", |app| !app.buses().is_empty());
        app
    }

    fn run(&self, command: Command) {
        self.runtime.block_on(self.engine.run(command)).unwrap();
    }

    fn buses(&self) -> Vec<(Bus, Access)> {
        self.live.read_with(self.cx, |live, _| {
            let buses = live::buses(live.state()).iter();
            buses.map(|status| (status.bus, status.access)).collect()
        })
    }

    fn wait(&mut self, what: &str, done: impl Fn(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| window.render_frame(cx));
            if done(self) {
                return;
            }
            assert!(Instant::now() < deadline, "gave up waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn shows(&mut self, id: &'static str) -> bool {
        self.cx
            .update(|window, _| window.try_find(id).is_some_and(|it| it.visible()))
    }

    fn click(&mut self, id: &'static str) {
        self.cx.update(|window, cx| window.click(id, cx));
    }

    fn press(&mut self, keys: &str) {
        self.cx.update(|window, cx| window.press(keys, cx));
    }

    fn allow_sending(&mut self, bus: Bus, access: Access) {
        self.run(Command::SetAccess { bus, access });
        self.wait("the sending warning", |app| app.shows("sending-warning"));
    }

    fn wait_until_silent(&mut self) {
        self.wait("every bus to only listen", |app| {
            app.buses()
                .iter()
                .all(|(_, access)| *access == Access::Listen)
                && !app.shows("sending-warning")
        });
    }
}

#[gpui_kit::test]
fn every_page_warns_while_anything_may_be_sent(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    assert!(!app.shows("sending-warning"));
    // The lowest level above listening is enough.
    app.allow_sending(Bus::Kcan, Access::Modules);
    for page in ["secondary-1", "secondary-2"] {
        app.press(page);
        app.wait("the page to draw", |_| true);
        assert!(app.shows("sending-warning"), "no warning after {page}");
    }
}

#[gpui_kit::test]
fn one_click_returns_every_bus_to_listening(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.allow_sending(Bus::Kcan, Access::Car);
    app.allow_sending(Bus::Ptcan, Access::Modules);
    app.wait("both buses", |app| {
        app.buses()
            .iter()
            .filter(|(_, access)| *access > Access::Listen)
            .count()
            == 2
    });
    app.click("stop-sending");
    app.wait_until_silent();
}

#[gpui_kit::test]
fn sending_can_be_stopped_from_the_keyboard(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.allow_sending(Bus::Kcan, Access::Car);
    app.press("secondary-2");
    // Even while typing in a search box.
    app.press("secondary-f");
    app.press("secondary-.");
    app.wait_until_silent();
}

#[gpui_kit::test]
fn losing_the_hub_replaces_the_page_and_the_warning(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.allow_sending(Bus::Kcan, Access::Car);
    app.run(Command::Disconnect);
    app.wait("the offer to reconnect", |app| app.shows("connect-again"));
    assert!(!app.shows("sending-warning"));
    let connection = app
        .live
        .read_with(app.cx, |live, _| live.state().connection.clone());
    assert_eq!(connection, Connection::Disconnected);
}

#[gpui_kit::test]
fn a_folder_that_is_already_open_can_be_tried_again(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let runtime = Runtime::new().unwrap();
    let folder = project_folder();
    let other = Project::open(folder.path()).unwrap();
    cx.update(crate::init);
    let path = Some(folder.path().to_path_buf());
    // Nothing listens on port 1, so the app opens and keeps looking for its hub.
    let hub = Some("127.0.0.1:1".into());
    let (_, cx) = cx.add_window_view(|window, cx| {
        let handle = runtime.handle().clone();
        let preferences = Preferences::default();
        let startup = cx.new(|cx| Startup::new(handle, path, hub, preferences, window, cx));
        Root::new(startup, window, cx)
    });
    let mut stuck = || {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            let stuck = window.try_find("cannot-open").is_some();
            if stuck {
                window.click("open-again", cx);
            }
            stuck
        })
    };
    assert!(stuck());
    assert!(
        stuck(),
        "trying again while it is still open changed nothing"
    );
    drop(other);
    stuck();
    assert!(!stuck());
}
