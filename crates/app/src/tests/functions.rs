//! Making something that a button can do, from what was found in the car or written by hand.

use cancraft_core::action::WHILE_STABILITY_CONTROL_WORKS;
use cancraft_core::catalogue::{Actions, CarAction, Confidence};

use super::*;

impl App<'_> {
    fn function(&self, key: &str) -> Option<CarAction> {
        let state = self.engine.state().borrow().clone();
        state.actions.get(key).cloned()
    }

    fn choose_from(&mut self, menu: &'static str, down: usize) {
        self.click(menu);
        (0..down).for_each(|_| self.press("down"));
        self.press("enter");
    }

    fn wait_for_form(&mut self) {
        self.wait("the form", |app| app.shows("function-editor"));
    }

    fn save_form(&mut self) {
        self.click("save-function");
        self.wait("the form to close", |app| {
            app.cx
                .update(|window, _| window.try_find("function-editor").is_none())
        });
    }
}

#[gpui_kit::test]
fn a_finding_becomes_something_a_button_can_do(cx: &mut TestAppContext) {
    let mut app = App::open_on(HubRole::Car, cx);
    app.run(Command::Reopen {
        investigation: "dtc".into(),
    });
    app.press("secondary-3");
    app.wait("the finding", |app| app.shows("make-function-3"));
    app.click("make-function-3");
    app.wait_for_form();
    assert!(app.shows("copied"));
    app.type_text("DTC");
    // It could turn stability control off, so this is not theirs to leave out.
    app.click("check-stability");
    app.save_form();

    let made = app.function("dtc").expect("it was saved");
    assert_eq!(made.confidence, Confidence::Likely);
    assert_eq!(made.evidence, ["dtc"]);
    let sequence = &made.action.sequence;
    assert_eq!(sequence.blocked_when, Some(WHILE_STABILITY_CONTROL_WORKS));
    let sent = sequence.steps.iter();
    let sent: Vec<_> = sent.map(|it| (it.data.to_string(), it.wait_ms)).collect();
    let held = ("FDFF".to_owned(), 100);
    assert_eq!(sent, [held.clone(), held.clone(), held, ("FCFF".into(), 0)]);
    let text = fs::read_to_string(app.folder.path().join("car/actions.toml")).unwrap();
    assert_eq!(Actions::parse(&text).unwrap().get("dtc"), Some(&made));
}

#[gpui_kit::test]
fn a_function_is_corrected_and_deleted(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    let before = app.function("fog-strobe").unwrap();
    app.press("secondary-6");
    app.make_profile("first-profile", "Daily");
    app.wait("the functions", |app| app.shows("more-fog-strobe"));
    app.choose_from("more-fog-strobe", 1);
    app.wait_for_form();
    app.press("secondary-a");
    app.type_text("Fog flash");
    app.click("Confirmed");
    app.save_form();
    let after = app.function("fog-strobe").unwrap();
    assert_eq!(after.confidence, Confidence::Confirmed);
    assert_eq!(after.action.name, "Fog flash");
    // The form says nothing about how often it is sent, and the check was never there.
    assert_eq!(after.action.sequence, before.action.sequence);

    let delete = |app: &mut App| {
        app.choose_from("more-fog-strobe", 2);
        app.wait("the question", |app| app.shows("ok"));
        app.click("ok");
        app.let_things_settle();
    };
    app.click("function-fog-strobe");
    app.wait("a button to do it", |app| {
        let state = app.engine.state().borrow().clone();
        state.profiles.using("fog-strobe").len() == 1
    });
    delete(&mut app);
    assert!(app.function("fog-strobe").is_some(), "a profile uses it");
    app.click("function-nothing");
    app.wait("nothing to do it", |app| {
        let state = app.engine.state().borrow().clone();
        state.profiles.using("fog-strobe").is_empty()
    });
    delete(&mut app);
    app.wait("it to go", |app| app.function("fog-strobe").is_none());
}

#[gpui_kit::test]
fn an_agent_proposes_and_the_person_saves(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.run(Command::Reopen {
        investigation: "dtc".into(),
    });
    app.press("secondary-3");
    app.wait("it", |app| app.shows("make-function-3"));
    let mut action = app.function("dsc-off").unwrap();
    action.action.key = "dtc".into();
    let text = "Press DTC from the pad".into();
    let agent = app.engine.for_agent();
    let propose = Command::Propose { text, action };
    app.runtime.block_on(agent.run(propose)).unwrap();
    app.wait("what it would do", |app| app.shows("proposed"));
    // There is nothing to try, only something to decide.
    assert!(!app.shows("try-4"));
    assert!(app.function("dtc").is_none());
    app.click("yes-4");
    app.wait("it to be saved", |app| app.function("dtc").is_some());
    app.wait("the question to go", |app| !app.shows("proposed"));
}
