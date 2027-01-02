//! The whole app in a headless window, connected to a simulated hub over real TCP.

mod curve;
mod fake_car;
mod functions;
mod investigations;
mod module;
mod profiles;
mod usb;
mod windows;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use cancraft_core::can::{Access, Bus, CanId, Frame};
use cancraft_core::catalogue::{ByteOrder, Confidence, Messages, Signal};
use cancraft_core::hub::{HubRole, ON_THE_CABLE};
use cancraft_engine::{Command, Connection, Engine, Project};
use cancraft_hub::buses::Received;
use cancraft_hub::server::{Identity, serve};
use cancraft_hub::simulated::Simulated;
use gpui_kit::component::{IndexPath, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, ElementId, Entity, Pixels, Point, TestAppContext, VisualTestContext, px, size,
};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::runtime::Runtime;

use crate::live::{self, Live};
use crate::preferences::Preferences;
use crate::shell::{Place, Shared, Shell};
use crate::startup::Startup;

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
    // Whatever pads are laid out like now, tests start with none.
    let _ = fs::remove_file(copy.path().join("car/profiles.toml"));
    save_a_recording(&copy.path().join("investigations/drive"));
    save_a_press(&copy.path().join("investigations/dtc"));
    fs::create_dir(copy.path().join("docs")).unwrap();
    fs::write(
        copy.path().join("docs/car.md"),
        "# The car\n\nIts battery is in the boot.\n",
    )
    .unwrap();
    copy
}

/// A message every 20 ms for five seconds.
fn save_a_recording(folder: &Path) {
    fs::create_dir_all(folder).unwrap();
    let about = "frames = 250\nlost = 0\n[info]\nname = \"drive\"\ntitle = \"Drive\"\n\
                 started_us = 1700000000000000\nended_us = 1700000005000000\n";
    fs::write(folder.join("investigation.toml"), about).unwrap();
    let times = (0..250).map(|n| (1_700_000_000 + n / 50, n % 50 * 20_000));
    let frames = times.map(|(s, us)| format!("({s}.{us:06}) kcan 5F0#01\n"));
    fs::write(folder.join("frames.log"), frames.collect::<String>()).unwrap();
}

/// The DTC button, held for a second and said to be what was looked for.
fn save_a_press(folder: &Path) {
    fs::create_dir_all(folder).unwrap();
    let about = r#"
frames = 50
lost = 0
[info]
name = "dtc"
title = "DTC button"
started_us = 1600000000000000
ended_us = 1600000005000000
[[entry]]
number = 1
at_us = 1600000002000000
by = "person"
type = "marker"
label = "Held"
lasted = { until = 1600000003000000 }
[[entry]]
number = 2
at_us = 1600000004000000
by = "agent"
type = "test"
expects = "change"
of = [1]
[[entry]]
number = 3
at_us = 1600000004500000
by = "agent"
type = "finding"
text = "Bit 0 is the DTC button"
ids = [["kcan", "0x316"]]
"#;
    fs::write(folder.join("investigation.toml"), about).unwrap();
    let frames = (0..50).map(|n| {
        let data = if (20..30).contains(&n) {
            "FDFF"
        } else {
            "FCFF"
        };
        let (s, us) = (1_600_000_000 + n / 10, n % 10 * 100_000);
        format!("({s}.{us:06}) kcan 316#{data}\n")
    });
    fs::write(folder.join("frames.log"), frames.collect::<String>()).unwrap();
}

struct App<'a> {
    cx: &'a mut VisualTestContext,
    live: Entity<Live>,
    shell: Entity<Shell>,
    engine: Engine,
    runtime: Runtime,
    folder: TempDir,
}

impl<'a> App<'a> {
    /// Opens the window on a hub that is already connected and busy.
    fn open(cx: &'a mut TestAppContext) -> Self {
        Self::open_on(HubRole::Simulated, cx)
    }

    fn open_on(role: HubRole, cx: &'a mut TestAppContext) -> Self {
        Self::open_with(role, Simulated::start, cx)
    }

