//! Sharing one engine between processes, as the app and `cancraft` do.

mod common;

use std::time::Duration;

use cancraft_core::can::{Access, Bus, CanId};
use cancraft_engine::{Agent, Author, Command, CommandError, Done, Engine, Project};
use common::{bus, connected_in, frame, hub, project_folder, until};
use tokio::time::timeout;

fn start() -> Command {
    Command::StartInvestigation {
        title: "Shared".into(),
        goal: String::new(),
    }
}

fn note(text: &str) -> Command {
    Command::Note { text: text.into() }
}

#[tokio::test]
async fn whoever_joins_sees_and_changes_the_same_investigation_as_an_agent() {
    let root = project_folder();
    assert!(Engine::join(&root).await.unwrap().is_none());

    let app = connected_in(&root, &hub().await).await;
    let agent = Engine::join(&root).await.unwrap().unwrap();
    // The hub's counts keep moving, so the two only agree once the same one has reached both.
    until(&agent, |seen| *seen == **app.state().borrow()).await;

    app.run(start()).await.unwrap();
    assert_eq!(agent.run(note("Hello")).await, Ok(Done::Added(2)));
    // A command's effect is visible to whoever asked as soon as it returns.
    let seen = agent.state().borrow().investigation.clone().unwrap();
    assert_eq!(seen.entry(2).unwrap().by, Author::Agent);
    until(&app, |state| {
        state.investigation.as_ref().unwrap().entry(2).is_some()
    })
    .await;

    let raise = Command::SetAccess {
        bus: Bus::Kcan,
        access: Access::Modules,
    };
    assert!(matches!(
        agent.run(raise).await,
        Err(CommandError::NotAllowed(_))
    ));

    let speed = (Bus::Kcan, CanId::new(0x1A0));
    let mut trace = agent.trace();
    timeout(
        Duration::from_secs(5),
        trace.wait_for(|trace| trace.rows.get(&speed).is_some_and(|row| row.count > 10)),
    )
    .await
    .unwrap()
    .unwrap();

    // Every frame stays inside the app's own process.
    assert!(agent.frames().is_none());
    let mut frames = app.frames().unwrap();
    let batch = timeout(Duration::from_secs(5), frames.recv()).await;
    assert!(!batch.unwrap().unwrap().is_empty());

    // The last handle is the app's, whoever else is still joined.
    drop(app);
    let mut state = agent.state();
    timeout(Duration::from_secs(5), async {
        while state.changed().await.is_ok() {}
    })
    .await
    .expect("the agent should notice the app closing");
    assert_eq!(agent.run(note("Anyone?")).await, Err(CommandError::Stopped));
    drop(Project::open(&root).unwrap());
    assert!(Engine::join(&root).await.unwrap().is_none());
}

#[tokio::test]
async fn the_person_can_see_whether_an_agent_is_there() {
    let root = project_folder();
    let app = Engine::start(Project::open(&root).unwrap());
    assert_eq!(app.state().borrow().agent, Agent::NeverSeen);
    let waiting = Engine::join(&root).await.unwrap().unwrap();
    until(&app, |state| matches!(state.agent, Agent::Here { .. })).await;
    let Agent::Here { since_us } = app.state().borrow().agent else {
        unreachable!()
    };
    // A second one coming and going changes nothing.
    drop(Engine::join(&root).await.unwrap().unwrap());
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(app.state().borrow().agent, Agent::Here { since_us });
    drop(waiting);
    until(&app, |state| matches!(state.agent, Agent::Gone { .. })).await;
}

#[tokio::test]
async fn nobody_is_asked_when_nobody_is_there() {
    let engine = Engine::start_unattended(Project::open(project_folder()).unwrap());
    engine.run(start()).await.unwrap();
    let ask = Command::Ask {
        text: "Press the DTC button".into(),
        frames: vec![frame(Bus::Kcan, 0x711, "00")],
        expects: None,
        why: String::new(),
        countdown: None,
    };
    assert_eq!(engine.run(ask).await, Err(CommandError::NoOneThere));
    let status = engine.state().borrow().clone();
    assert!(bus(&status, Bus::Kcan).is_none());
}
