//! The fake car: on a bench, in this app, and never with a real car.

use cancraft_core::fake_car::{Control, Controls, Dsc, Looks, Pace};
use cancraft_engine::StandIn;
use gpui_kit::{Modifiers, MouseButton};

use super::*;

impl<'a> App<'a> {
    fn open_bench(cx: &'a mut TestAppContext) -> Self {
        let mut app = Self::open_with(HubRole::Bench, Simulated::bench, cx);
        app.press("secondary-5");
        app.wait("the page", |app| app.shows("fake-car"));
        app
    }

    /// Lets the fake car speak for the real one on this bench.
    fn start_on_the_bench(&mut self) {
        self.allow_sending(Bus::Kcan, Access::Car);
        self.wait("nothing in the way", |app| app.shows("start-fake-car"));
        self.click("start-fake-car");
        self.wait("it to start", |app| app.shows("stop-fake-car"));
        assert!(self.speaks());
    }

    pub(super) fn use_practice_car(&mut self) {
        self.use_car_in_the_app("use-practice-car");
        self.wait("its controls", |app| app.shows("fake-car-bar"));
    }

    fn use_car_in_the_app(&mut self, button: &'static str) {
        self.run(Command::Disconnect);
        self.wait("the offer", |app| app.shows(button));
        self.click(button);
        self.wait("its traffic", |app| {
            app.looks().is_some() && app.engine.trace().borrow().rows.len() > 30
        });
    }

    /// Whether the engine says the fake car is the car here.
    fn speaks(&self) -> bool {
        self.engine.state().borrow().stand_in == StandIn::FakeCar
    }

    fn looks(&self) -> Option<Looks> {
        let car = self.shell.read_with(self.cx, |it, _| it.fake_car().clone());
        car.read_with(self.cx, |car, _| car.looks().cloned())
    }

    fn controls(&self) -> Controls {
        let car = self.shell.read_with(self.cx, |it, _| it.fake_car().clone());
        car.read_with(self.cx, |car, _| car.controls())
    }

    /// Presses a button for as long as a person does, and lets go somewhere else. That lets go of it
    /// too.
    fn press_and_let_go(&mut self, control: Control) {
        let at = self.middle_of(("work", control as usize));
        let none = Modifiers::default();
        self.cx.simulate_mouse_down(at, MouseButton::Left, none);
        self.let_things_settle();
        assert_eq!(self.controls().get(control), 1.);
        let away = at - gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(200.));
        self.cx.simulate_mouse_move(away, MouseButton::Left, none);
        self.cx.simulate_mouse_up(away, MouseButton::Left, none);
        self.let_things_settle();
        assert_eq!(self.controls().get(control), 0.);
    }

    fn wait_until_gone(&mut self) {
        let shown = |app: &mut Self| {
            app.looks().is_some() || app.shows("pretending") || app.shows("stop-fake-car")
        };
        self.wait("it to be gone", |app| !app.speaks() && !shown(app));
        // Nor does it come back.
        self.let_things_settle();
        assert!(!self.speaks() && !shown(self));
    }
}

#[gpui_kit::test]
fn it_is_worked_from_its_page_and_its_picture(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.use_car_in_the_app("use-fake-car");
    app.wait("its page", |app| app.shows("stop-fake-car"));
    assert!(!app.shows("fake-car-bar"), "the same controls twice");

    app.press_and_let_go(Control::FrontFogs);
    app.wait("the lamps", |app| app.looks().unwrap().front_fogs);

    // The first part of the first picture that can be clicked.
    let before = app.controls();
    app.click(("side", 0_usize));
    app.wait("what was clicked", |app| app.controls() != before);

    app.click("jump-100");
    app.wait("the jump", |app| app.looks().unwrap().kph == 100.);
    assert_eq!(app.controls().pace, Pace::Jump(100.));

    app.click("stop-fake-car");
    app.wait_until_gone();
    assert!(app.shows("fake-car"), "the page needs no hub");
    assert!(app.shows("start-fake-car"));
}

#[gpui_kit::test]
fn a_practice_car_needs_no_hub_and_comes_with_controls(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    assert!(!app.shows("fake-car-bar"), "controls with no car to work");
    app.use_practice_car();
    for page in ["secondary-1", "secondary-2", "secondary-3", "secondary-4"] {
        app.press(page);
        app.wait("the controls", |app| app.shows("fake-car-bar"));
    }
    app.press("secondary-5");
    app.wait("what it hides", |app| app.shows("show-answers"));
    app.click("show-answers");
    app.wait("the answers", |app| app.shows("practice-answers"));
    app.press("escape");
    app.run(Command::Disconnect);
    app.wait_until_gone();
}

#[gpui_kit::test]
fn a_button_is_held_for_as_long_as_the_mouse_is(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.use_practice_car();
    app.press_and_let_go(Control::Lock);
}

