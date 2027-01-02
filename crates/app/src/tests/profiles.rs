//! Laying out a pad's buttons with nothing plugged in.

use cancraft_core::action::Style;
use cancraft_core::profile::{Placed, Profiles};

use super::*;

impl App<'_> {
    /// As the page has them, which is a moment after the engine.
    fn profiles(&self) -> Profiles {
        let live = &self.live;
        live.read_with(self.cx, |live, _| live.state().profiles.clone())
    }

    fn placed(&self, name: &str, number: u16) -> Option<Placed> {
        self.profiles().get(name)?.button(number).cloned()
    }

    fn is_listed(&self, names: &[&str]) -> bool {
        let profiles = self.profiles().profiles;
        profiles
            .iter()
            .map(|it| it.name.as_str())
            .eq(names.iter().copied())
    }

    /// Types into the box that `open` shows.
    fn name_profile(&mut self, open: impl FnOnce(&mut Self), name: &str) {
        // One that is closing is still drawn.
        self.wait("any other box to go", |app| {
            app.cx
                .update(|window, _| window.try_find("name-profile").is_none())
        });
        open(self);
        self.wait("the name to be asked", |app| app.shows("name-profile"));
        self.type_name(name);
    }

    fn type_name(&mut self, name: &str) {
        self.press("secondary-a");
        self.type_text(name);
        self.press("enter");
    }

    fn make_profile(&mut self, button: &'static str, name: &str) {
        self.name_profile(|app| app.click(button), name);
    }
}

#[gpui_kit::test]
fn a_profile_is_made_with_nothing_plugged_in(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.run(Command::Disconnect);
    app.press("secondary-6");
    app.make_profile("first-profile", "Track day");
    app.wait("the pad", |app| app.shows("pad"));

    app.click("button-1");
    app.press("right");
    app.press("down");
    app.click("function-dsc-off");
    app.wait("the button to do it", |app| {
        app.placed("Track day", 6).is_some()
    });
    app.wait("where it came from", |app| app.shows("how-sure"));
    app.click("Blue");
    app.wait("the colour", |app| {
        app.placed("Track day", 6).unwrap().colour == [0, 0, 255]
    });
    // How it is lit stays when it does something else.
    app.click("function-fog-strobe");
    app.wait("the other function", |app| {
        let button = Placed {
            number: 6,
            action: "fog-strobe".into(),
            colour: [0, 0, 255],
            style: Style::Solid,
        };
        app.placed("Track day", 6) == Some(button)
    });

    let text = fs::read_to_string(app.folder.path().join("car/profiles.toml")).unwrap();
    assert_eq!(Profiles::parse(&text).unwrap(), app.profiles());
    app.click("function-nothing");
    app.wait("the button to do nothing", |app| {
        app.placed("Track day", 6).is_none()
    });
}

#[gpui_kit::test]
fn profiles_are_named_copied_and_deleted(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.press("secondary-6");
    app.make_profile("first-profile", "Daily");
    app.wait("it", |app| app.shows("profile-1"));
    app.make_profile("new-profile", "Daily");
    app.let_things_settle();
    assert!(app.is_listed(&["Daily"]), "two with one name");
    app.type_name("Wet");
    app.wait("the second", |app| app.shows("profile-2"));

    let menu = |app: &mut App, down| {
        app.click("more-profile");
        (0..down).for_each(|_| app.press("down"));
        app.press("enter");
    };
    // The one just made is the one being looked at.
    menu(&mut app, 2);
    app.wait("the copy", |app| {
        app.is_listed(&["Daily", "Wet", "Wet 2"]) && app.shows("profile-3")
    });
    app.name_profile(|app| menu(app, 1), "Snow");
    app.wait("the new name", |app| {
        app.is_listed(&["Daily", "Wet", "Snow"])
    });
    menu(&mut app, 3);
    app.let_things_settle();
    // Cancel has the keyboard.
    app.press("enter");
    app.let_things_settle();
    assert!(app.is_listed(&["Daily", "Wet", "Snow"]));
}

#[gpui_kit::test]
fn a_practice_car_has_profiles_of_its_own(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.press("secondary-6");
    app.make_profile("first-profile", "Daily");
    app.wait("it", |app| app.shows("profile-1"));
    app.press("secondary-1");
    app.use_practice_car();
    app.press("secondary-6");
    app.wait("the notice", |app| app.shows("practice-profiles"));
    assert!(!app.shows("profile-1"));
    app.make_profile("first-profile", "Practice");
    app.wait("it", |app| app.is_listed(&["Practice"]));
    app.run(Command::Disconnect);
    app.wait("the real one", |app| app.is_listed(&["Daily"]));
}
