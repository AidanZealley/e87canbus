//! Pretending to be the car, for simulated modules on a bench.

use cancraft_core::can::Frame;
use cancraft_core::hub::RepeatingFrame;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::module::{Node, Value};
use cancraft_core::pretend::{self, Dsc};
use cancraft_engine::ModuleRequest;

use super::*;

const STEERING: ModuleAddress = ModuleAddress::Can(Node::new(2));
const SPEED_READING: u16 = 0x0300;

impl<'a> App<'a> {
    fn open_bench(cx: &'a mut TestAppContext) -> Self {
        let mut app = Self::open_with(HubRole::Bench, Simulated::bench, cx);
        app.press("secondary-5");
        app.wait("the page", |app| app.shows("bench"));
        app
    }

    fn start_pretending(&mut self) {
        self.allow_sending(Bus::Kcan, Access::Car);
        self.wait("nothing in the way", |app| !app.shows("bench-obstacle"));
        self.click("start-bench");
        self.wait("it to start", |app| app.kph() == Some(0.));
        assert!(self.shows("pretending"));
    }

    fn repeating(&self, id: CanId) -> Option<Frame> {
        let state = self.engine.state().borrow().clone();
        let mut frames = state.repeating.iter().map(|it| it.frame);
        frames.find(|it| it.id == id)
    }

    fn kph(&self) -> Option<f64> {
        pretend::kph(&self.repeating(pretend::ROAD_SPEED)?.data)
    }

    /// Asks for a speed by clicking this far along the slider, from 0 to 1.
    fn ask_for_speed(&mut self, share: f32) {
        let bounds = self
            .cx
            .update(|window, _| window.find("bench-speed").bounds());
        let x = bounds.left() + bounds.size.width * share;
        let at = gpui_kit::point(x, bounds.top() + gpui_kit::px(12.));
        self.cx.simulate_click(at, gpui_kit::Modifiers::default());
    }

    fn wait_until_over(&mut self) {
        self.wait("it to be over", |app| {
            app.kph().is_none() && !app.shows("pretending")
        });
        // Nor does it come back.
        self.let_things_settle();
        assert_eq!(self.kph(), None);
        assert!(!self.shows("pretending"));
    }
}

#[gpui_kit::test]
fn modules_hear_a_speed_that_changes_as_a_car_could(cx: &mut TestAppContext) {
    let mut app = App::open_bench(cx);
    app.wait("why it cannot start", |app| app.shows("bench-obstacle"));
    app.click("start-bench");
    app.let_things_settle();
    assert_eq!(app.kph(), None, "started without access");

    app.start_pretending();
    let started = Instant::now();
    app.ask_for_speed(0.1);
    let mut before = 0.;
    while before < 25. {
        app.wait("a faster speed", |app| app.kph().unwrap() != before);
        let now = app.kph().unwrap();
        assert!(now - before <= 3., "from {before} to {now}");
        before = now;
    }
    let took = started.elapsed().as_secs_f32();
    assert!(took > 1.2, "a car cannot do this in {took} s");
    app.wait("it to arrive", |app| !app.shows("going-to"));
    assert_eq!(app.kph(), Some(25.));

    // Heard with the next message, which is up to 20 ms away.
    app.wait("the module to hear it", |app| {
        let request = ModuleRequest::ReadReadings;
        let address = STEERING;
        app.run(Command::Module { address, request });
        let state = app.engine.state().borrow().clone();
        state.modules[&STEERING].readings[&SPEED_READING] == Value::Number(25.)
    });

    app.click("jump-100");
    app.wait("the jump", |app| app.kph() != Some(25.));
    assert_eq!(app.kph(), Some(100.));
}