#[gpui_kit::test]
fn on_a_bench_it_needs_access_and_does_what_the_modules_ask(cx: &mut TestAppContext) {
    let mut app = App::open_bench(cx);
    app.wait("why it cannot start", |app| app.shows("fake-car-obstacle"));
    assert!(!app.shows("start-fake-car"));
    app.start_on_the_bench();

    app.click("jump-100");
    app.wait("the engine's car to do it", |app| {
        app.looks().is_some_and(|looks| looks.kph == 100.)
    });
    // What the button pad sends to turn DSC off.
    let frame = Frame {
        bus: Bus::Kcan,
        id: CanId::new(0x398),
        data: "CFE7".parse().unwrap(),
    };
    let frames = vec![frame];
    app.run(Command::Send { frames });
    app.wait("the car to react", |app| {
        app.looks().unwrap().dsc() == Dsc::Off
    });
}

#[gpui_kit::test]
fn on_a_bench_it_goes_on_without_its_page_and_stops_from_any(cx: &mut TestAppContext) {
    let mut app = App::open_bench(cx);
    app.start_on_the_bench();
    for page in ["secondary-1", "secondary-2", "secondary-3", "secondary-4"] {
        app.press(page);
        app.wait("the page to draw", |app| !app.shows("fake-car"));
        assert!(app.shows("pretending"), "no notice after {page}");
        assert!(app.speaks());
    }
    app.press("secondary-5");
    app.wait("its own page", |app| app.shows("stop-fake-car"));
    assert!(!app.shows("pretending"), "two buttons that do the same");
    app.press("secondary-1");
    app.wait("another page", |app| app.shows("pretending"));
    app.click("stop-pretending");
    app.wait_until_gone();
    // K-CAN is left as it was.
    assert!(app.shows("sending-warning"));
}

#[gpui_kit::test]
fn on_a_bench_it_never_outlasts_its_access(cx: &mut TestAppContext) {
    let mut app = App::open_bench(cx);
    app.start_on_the_bench();
    app.click("stop-sending");
    app.wait_until_gone();
    app.allow_sending(Bus::Kcan, Access::Car);
    app.wait_until_gone();

    app.start_on_the_bench();
    let (other, _folder) = app.another_laptop();
    for access in [Access::Listen, Access::Car] {
        let bus = Bus::Kcan;
        let taken = other.run(Command::SetAccess { bus, access });
        app.runtime.block_on(taken).unwrap();
    }
    app.wait_until_gone();
    app.wait("the reason", |app| app.shows("fake-car-obstacle"));
}

#[gpui_kit::test]
fn there_is_no_fake_car_where_there_is_a_real_one(cx: &mut TestAppContext) {
    let mut app = App::open_on(HubRole::Car, cx);
    assert!(!app.shows("Fake car"));
    app.press("secondary-5");
    app.let_things_settle();
    assert!(!app.shows("fake-car"));
    app.press("secondary-3");
    app.wait("the saved one", |app| app.shows("show-drive"));
    assert!(!app.shows("play-drive") && !app.shows("plays-on"));
}

#[gpui_kit::test]
fn having_a_fake_car_leaves_the_real_one_first(cx: &mut TestAppContext) {
    let role = |app: &App| match &app.engine.state().borrow().connection {
        Connection::Connected { hub, .. } => Some(hub.role),
        _ => None,
    };
    let mut app = App::open_on(HubRole::Car, cx);
    // Connecting here is what remembers its address.
    let connect = |app: &mut App| {
        app.click("change-hub");
        app.wait("the address", |app| app.shows("connect"));
        app.click("connect");
        app.wait("the real one", |app| role(app) == Some(HubRole::Car));
        app.wait("the dialog to go", |app| !app.shows("connect"));
    };
    connect(&mut app);

    app.click("change-hub");
    app.wait("the offer", |app| app.shows("use-fake-car"));
    app.click("use-fake-car");
    app.wait("the fake car's page", |app| app.shows("stop-fake-car"));
    assert_eq!(role(&app), Some(HubRole::Simulated));

    // The way back is the address of the hub that was left, not of the fake car's own.
    connect(&mut app);
}

#[gpui_kit::test]
fn a_recording_is_played_and_stopped_from_any_page(cx: &mut TestAppContext) {
    let mut app = App::open_bench(cx);
    app.press("secondary-3");
    app.wait("where it would be played", |app| app.shows("plays-on"));
    let playing = |app: &App| app.engine.state().borrow().playing().cloned();
    app.click("play-drive");
    app.let_things_settle();
    assert_eq!(playing(&app), None, "played without access");

    app.press("secondary-5");
    app.start_on_the_bench();
    app.press("secondary-3");
    app.click("play-drive");
    app.wait("its own button", |app| app.shows("stop-drive"));
    assert!(!app.shows("playing"), "two buttons that do the same");
    // Only one thing is the car at a time.
    app.wait_until_gone();
    app.wait("it to get somewhere", |app| {
        playing(app).is_some_and(|it| it.position_us > 0)
    });
    app.press("secondary-5");
    app.wait("the notice", |app| app.shows("playing"));
    app.click("stop-playing");
    app.wait("it to stop", |app| {
        playing(app).is_none() && !app.shows("playing")
    });

    app.press("secondary-3");
    app.click("play-drive");
    app.wait("its own button", |app| app.shows("stop-drive"));
    app.click("stop-drive");
    app.wait("it to stop", |app| app.shows("play-drive"));
    assert_eq!(playing(&app), None);
}
