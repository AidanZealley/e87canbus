//! What buttons can be pointed at, and who may change that.

mod common;

use std::fs;

use cancraft_core::action::Style;
use cancraft_core::can::CanId;
use cancraft_core::catalogue::{Actions, CarAction, Confidence};
use cancraft_core::profile::{Placed, Profile, Profiles};
use cancraft_engine::{Command, CommandError, Done, Engine, Project, SavedInvestigation, What};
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

#[tokio::test]
async fn an_agent_proposes_what_a_button_can_do_and_a_person_decides() {
    let root = project_folder();
    let engine = Engine::start(Project::open(&root).unwrap());
    let saved = || {
        let text = fs::read_to_string(root.join("car/actions.toml")).unwrap();
        Actions::parse(&text).unwrap()
    };
    let before = saved();
    let mut dtc = before.get("dsc-off").unwrap().clone();
    dtc.action.key = "dtc".into();
    dtc.action.name = "DTC".into();
    let agent = engine.for_agent();
    let propose = |change: fn(&mut CarAction)| {
        let mut action = dtc.clone();
        change(&mut action);
        let text = "May a button do this?".into();
        agent.run(Command::Propose { text, action })
    };
    assert_eq!(
        propose(|_| {}).await,
        Err(CommandError::NoInvestigation),
        "nowhere to ask"
    );
    let (title, goal) = ("DTC".into(), String::new());
    let start = Command::StartInvestigation { title, goal };
    engine.run(start).await.unwrap();

    let refused = [
        propose(|it| it.confidence = Confidence::Confirmed).await,
        propose(|it| it.action.key = "dsc-on".into()).await,
        propose(|it| {
            // Harmless as far as anyone knows, but leaving the check out is not an agent's choice.
            it.action.sequence.steps[0].id = CanId::new(0x2B4);
            it.action.sequence.blocked_when = None;
        })
        .await,
    ];
    assert!(
        refused
            .iter()
            .all(|it| matches!(it, Err(CommandError::Failed(_)))),
        "{refused:?}"
    );

    let proposed = async || match propose(|_| {}).await.unwrap() {
        Done::Added(entry) => entry,
        done => panic!("{done:?}"),
    };
    let answer = |entry, yes| Command::Answer {
        entry,
        yes,
        text: String::new(),
    };
    let first = proposed().await;
    let refused = agent.run(answer(first, true)).await;
    assert!(matches!(refused, Err(CommandError::NotAllowed(_))));
    engine.run(answer(first, false)).await.unwrap();
    assert_eq!(saved(), before);

    let second = proposed().await;
    engine.run(answer(second, true)).await.unwrap();
    assert_eq!(saved().get("dtc"), Some(&dtc));
    assert_eq!(engine.state().borrow().actions, saved());
    assert!(engine.run(answer(second, true)).await.is_err(), "twice");

    // What was asked is part of the investigation, as it was asked.
    let state = engine.state().borrow().clone();
    let name = state.investigation.as_ref().unwrap().info.name.clone();
    let read = SavedInvestigation::read(&root, &name).unwrap();
    let What::Ask { action, answer, .. } = &read.investigation.entry(second).unwrap().what else {
        panic!("not a request");
    };
    assert_eq!(action.as_deref(), Some(&dtc));
    assert!(answer.as_ref().unwrap().yes);
}