    fn open_with(
        role: HubRole,
        simulated: fn() -> (Simulated, Received),
        cx: &'a mut TestAppContext,
    ) -> Self {
        // The engine and hub run on real threads, in real time.
        cx.executor().allow_parking();
        let runtime = Runtime::new().unwrap();
        let folder = project_folder();
        let (engine, address) = runtime.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap().to_string();
            let (buses, received) = simulated();
            let identity = Identity {
                name: "test hub".into(),
                role,
            };
            tokio::spawn(serve(listener, identity, buses, received));
            (
                Engine::start(Project::open(folder.path()).unwrap()),
                address,
            )
        });
        cx.update(crate::init);
        let live = cx.update(|cx| Live::start(engine.clone(), cx));
        let root = folder.path().to_path_buf();
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let preferences = Preferences::default();
            let handle = runtime.handle().clone();
            let shared = Shared::start(live.clone(), handle, root, preferences, cx);
            let shell = cx.new(|cx| Shell::new(shared, Place::Car, window, cx));
            made = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let mut app = Self {
            cx,
            live,
            shell: made.expect("the window was made"),
            engine,
            runtime,
            folder,
        };
        app.run(Command::Connect { address });
        app.wait("the hub to connect", |app| !app.buses().is_empty());
        app
    }

    /// Another laptop on the same hub, with its project's folder.
    fn another_laptop(&mut self) -> (Engine, TempDir) {
        let connection = self.engine.state().borrow().connection.clone();
        let Connection::Connected { address, .. } = connection else {
            panic!("not connected");
        };
        let folder = project_folder();
        let start = async { Engine::start(Project::open(folder.path()).unwrap()) };
        let other = self.runtime.block_on(start);
        let connect = other.run(Command::Connect { address });
        self.runtime.block_on(connect).unwrap();
        self.wait("the other laptop", |_| {
            let state = other.state().borrow().clone();
            matches!(state.connection, Connection::Connected { .. })
        });
        (other, folder)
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
            // Timers in the app follow a clock of their own.
            std::thread::sleep(Duration::from_millis(10));
            self.cx.executor().advance_clock(Duration::from_millis(10));
        }
    }

    /// Long enough for anything sent by mistake to have arrived.
    fn let_things_settle(&mut self) {
        let until = Instant::now() + Duration::from_millis(150);
        self.wait("a moment", |_| Instant::now() > until);
    }

    fn shows(&mut self, id: impl Into<ElementId>) -> bool {
        self.cx
            .update(|window, _| window.try_find(id).is_some_and(|it| it.visible()))
    }

    fn click(&mut self, id: impl Into<ElementId>) {
        self.cx.update(|window, cx| window.click(id, cx));
    }

    fn middle_of(&mut self, id: impl Into<ElementId>) -> Point<Pixels> {
        let id = id.into();
        self.cx
            .update(|window, _| window.find(id).bounds().center())
    }

    fn press(&mut self, keys: &str) {
        self.cx.update(|window, cx| window.press(keys, cx));
        // What has the keyboard only changes once the next frame is drawn.
        self.cx.update(|window, cx| window.render_frame(cx));
    }

    fn type_text(&mut self, text: &str) {
        self.cx.update(|window, cx| window.input(text, cx));
    }

    /// Opens the traffic page on the one id that matches.
    fn look_at(&mut self, id: &str) {
        self.press("secondary-2");
        self.press("secondary-f");
        self.press("secondary-a");
        self.type_text(id);
        self.wait("only that id to be listed", |app| {
            app.shows(("row", 0_usize)) && !app.shows(("row", 1_usize))
        });
        self.click(("row", 0_usize));
        self.wait("its detail", |app| app.shows("detail"));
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
    for page in ["secondary-1", "secondary-2", "secondary-3", "secondary-4"] {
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
    app.press("secondary-4");
    assert!(app.shows("docs"), "the docs need no hub");
}

#[gpui_kit::test]
fn with_no_hub_plugged_in_the_app_waits_for_one(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    let address = ON_THE_CABLE.into();
    app.run(Command::Connect { address });
    app.wait("the way to get help", |app| app.shows("not-found"));
    app.click("not-found");
    assert!(app.shows("docs"));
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

#[gpui_kit::test]
fn an_unknown_id_can_be_named_in_place(cx: &mut TestAppContext) {
    let mut app = App::open_on(HubRole::Car, cx);
    app.look_at("0CD");
    app.click("edit-message");
    app.wait("the editor", |app| app.shows("message-editor"));
    // The name has the keyboard. Its space must not pause the traffic page.
    app.type_text("Wheel");
    app.press("space");
    app.type_text("speeds");
    app.press("secondary-s");
    app.wait("the editor to close", |app| !app.shows("message-editor"));

    let state = app.engine.state().borrow().clone();
    let saved = state.messages.get(Bus::Fcan, CanId::new(0x0CD)).unwrap();
    assert_eq!(saved.name, "Wheel speeds");
    assert_eq!(saved.confidence, Confidence::Reported);
    let file = fs::read_to_string(app.folder.path().join("car/messages.toml")).unwrap();
    assert_eq!(Messages::parse(&file).unwrap(), state.messages);
}

#[gpui_kit::test]
fn a_found_value_is_saved_with_units_from_two_readings(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    let key = (Bus::Ptcan, CanId::new(0x0D7));
    let counter = Signal {
        name: String::new(),
        start: 0,
        length: 8,
        order: ByteOrder::Little,
        signed: false,
        scale: 1.,
        offset: 0.,
        unit: String::new(),
        values: Vec::new(),
    };
    let traffic = app
        .shell
        .read_with(app.cx, |shell, _| shell.traffic().clone());
    app.cx.simulate_resize(size(px(1200.), px(1600.)));
    app.press("secondary-2");
    traffic.update_in(app.cx, |traffic, window, cx| {
        traffic.save_value(key, &counter, window, cx);
        // Asking twice adds nothing.
        traffic.save_value(key, &counter, window, cx);
    });
    app.wait("the form", |app| app.shows("signal-0-read"));
    assert!(!app.shows("signal-1-read"));
    app.type_text("Wheel speeds");

    let now = |app: &App| {
        let trace = app.live.read_with(app.cx, |live, _| live.trace().clone());
        trace.read_with(app.cx, |trace, _| {
            trace.latest().rows[&key].latest.frame.data
        })
    };
    app.click("signal-0-real");
    app.type_text("10");
    app.click("signal-0-read");
    let first = now(&app);
    app.wait("it to move", |app| now(app) != first);
    app.click("signal-0-real");
    app.type_text("20");
    app.click("signal-0-read");
    app.click("save-message");
    app.wait("the name to be asked for", |app| {
        app.shows("message-editor")
    });
    app.click("signal-0-name");
    app.type_text("Counter");
    app.click("save-message");
    app.wait("the editor to close", |app| !app.shows("message-editor"));

    let state = app.engine.state().borrow().clone();
    let saved = state.messages.get(key.0, key.1).unwrap();
    assert_eq!(saved.confidence, Confidence::Likely);
    let [signal] = &saved.signals[..] else {
        panic!("{:?}", saved.signals);
    };
    assert_ne!((signal.scale, signal.offset), (1., 0.));
    let difference = 10. / signal.scale;
    assert!((difference - difference.round()).abs() < 0.1, "{signal:?}");
}

#[gpui_kit::test]
fn looking_at_another_id_keeps_an_unsaved_edit(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.look_at("0CD");
    app.click("edit-message");
    app.wait("the editor", |app| app.shows("message-editor"));
    app.type_text("Half a name");
    app.look_at("1D6");
    assert!(!app.shows("message-editor"));
    app.look_at("0CD");
    app.wait("the draft", |app| app.shows("message-editor"));
    app.click("save-message");
    app.wait("the editor to close", |app| !app.shows("message-editor"));
    let state = app.engine.state().borrow().clone();
    let saved = state.messages.get(Bus::Fcan, CanId::new(0x0CD));
    assert_eq!(saved.unwrap().name, "Half a name");
}

#[gpui_kit::test]
fn anything_can_be_searched_for_from_any_page(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.press("secondary-k");
    app.type_text("0x316");
    app.wait("the message", |app| app.shows(IndexPath::new(0)));
    app.press("enter");
    app.wait("the message in Traffic", |app| app.shows("detail"));
    assert!(!app.shows("search"));

    app.press("secondary-k");
    app.wait("the box to open empty", |app| {
        app.shows("search") && !app.shows(IndexPath::new(0))
    });
    app.type_text("battery");
    app.wait("the page", |app| app.shows(IndexPath::new(0)));
    app.press("secondary-enter");
    app.wait("the page in a tab of its own", |app| {
        app.shows("docs") && app.shows(("tab", 1_usize))
    });
    // The page has the keyboard, so its shortcuts work at once.
    app.press("secondary-f");
    app.wait("the box again", |app| app.shows("search"));
}

#[gpui_kit::test]
fn the_diagram_leads_to_what_a_unit_says(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    // What may be sent is in reach before anything is chosen.
    app.wait("the hub", |app| app.shows("access-kcan"));
    app.press("secondary-k");
    app.type_text("engine");
    app.press("enter");
    // The first is a message, so go to the unit from there.
    app.wait("the message", |app| app.shows("detail"));
    app.press("secondary-1");
    app.wait("the diagram", |app| app.shows("part-dme"));
    app.click("part-dme");
    app.wait("what it sends", |app| app.shows("sent-kcan-0x0AA"));
    assert!(!app.shows("access-kcan"));
    app.click("sent-kcan-0x0AA");
    app.wait("the message in Traffic", |app| app.shows("detail"));
}

#[gpui_kit::test]
fn a_unit_is_found_on_the_diagram(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.press("secondary-2");
    app.press("secondary-k");
    app.type_text("car access");
    app.wait("its messages and then the unit", |app| {
        app.shows(IndexPath::new(0).section(1))
    });
    app.click(IndexPath::new(0).section(1));
    app.wait("what it sends", |app| app.shows("sent-kcan-0x130"));
}

impl App<'_> {
    /// What happens when someone quits. `TestAppContext::quit` would also free `self.cx`, which is
    /// still in use here.
    fn quit(&self) {
        self.cx.cx.update(|cx| cx.shutdown());
    }
}

#[gpui_kit::test]
fn quitting_with_no_investigation_open_does_not_wait(cx: &mut TestAppContext) {
    let app = App::open(cx);
    app.cx.executor().set_block_on_ticks(100_000..=100_000);
    let asked = Instant::now();
    app.quit();
    assert!(asked.elapsed() < Duration::from_secs(1));
}

/// The end has to be on disk before the app goes, even while the disk is still busy with something
/// said earlier. A pipe stands in for the slow disk, as writing to one waits for a reader.
#[cfg(unix)]
#[gpui_kit::test]
fn quitting_waits_for_the_investigation_to_be_ended(cx: &mut TestAppContext) {
    let app = App::open(cx);
    app.run(Command::StartInvestigation {
        title: "Lights".into(),
        goal: String::new(),
    });
    let name = app.engine.state().borrow().investigations[0].name.clone();
    let folder = app.folder.path().join("investigations").join(name);
    let busy = folder.join("investigation.toml.new");
    let made = std::process::Command::new("mkfifo").arg(&busy).status();
    assert!(made.unwrap().success());
    let text = "Looked at the fuse box".into();
    let engine = app.engine.clone();
    let note = async move { engine.run(Command::Note { text }).await };
    let note = app.runtime.spawn(note);
    // Not tokio's clock, which may need the thread that is now waiting for the disk.
    std::thread::sleep(Duration::from_millis(50));
    assert!(!note.is_finished(), "the disk is not busy");
    let disk = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        fs::read(busy).unwrap()
    });
    // gpui's clock for tests also counts turns, and gives up at random.
    app.cx.executor().set_block_on_ticks(100_000..=100_000);
    // This test still holds the engine, as the process does when a Mac quits an app.
    let asked = Instant::now();
    app.quit();
    assert!(
        asked.elapsed() < Duration::from_secs(2),
        "waited on for no reason"
    );
    let about = fs::read_to_string(folder.join("investigation.toml"));
    disk.join().unwrap();
    let about: toml::Table = about.unwrap().parse().unwrap();
    assert!(about["info"].get("ended_us").is_some());
}
