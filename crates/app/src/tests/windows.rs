//! Tabs in windows of their own.

use gpui_kit::{Modifiers, MouseButton};

use super::*;

impl App<'_> {
    fn choose_from_the_menu_of(&mut self, id: impl Into<ElementId>, item: usize) {
        let at = self.middle_of(id);
        let none = Modifiers::default();
        self.cx.simulate_mouse_down(at, MouseButton::Right, none);
        self.cx.simulate_mouse_up(at, MouseButton::Right, none);
        self.wait("the menu", |_| true);
        for _ in 0..=item {
            self.press("down");
        }
        self.press("enter");
    }

    /// The newest window, once there are this many.
    fn newest_of(&mut self, count: usize) -> VisualTestContext {
        self.wait("the window", |app| app.cx.windows().len() == count);
        let newest = *self.cx.windows().last().unwrap();
        VisualTestContext::from_window(newest, self.cx)
    }

    fn shows_in(&mut self, window: &mut VisualTestContext, id: impl Into<ElementId>) -> bool {
        let id = id.into();
        self.cx.run_until_parked();
        window.update(|window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some_and(|it| it.visible())
        })
    }
}

#[gpui_kit::test]
fn a_tab_moves_to_its_own_window_and_comes_back_when_that_closes(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.choose_from_the_menu_of("Traffic", 0);
    app.wait("a second tab", |app| app.shows(("tab", 1_usize)));
    app.choose_from_the_menu_of(("tab", 1_usize), 0);
    let mut apart = app.newest_of(2);
    app.wait("the tab to go", |app| !app.shows(("tab", 1_usize)));
    assert!(app.shows_in(&mut apart, "pause"), "not the traffic page");

    close(&mut apart);
    app.wait("the tab to come back", |app| app.shows(("tab", 1_usize)));
    assert!(!app.shows("pause"), "it took the place of what was open");
    app.click(("tab", 1_usize));
    app.wait("the traffic page", |app| app.shows("pause"));
}

#[gpui_kit::test]
fn closing_the_last_tab_of_a_second_window_closes_it(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.choose_from_the_menu_of("Traffic", 1);
    let mut apart = app.newest_of(2);
    apart.update(|window, cx| window.press("secondary-w", cx));
    app.wait("the window to close", |app| app.cx.windows().len() == 1);
    assert!(app.shows(("tab", 1_usize)));
    // The last window keeps its last tab.
    app.press("secondary-w");
    app.press("secondary-w");
    app.wait("one tab", |app| !app.shows(("tab", 1_usize)));
    assert_eq!(app.cx.windows().len(), 1);
}

#[gpui_kit::test]
fn every_window_warns_while_anything_may_be_sent(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.choose_from_the_menu_of("Traffic", 1);
    let mut apart = app.newest_of(2);
    app.allow_sending(Bus::Kcan, Access::Modules);
    assert!(app.shows_in(&mut apart, "sending-warning"));
    apart.update(|window, cx| window.press("secondary-.", cx));
    app.wait_until_silent();
    assert!(!app.shows_in(&mut apart, "sending-warning"));
}

#[gpui_kit::test]
fn the_practice_controls_are_in_the_oldest_window(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.use_practice_car();
    app.choose_from_the_menu_of("Traffic", 1);
    let mut apart = app.newest_of(2);
    assert!(app.shows("fake-car-bar"));
    assert!(!app.shows_in(&mut apart, "fake-car-bar"));
    // And are not lost with it.
    let App {
        cx,
        shell,
        runtime: _runtime,
        ..
    } = app;
    drop(shell);
    close(cx);
    apart.run_until_parked();
    let shows = apart.update(|window, cx| {
        window.render_frame(cx);
        window.try_find("fake-car-bar").is_some()
    });
    assert!(shows);
}

/// As the button in its corner does.
fn close(window: &mut VisualTestContext) {
    assert!(window.simulate_close());
    window.update(|window, _| window.remove_window());
}
