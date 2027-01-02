//! Changing a simulated steering module's curves.

use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::module::{Node, Value};
use gpui_kit::{Modifiers, MouseButton, Pixels, Point, point, px};

use super::*;

const STEERING: ModuleAddress = ModuleAddress::Can(Node::new(2));
const CURVES: u16 = 0x0110;
/// 80 km/h, where the current is 386 mA between 423 and 317.
const AT_80: usize = 6;

impl App<'_> {
    /// Every current in the module's first curve, or a later one.
    fn currents(&self, curve: u16) -> Option<Vec<u16>> {
        let state = self.engine.state().borrow().clone();
        match state
            .modules
            .get(&STEERING)?
            .settings
            .get(&(CURVES + curve))?
        {
            Value::SteeringCurve(curve) => {
                Some(curve.points().iter().map(|it| it.milliamps).collect())
            }
            _ => None,
        }
    }

    fn current_at_80(&self) -> u16 {
        self.currents(0).unwrap()[AT_80]
    }

    fn open_steering(&mut self) {
        self.wait("the steering module", |app| {
            app.engine.state().borrow().modules.contains_key(&STEERING)
        });
        self.allow_sending(Bus::Kcan, Access::Modules);
        self.click("module-can:2");
        self.wait("its first curve", |app| app.shows("chart"));
        assert_eq!(self.current_at_80(), 386);
    }

    fn middle_of(&mut self, id: impl Into<ElementId>) -> Point<Pixels> {
        let id = id.into();
        self.cx
            .update(|window, _| window.find(id).bounds().center())
    }

    /// Long enough for anything sent by mistake to have arrived.
    fn settle(&mut self) {
        let until = Instant::now() + Duration::from_millis(150);
        self.wait("a moment", |_| Instant::now() > until);
    }
}

#[gpui_kit::test]
fn a_dragged_point_is_sent_once_where_it_is_let_go(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.open_steering();
    let from = app.middle_of(("point", AT_80));
    let (left, none) = (MouseButton::Left, Modifiers::default());
    let over = from - point(px(0.), px(300.));
    app.cx.simulate_mouse_down(from, left, none);
    app.cx
        .simulate_mouse_move(from + point(px(0.), px(8.)), left, none);
    app.cx.simulate_mouse_move(over, left, none);
    app.settle();
    assert_eq!(app.current_at_80(), 386, "sent while being dragged");
    // It went up with the pointer, as far as the point before it.
    let (here, before) = (
        app.middle_of(("point", AT_80)),
        app.middle_of(("point", AT_80 - 1)),
    );
    assert!((here.y - before.y).abs() < px(1.));
    app.cx.simulate_mouse_up(over, left, none);
    app.wait("the module to use it", |app| app.current_at_80() == 423);

    app.wait("it to be unsaved", |app| app.shows("revert-module"));
    assert!(app.shows("dashed"));
    app.click("revert-module");
    app.wait("the saved curve", |app| app.current_at_80() == 386);
    app.wait("the dashed line to go", |app| !app.shows("dashed"));
}

#[gpui_kit::test]
fn a_drag_that_is_given_up_on_sends_nothing(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.open_steering();
    let from = app.middle_of(("point", AT_80));
    let (left, none) = (MouseButton::Left, Modifiers::default());
    let over = from + point(px(0.), px(20.));
    app.cx.simulate_mouse_down(from, left, none);
    app.cx.simulate_mouse_move(over, left, none);
    app.press("escape");
    app.cx
        .simulate_mouse_move(over + point(px(0.), px(5.)), left, none);
    app.cx.simulate_mouse_up(over, left, none);
    app.settle();
    assert_eq!(app.current_at_80(), 386);
    assert_eq!(app.middle_of(("point", AT_80)), from);

    // Nor does choosing one.
    app.click(("point", AT_80));
    app.settle();
    assert!(!app.shows("save-module"));
}

#[gpui_kit::test]
fn the_keyboard_changes_a_point_too(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.open_steering();
    app.click("curve-2");
    app.click(("point", AT_80));
    app.press("down");
    app.press("down");
    app.settle();
    assert_eq!(app.currents(1).unwrap()[AT_80], 386, "sent before Enter");
    app.press("enter");
    app.wait("the second curve", |app| {
        app.currents(1).unwrap()[AT_80] == 380
    });
    // Going on to another point finishes with this one.
    app.press("up");
    app.press("right");
    app.wait("the point that was left", |app| {
        app.currents(1).unwrap()[AT_80] == 385
    });
    // So does saving.
    app.press("down");
    app.press("secondary-s");
    app.wait("the next point", |app| {
        app.currents(1).unwrap()[AT_80 + 1] == 315
    });
    app.wait("it to be saved", |app| !app.shows("save-module"));
    assert_eq!(app.current_at_80(), 386, "the first curve is another one");
}

#[gpui_kit::test]
fn a_curve_is_only_looked_at_while_nothing_may_be_sent(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.open_steering();
    let (bus, access) = (Bus::Kcan, Access::Listen);
    app.run(Command::SetAccess { bus, access });
    app.wait("the page to say so", |app| app.shows("only-listening"));
    app.click(("point", AT_80));
    app.press("down");
    app.press("enter");
    app.settle();
    app.allow_sending(Bus::Kcan, Access::Modules);
    app.settle();
    app.wait("its settings again", |app| app.currents(0).is_some());
    assert_eq!(app.current_at_80(), 386);
}
