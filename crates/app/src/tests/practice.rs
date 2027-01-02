//! Learning on a pretend car, with nothing plugged in.

use cancraft_core::fake_car::Control;
use gpui_kit::{Modifiers, MouseButton};

use super::*;

impl App<'_> {
    pub(super) fn use_practice_car(&mut self) {
        self.run(Command::Disconnect);
        self.wait("the offer", |app| app.shows("use-practice-car"));
        self.click("use-practice-car");
        self.wait("its controls", |app| app.shows("practice"));
        self.wait("its traffic", |app| {
            app.engine.trace().borrow().rows.len() > 100
        });
    }
}

#[gpui_kit::test]
fn a_practice_car_needs_no_hub_and_comes_with_controls(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    assert!(!app.shows("practice"), "controls with no car to work");
    app.use_practice_car();
    for page in ["secondary-1", "secondary-2", "secondary-3", "secondary-4"] {
        app.press(page);
        app.wait("the controls", |app| app.shows("practice"));
    }
    app.run(Command::Disconnect);
    app.wait("the controls to go", |app| !app.shows("practice"));
}

#[gpui_kit::test]
fn a_button_is_held_for_as_long_as_the_mouse_is(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.use_practice_car();
    let position = |app: &App| {
        let practice = app
            .shell
            .read_with(app.cx, |shell, _| shell.practice().clone());
        practice.read_with(app.cx, |practice, _| {
            practice.controls().unwrap().get(Control::Lock)
        })
    };
    let at = app.middle_of(("practice-button", Control::Lock as usize));
    let none = Modifiers::default();
    app.cx.simulate_mouse_down(at, MouseButton::Left, none);
    app.let_things_settle();
    assert_eq!(position(&app), 1.);
    // Letting go anywhere else lets go of it too.
    let away = at - gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(200.));
    app.cx.simulate_mouse_move(away, MouseButton::Left, none);
    app.cx.simulate_mouse_up(away, MouseButton::Left, none);
    app.let_things_settle();
    assert_eq!(position(&app), 0.);
}
