//! What buttons can be pointed at, and who may change that.

mod common;

use std::fs;

use cancraft_core::action::Style;
use cancraft_core::can::CanId;
use cancraft_core::catalogue::{Actions, Confidence};
use cancraft_core::profile::{Placed, Profile, Profiles};
use cancraft_engine::{Command, CommandError, Engine, Project};
use common::project_folder;

#[tokio::test]
async fn a_person_saves_what_a_button_can_do_and_an_agent_cannot() {
    let root = project_folder();
    let engine = Engine::start(Project::open(&root).unwrap());
    let saved = || {
        let text = fs::read_to_string(root.join("car/actions.toml")).unwrap();
        let actions = Actions::parse(&text).unwrap();
        assert_eq!(actions, engine.state().borrow().actions);
        actions
    };
    let before = saved();
    let mut horn = before.get("xenon-flash").unwrap().clone();
    horn.action.name = "Horn".into();
    horn.action.key = before.free_key("Horn");
    horn.confidence = Confidence::Likely;
    let save = |action| Command::SaveAction { action };

    let agent = engine.for_agent();
    for command in [
        save(horn.clone()),
        Command::RemoveAction {
            key: "dsc-off".into(),
        },
    ] {
        let refused = agent.run(command).await;
        assert!(matches!(refused, Err(CommandError::NotAllowed(_))));
    }
    assert_eq!(saved(), before);

    engine.run(save(horn.clone())).await.unwrap();
    assert_eq!(saved().get("horn"), Some(&horn));
    horn.confidence = Confidence::Confirmed;
    engine.run(save(horn.clone())).await.unwrap();
    assert_eq!(saved().get("horn"), Some(&horn));
    assert_eq!(saved().actions.len(), before.actions.len() + 1);
    assert_eq!(saved().free_key("Horn!"), "horn-2");

    // The junction box's own message for the DTC button, without waiting for stability control.
    let mut unsafe_one = horn;
    unsafe_one.action.sequence.steps[0].id = CanId::new(0x316);
    let refused = engine.run(save(unsafe_one)).await.unwrap_err();
    assert!(
        refused.to_string().contains("stability control"),
        "{refused}"
    );
    let key = "horn".into();
    engine.run(Command::RemoveAction { key }).await.unwrap();
    assert_eq!(saved(), before);
}

#[tokio::test]
async fn a_person_lays_out_a_pad_and_an_agent_cannot() {
    let root = project_folder();
    let engine = Engine::start(Project::open(&root).unwrap());
    let placed = |number, action: &str| Placed {
        number,
        action: action.into(),
        colour: [0, 0, 255],
        style: Style::Solid,
    };
    let add = |name: &str, buttons| Command::AddProfile {
        profile: Profile {
            name: name.into(),
            buttons,
        },
    };
    let set = |button| Command::SetProfileButton {
        profile: "Daily".into(),
        button,
    };
    let agent = engine.for_agent();
    let (from, to) = ("Daily".to_owned(), "Wet".to_owned());
    for command in [
        add("Daily", vec![]),
        set(placed(1, "dsc-on")),
        Command::ClearProfileButton {
            profile: from.clone(),
            number: 1,
        },
        Command::RenameProfile {
            from: from.clone(),
            to: to.clone(),
        },
        Command::RemoveProfile { name: from.clone() },
    ] {
        let refused = agent.run(command).await;
        assert!(matches!(refused, Err(CommandError::NotAllowed(_))));
    }

    engine.run(add("Daily", vec![])).await.unwrap();
    engine.run(set(placed(2, "dsc-off"))).await.unwrap();
    engine
        .run(set(placed(1, "steering.curve-1")))
        .await
        .unwrap();
    assert!(engine.run(set(placed(3, "ejector-seat"))).await.is_err());
    assert!(engine.run(add("Daily", vec![])).await.is_err());
    let missing = vec![placed(1, "ejector-seat")];
    assert!(engine.run(add("Broken", missing)).await.is_err());

    // A profile says what it uses by name, so that has to stay.
    let forget = || Command::RemoveAction {
        key: "dsc-off".into(),
    };
    let refused = engine.run(forget()).await.unwrap_err();
    assert!(refused.to_string().contains("Daily"), "{refused}");
    engine
        .run(Command::RenameProfile { from, to })
        .await
        .unwrap();

    let text = fs::read_to_string(root.join("car/profiles.toml")).unwrap();
    let saved = Profiles::parse(&text).unwrap();
    assert_eq!(saved, engine.state().borrow().profiles);
    let wet = saved.get("Wet").unwrap();
    let expected = [placed(1, "steering.curve-1"), placed(2, "dsc-off")];
    assert_eq!(wet.buttons, expected);

    let (profile, number) = ("Wet".into(), 2);
    let clear = Command::ClearProfileButton { profile, number };
    engine.run(clear).await.unwrap();
    engine.run(forget()).await.unwrap();
    let name = "Wet".into();
    engine.run(Command::RemoveProfile { name }).await.unwrap();
    assert_eq!(engine.state().borrow().profiles, Profiles::default());
}
