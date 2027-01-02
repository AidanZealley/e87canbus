//! Changing a simulated module's settings, and everything that must not be sent.

use e87_core::module::uds::ModuleAddress;
use e87_core::module::{Node, Value};
use e87_engine::{Module, ModuleRequest};
use gpui_kit::{Modifiers, MouseButton, Pixels, Point, point};

use super::*;

const PAD: ModuleAddress = ModuleAddress::Can(Node::new(1));
const STEERING: ModuleAddress = ModuleAddress::Can(Node::new(2));
const BRIGHTNESS: u16 = 0x0100;
const BUTTONS: u16 = 0x0200;

impl App<'_> {
    fn module(&self, address: &ModuleAddress) -> Option<Module> {
        self.engine.state().borrow().modules.get(address).cloned()
    }

    fn brightness(&self) -> Option<f64> {
        match self.module(&PAD)?.settings.get(&BRIGHTNESS)? {
            Value::Number(number) => Some(*number),
            _ => None,
        }
    }

    fn pad_is_unsaved(&self) -> bool {
        self.module(&PAD)
            .and_then(|it| it.announcement().copied())
            .is_some_and(|it| it.unsaved)
    }

    /// Opens the button pad's page with its settings there to change.
    fn open_pad(&mut self) {
        self.wait("the button pad", |app| app.module(&PAD).is_some());
        self.allow_sending(Bus::Kcan, Access::Modules);
        self.click("module-can:1");
        self.wait("its settings", |app| app.shows("slider-256"));
        assert_eq!(self.brightness(), Some(64.));
    }

    fn type_brightness(&mut self, text: &str) {
        self.click("control-256");
        self.press("secondary-a");
        self.type_text(text);
    }

    /// Long enough for anything sent by mistake to have arrived.
    fn let_things_settle(&mut self) {
        let until = Instant::now() + Duration::from_millis(150);
        self.wait("a moment", |_| Instant::now() > until);
    }

    /// A place this far along the slider, from 0 to 1.
    fn on_slider(&mut self, share: f32) -> Point<Pixels> {
        let bounds = self
            .cx
            .update(|window, _| window.find("slider-256").bounds());
        point(bounds.left() + bounds.size.width * share, bounds.center().y)
    }
}

#[gpui_kit::test]
fn a_typed_value_is_sent_once_it_is_finished(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.open_pad();
    app.type_brightness("90");
    app.let_things_settle();
    assert_eq!(app.brightness(), Some(64.), "sent while still being typed");
    app.press("enter");
    app.wait("the module to use it", |app| app.brightness() == Some(90.));
    app.wait("the mark in the sidebar", |app| app.shows("unsaved-can:1"));

    // A half-typed value that is given up on.
    app.type_brightness("1");
    app.press("escape");
    app.let_things_settle();
    assert_eq!(app.brightness(), Some(90.));

    app.click("revert-module");
    app.wait("the saved value", |app| app.brightness() == Some(64.));
    app.wait("the mark to go", |app| !app.shows("unsaved-can:1"));
}

#[gpui_kit::test]
fn a_value_that_makes_no_sense_is_never_sent(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.open_pad();
    for text in ["300", "-1", "bright", ""] {
        app.type_brightness(text);
        app.press("enter");
        app.wait("why not", |app| app.shows("refused-256"));
        app.let_things_settle();
        assert_eq!(app.brightness(), Some(64.), "after {text:?}");
        assert!(!app.pad_is_unsaved());
    }
}

#[gpui_kit::test]
fn saving_includes_the_value_being_typed(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.open_pad();
    app.type_brightness("100");
    app.press("secondary-s");
    app.wait("it to be tried", |app| app.brightness() == Some(100.));
    // The module only says whether that is unsaved a moment later.
    app.let_things_settle();
    assert!(!app.pad_is_unsaved());
    let (address, request) = (PAD, ModuleRequest::Restart);
    app.run(Command::Module { address, request });
    assert_eq!(app.brightness(), Some(100.));

    // Something is wrong with what they wanted saved, so nothing is.
    app.type_brightness("90");
    app.press("enter");
    app.wait("the value", |app| app.brightness() == Some(90.));
    app.type_brightness("900");
    app.press("secondary-s");
    app.let_things_settle();
    assert!(app.pad_is_unsaved());
}

