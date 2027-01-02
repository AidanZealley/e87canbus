//! What buttons can be pointed at, and who may change that.

mod common;

use std::fs;

use cancraft_core::can::CanId;
use cancraft_core::catalogue::{Actions, Confidence};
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