#[gpui_kit::test]
fn pretending_goes_on_without_its_page_and_stops_from_any(cx: &mut TestAppContext) {
    let mut app = App::open_bench(cx);
    app.start_pretending();
    app.click("Off");
    let off = pretend::dsc_status(Dsc::Off);
    app.wait("DSC to be off", |app| {
        app.repeating(pretend::DSC_STATUS).unwrap().data == off
    });
    for page in ["secondary-1", "secondary-2", "secondary-3", "secondary-4"] {
        app.press(page);
        app.wait("the page to draw", |app| !app.shows("bench"));
        assert!(app.shows("pretending"), "no notice after {page}");
        assert_eq!(app.kph(), Some(0.));
    }
    app.click("stop-pretending");
    app.wait_until_over();
    // K-CAN is left as it was.
    assert!(app.shows("sending-warning"));
}

#[gpui_kit::test]
fn pretending_never_outlasts_its_access(cx: &mut TestAppContext) {
    let mut app = App::open_bench(cx);
    app.start_pretending();
    app.click("stop-sending");
    app.wait_until_over();
    app.allow_sending(Bus::Kcan, Access::Car);
    app.wait_until_over();

    app.start_pretending();
    let (other, _folder) = app.another_laptop();
    for access in [Access::Listen, Access::Car] {
        let bus = Bus::Kcan;
        let taken = other.run(Command::SetAccess { bus, access });
        app.runtime.block_on(taken).unwrap();
    }
    app.wait_until_over();
    app.wait("the reason", |app| app.shows("bench-obstacle"));
}

/// A message every 20 ms for five seconds.
fn save_a_recording(app: &App) {
    let folder = app.folder.path().join("investigations/drive");
    fs::create_dir_all(&folder).unwrap();
    let about =
        "frames = 0\nlost = 0\n[info]\nname = \"drive\"\ntitle = \"Drive\"\nstarted_us = 0\n";
    fs::write(folder.join("investigation.toml"), about).unwrap();
    let times = (0..250).map(|n| (1_700_000_000 + n / 50, n % 50 * 20_000));
    let frames = times.map(|(s, us)| format!("({s}.{us:06}) kcan 5F0#01\n"));
    fs::write(folder.join("frames.log"), frames.collect::<String>()).unwrap();
}

#[gpui_kit::test]
fn only_one_thing_is_the_car_at_a_time(cx: &mut TestAppContext) {
    let mut app = App::open_bench(cx);
    save_a_recording(&app);
    app.start_pretending();
    let investigation = "drive".into();
    app.run(Command::Play { investigation });
    app.wait_until_over();
    assert!(app.shows("bench-obstacle"));
    app.click("start-bench");
    app.let_things_settle();
    assert_eq!(app.kph(), None, "started over a recording");
    app.run(Command::StopPlaying);
    app.wait_until_over();
    app.wait("the way to be clear", |app| !app.shows("bench-obstacle"));

    let frame = Frame {
        bus: Bus::Kcan,
        id: pretend::DSC_STATUS,
        data: pretend::dsc_status(Dsc::On),
    };
    let (title, goal) = ("Lights".into(), String::new());
    app.run(Command::StartInvestigation { title, goal });
    let frames = vec![frame];
    app.run(Command::Approve { frames });
    let every_ms = 200;
    let frames = vec![RepeatingFrame { frame, every_ms }];
    let repeat = Command::SetRepeating { frames };
    let agent = app.engine.for_agent();
    app.runtime.block_on(agent.run(repeat.clone())).unwrap();
    app.wait("the reason", |app| app.shows("bench-obstacle"));
    app.click("start-bench");
    app.let_things_settle();
    assert_eq!(app.kph(), None, "started over an agent");

    let frames = Vec::new();
    let ended = agent.run(Command::SetRepeating { frames });
    app.runtime.block_on(ended).unwrap();
    app.start_pretending();
    assert!(app.runtime.block_on(agent.run(repeat)).is_err());
}

#[gpui_kit::test]
fn there_is_nothing_to_pretend_where_there_is_a_car(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    assert!(!app.shows("Bench"));
    app.press("secondary-5");
    app.let_things_settle();
    assert!(!app.shows("bench"));
}