#[gpui_kit::test]
fn a_slider_sends_only_where_it_is_let_go(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.open_pad();
    let (from, over, to) = (app.on_slider(0.5), app.on_slider(0.9), app.on_slider(0.25));
    let (left, none) = (MouseButton::Left, Modifiers::default());
    app.cx.simulate_mouse_down(from, left, none);
    app.cx.simulate_mouse_move(over, left, none);
    app.let_things_settle();
    assert_eq!(app.brightness(), Some(64.), "sent while being dragged");
    app.cx.simulate_mouse_move(to, left, none);
    app.cx.simulate_mouse_up(to, left, none);
    app.wait("the module to use it", |app| app.brightness() == Some(32.));
}

#[gpui_kit::test]
fn nothing_is_sent_to_a_module_until_someone_allows_it(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.wait("the button pad", |app| app.module(&PAD).is_some());
    app.click("module-can:1");
    app.wait("the reason", |app| app.shows("only-listening"));
    app.let_things_settle();
    assert!(app.module(&PAD).unwrap().settings.is_empty());
    app.click("choose-access");
    app.wait("where it is chosen", |app| app.shows("access-kcan"));
    let access = app.buses().into_iter().map(|(_, access)| access);
    assert!(access.into_iter().all(|access| access == Access::Listen));

    // And a value being typed when it stops being allowed is not sent when it is allowed again.
    app.open_pad();
    app.type_brightness("90");
    app.press("secondary-.");
    app.wait_until_silent();
    app.wait("the last known values", |app| app.shows("only-listening"));
    app.allow_sending(Bus::Kcan, Access::Modules);
    app.press("enter");
    app.let_things_settle();
    assert!(!app.pad_is_unsaved());
}

#[gpui_kit::test]
fn a_module_that_goes_quiet_keeps_its_last_values_out_of_reach(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.open_pad();
    app.type_brightness("90");
    // Silent from now on, as if its power had gone.
    let (address, access) = (PAD, Access::Listen);
    let request = ModuleRequest::SetAccess { access };
    app.run(Command::Module { address, request });
    app.wait("the notice", |app| app.shows("gone-quiet"));
    assert!(app.shows("slider-256"), "the last values went too");
    app.press("enter");
    app.let_things_settle();
    assert!(!app.shows("refused-256"), "tried to send it");
}

#[gpui_kit::test]
fn a_button_is_pointed_at_something_and_lit(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.open_pad();
    let button = |app: &App, number: u16| match &app.module(&PAD).unwrap().settings
        [&(BUTTONS + number - 1)]
    {
        Value::Button(button) => button.clone(),
        other => panic!("{other:?}"),
    };
    app.click("button-1");
    app.press("right");
    app.press("down");
    app.click("button-action");
    // It opens on what the button does now, which is nothing.
    app.press("down");
    app.press("enter");
    app.wait("the button to do it", |app| button(app, 6).is_some());
    let first = app.engine.state().borrow().actions[0].clone();
    assert_eq!(button(&app, 6).unwrap().sequence, first.sequence);
    // It commands the car, which the pad may not.
    app.wait("the mark", |app| app.shows("held-back-6"));

    app.click("Blue");
    app.wait("the colour", |app| {
        button(app, 6).unwrap().colour == [0, 0, 255]
    });
    assert_eq!(button(&app, 6).unwrap().sequence, first.sequence);
    assert_eq!(button(&app, 1), None);
}

#[gpui_kit::test]
fn steering_says_when_the_car_will_feel_it(cx: &mut TestAppContext) {
    let mut app = App::open_on(HubRole::Car, cx);
    app.wait("the steering module", |app| app.module(&STEERING).is_some());
    app.allow_sending(Bus::Kcan, Access::Modules);
    app.press("secondary-k");
    app.type_text("servotronic");
    app.wait("the module", |app| app.shows(IndexPath::new(0)));
    app.press("enter");
    app.wait("the warning", |app| app.shows("steers-the-car"));
    app.click("module-can:1");
    app.wait("the button pad", |app| app.shows("slider-256"));
    assert!(!app.shows("steers-the-car"));
}

#[gpui_kit::test]
fn what_a_module_may_send_is_only_changed_once_confirmed(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.open_pad();
    let access = |app: &App| app.module(&PAD).unwrap().announcement().unwrap().access;
    app.click("module-access");
    app.press("down");
    app.press("enter");
    app.let_things_settle();
    assert_eq!(access(&app), Access::Modules);
    // Cancel has the keyboard.
    app.press("enter");
    app.let_things_settle();
    assert_eq!(access(&app), Access::Modules);
}
