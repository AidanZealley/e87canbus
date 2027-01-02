//! Boards on USB ports that are not there, as the engine would show them.

use std::collections::{BTreeMap, VecDeque};

use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::module::{Announcement, Version};
use cancraft_engine::{Module, ModuleStatus, State};
use gpui_kit::{ScrollDelta, point, px};

use super::*;

const PORT: &str = "/dev/cu.usbmodem101";

fn steering() -> ModuleStatus {
    ModuleStatus::Online {
        announcement: Announcement {
            module_type: 2,
            version: Version(0, 1, 0),
            access: Access::Listen,
            unsaved: false,
            revision: 0,
            faults: 0,
            counter: 1,
        },
    }
}

impl App<'_> {
    /// Ends the hub's reports, so nothing but this test changes what is shown.
    fn without_hub(&mut self) {
        self.run(Command::Disconnect);
        self.wait("the hub to go", |app| app.buses().is_empty());
    }

    fn plug_in(&mut self, status: ModuleStatus, log: &[String]) {
        let module = Module {
            status,
            settings: BTreeMap::new(),
            saved: BTreeMap::new(),
            saved_access: None,
            readings: BTreeMap::new(),
            log: log.iter().cloned().collect::<VecDeque<_>>(),
        };
        let mut state: State = self.engine.state().borrow().as_ref().clone();
        state
            .modules
            .insert(ModuleAddress::Usb(PORT.into()), module);
        self.live
            .update(self.cx, |live, cx| live.pretend(state, cx));
    }

    fn open_board(&mut self) {
        let id = format!("module-usb:{PORT}");
        self.wait("the board in the sidebar", |app| app.shows(id.clone()));
        self.click(id);
        self.wait("its firmware", |app| app.shows("firmware"));
    }

    fn build(&self, module: &str) {
        let folder = self.folder.path().join("firmware/.pio/build").join(module);
        fs::create_dir_all(&folder).unwrap();
        // Where ESP-IDF puts a program's description: its mark, version and name.
        let mut program = [0; 288];
        program[32..36].copy_from_slice(&0xABCD_5432_u32.to_le_bytes());
        program[48..53].copy_from_slice(b"0.1.0");
        program[80..80 + module.len()].copy_from_slice(module.as_bytes());
        for part in ["bootloader.bin", "partitions.bin", "firmware.bin"] {
            fs::write(folder.join(part), program).unwrap();
        }
    }
}

#[gpui_kit::test]
fn a_blank_board_is_only_installed_on_once_confirmed(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.without_hub();
    app.plug_in(ModuleStatus::Silent, &[]);
    app.open_board();
    // Nobody knows what belongs on it, so nothing is offered until someone says.
    assert!(!app.shows("install") && !app.shows("not-built"));
    app.click("choose-firmware");
    app.press("down");
    app.press("enter");
    app.wait("how to build it", |app| app.shows("not-built"));
    app.click("copy-build");
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied.unwrap(), "pio run -d firmware -e button-pad");

    // Someone runs that in a terminal.
    app.build("button-pad");
    app.wait("the build to be noticed", |app| app.shows("install"));
    app.click("install");
    app.wait("the question", |app| app.shows("install-question"));
    // Cancel has the keyboard.
    app.press("enter");
    app.wait("it to close", |app| !app.shows("install-question"));
    assert!(!app.shows("install-failed"));

    app.click("install");
    app.wait("the question again", |app| app.shows("install-question"));
    app.press("tab");
    app.press("enter");
    // There is no such port, so the engine says so.
    app.wait("how it went", |app| app.shows("install-failed"));
}

#[gpui_kit::test]
fn a_board_unplugged_during_the_question_is_not_installed_on(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.without_hub();
    app.build("steering");
    app.plug_in(steering(), &[]);
    app.open_board();
    app.wait("its own firmware to be offered", |app| app.shows("install"));
    app.click("install");
    app.wait("the question", |app| app.shows("install-question"));
    assert!(
        !app.shows(("install-warning", 0usize)),
        "nothing to warn of"
    );
    let state = app.engine.state().borrow().as_ref().clone();
    app.live.update(app.cx, |live, cx| live.pretend(state, cx));
    app.wait("the question to go", |app| !app.shows("install-question"));
    app.press("enter");
    app.wait("a moment", |_| true);
    assert!(!app.shows("install-failed"));
}

#[gpui_kit::test]
fn a_board_that_is_something_else_is_warned_about(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.without_hub();
    app.build("button-pad");
    app.plug_in(steering(), &[]);
    app.open_board();
    app.click("choose-firmware");
    // The menu opens on what the board runs, and the button pad is above it.
    app.press("up");
    app.press("enter");
    app.wait("the button pad to be offered", |app| app.shows("install"));
    app.click("install");
    app.wait("a warning", |app| app.shows(("install-warning", 0usize)));
}

#[gpui_kit::test]
fn the_log_follows_unless_someone_scrolled_up(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.without_hub();
    let lines = |count: usize| {
        (0..count)
            .map(|it| format!("line {it}"))
            .collect::<Vec<_>>()
    };
    app.plug_in(steering(), &lines(60));
    app.open_board();
    let last = |app: &mut App, number: usize| app.shows(("log-line", number));
    app.wait("the newest line", |app| last(app, 59));
    app.plug_in(steering(), &lines(80));
    app.wait("the newer one", |app| last(app, 79));

    app.cx.update(|window, cx| {
        let up = ScrollDelta::Pixels(point(px(0.), px(400.)));
        window.scroll("log-lines", up, cx);
    });
    app.wait("it to scroll", |app| !last(app, 79));
    app.plug_in(steering(), &lines(100));
    app.wait("a moment", |_| true);
    app.wait("another", |_| true);
    assert!(!last(&mut app, 99), "taken away from what was being read");
}

#[gpui_kit::test]
fn firmware_is_not_offered_over_kcan(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.build("button-pad");
    app.wait("the button pad", |app| {
        !app.engine.state().borrow().modules.is_empty()
    });
    app.click("module-can:1");
    app.wait("its page", |app| app.shows("firmware"));
    assert!(!app.shows("install") && !app.shows("choose-firmware"));
}
