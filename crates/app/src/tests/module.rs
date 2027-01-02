//! Changing a simulated module's settings, and everything that must not be sent.

use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::module::{Node, Value};
use cancraft_engine::{Module, ModuleRequest, State};
use gpui_kit::{Modifiers, MouseButton, Pixels, Point, point};

use super::*;

const PAD: ModuleAddress = ModuleAddress::Can(Node::new(1));
const STEERING: ModuleAddress = ModuleAddress::Can(Node::new(2));
const BRIGHTNESS: u16 = 0x0100;
const BUTTONS: u16 = 0x0200;

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => Some(*number),
        _ => None,
    }
}

impl App<'_> {
    fn module(&self, address: &ModuleAddress) -> Option<Module> {
        self.engine.state().borrow().modules.get(address).cloned()
    }

    fn brightness(&self) -> Option<f64> {
        number(self.module(&PAD)?.settings.get(&BRIGHTNESS)?)
    }

    fn saved_brightness(&self) -> Option<f64> {
        number(self.module(&PAD)?.saved.get(&BRIGHTNESS)?)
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
    app.wait("the saved value", |app| app.shows("saved-256"));

    // A half-typed value that is given up on.
    app.type_brightness("1");
    app.press("escape");
    app.let_things_settle();
    assert_eq!(app.brightness(), Some(90.));

    app.click("revert-module");
    app.wait("the saved value", |app| app.brightness() == Some(64.));
    app.wait("the mark to go", |app| !app.shows("unsaved-can:1"));
    app.wait("the saved value to go", |app| !app.shows("saved-256"));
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
    app.wait("it to be saved", |app| {
        app.saved_brightness() == Some(100.) && !app.pad_is_unsaved()
    });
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
    assert!(app.shows("unsaved-button-6") && !app.shows("unsaved-button-1"));
    assert!(app.shows("saved-button"));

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

impl App<'_> {
    /// Shows the button pad's page as if it had saved this access level, with nothing really there.
    /// Only a USB cable could bring the simulated one to some of them.
    fn pretend_saved_access(&mut self, saved_access: Option<Access>) {
        self.wait("the button pad", |app| app.module(&PAD).is_some());
        self.allow_sending(Bus::Kcan, Access::Modules);
        let (address, request) = (PAD, ModuleRequest::ReadSettings);
        self.run(Command::Module { address, request });
        let mut state: State = self.engine.state().borrow().as_ref().clone();
        self.run(Command::Disconnect);
        self.wait("the hub to go", |app| app.buses().is_empty());
        let pad = state.modules.get_mut(&PAD).unwrap();
        pad.saved_access = saved_access;
        if saved_access.is_none() {
            pad.settings.clear();
            pad.saved.clear();
        }
        self.live
            .update(self.cx, |live, cx| live.pretend(state, cx));
        self.wait("the pretend pad", |app| app.shows("module-can:1"));
        self.click("module-can:1");
        self.wait("its page", |app| app.shows("more-module"));
    }

    fn restart_from_the_menu(&mut self) {
        self.click("more-module");
        self.press("down");
        self.press("down");
        self.press("enter");
    }
}

#[gpui_kit::test]
fn going_back_to_a_saved_silence_is_warned_about(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.pretend_saved_access(Some(Access::Listen));
    assert!(app.shows("saved-access"));
    app.restart_from_the_menu();
    app.wait("the warning", |app| app.shows("may-go-silent"));
    // Cancel has the keyboard.
    app.press("enter");
    app.wait("it to close", |app| !app.shows("may-go-silent"));
}

#[gpui_kit::test]
fn going_back_to_a_level_that_can_be_reached_is_not(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.pretend_saved_access(Some(Access::Modules));
    assert!(!app.shows("saved-access"));
    app.restart_from_the_menu();
    app.let_things_settle();
    assert!(!app.shows("may-go-silent"));
}

#[gpui_kit::test]
fn settings_that_could_not_be_read_are_asked_for_again_by_hand(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.pretend_saved_access(None);
    // The pad is only pretend, so reading it fails.
    app.wait("the reason", |app| app.shows("not-read"));
    app.click("read-again");
    // Looked at before anything else runs, because the next answer may come at once.
    app.cx.update(|window, cx| window.render_frame(cx));
    assert!(!app.shows("read-again"));
    app.wait("the reason again", |app| app.shows("not-read"));
}

#[gpui_kit::test]
fn nothing_is_asked_while_another_laptop_has_kcan(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.wait("the button pad", |app| app.module(&PAD).is_some());
    let Connection::Connected { address, .. } = app.engine.state().borrow().connection.clone()
    else {
        panic!("not connected");
    };
    let folder = project_folder();
    let other = app
        .runtime
        .block_on(async { Engine::start(Project::open(folder.path()).unwrap()) });
    let run = |app: &App, command| app.runtime.block_on(other.run(command)).unwrap();
    run(&app, Command::Connect { address });
    app.wait("the other laptop", |_| {
        let state = other.state().borrow().clone();
        matches!(state.connection, Connection::Connected { .. })
    });
    let (bus, access) = (Bus::Kcan, Access::Modules);
    run(&app, Command::SetAccess { bus, access });
    app.wait("the sending warning", |app| app.shows("sending-warning"));

    app.click("module-can:1");
    app.wait("the reason", |app| app.shows("held-by-another"));
    app.let_things_settle();
    assert_eq!(app.engine.state().borrow().refusal, None);
    assert!(app.module(&PAD).unwrap().settings.is_empty());

    // It is read by itself once this laptop may.
    let access = Access::Listen;
    run(&app, Command::SetAccess { bus, access });
    app.wait_until_silent();
    app.allow_sending(Bus::Kcan, Access::Modules);
    app.wait("its settings", |app| app.shows("slider-256"));
}
