//! The engine and the hub talking over a real socket.

mod common;

use std::fs;
use std::time::Duration;

use cancraft_core::can::{Access, Bus, CanId};
use cancraft_core::catalogue::{Confidence, Message, Messages};
use cancraft_core::hub::RepeatingFrame;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::module::{Node, Value};
use cancraft_engine::{Command, CommandError, Done, Engine, ModuleRequest, Project, State};
use common::{bench, bus, connected, engine, frame, hub, project_folder, until};
use tokio::time::timeout;

async fn refusal(engine: &Engine, command: Command) -> String {
    engine.run(command).await.unwrap();
    until(engine, |state| state.refusal.is_some())
        .await
        .refusal
        .clone()
        .unwrap()
}

fn send(bus: Bus, id: u16, data: &str) -> Command {
    Command::Send {
        frames: vec![frame(bus, id, data)],
    }
}

#[tokio::test]
async fn live_traffic_and_modules_appear() {
    let engine = connected(&hub().await).await;
    let pad = ModuleAddress::Can(Node::new(1));
    let state = until(&engine, |state| state.modules.contains_key(&pad)).await;
    let module = &state.modules[&pad];
    assert!(module.is_online());
    assert_eq!(
        state
            .definition(module.announcement().unwrap())
            .unwrap()
            .key,
        "button-pad"
    );

    let mut trace = engine.trace();
    let speed = (Bus::Kcan, CanId::new(0x1A0));
    let trace = timeout(
        Duration::from_secs(5),
        trace.wait_for(|trace| trace.rows.get(&speed).is_some_and(|row| row.count > 10)),
    )
    .await
    .unwrap()
    .unwrap();
    let every = trace.rows[&speed].every_ms.unwrap();
    assert!(
        (80.0..120.0).contains(&every),
        "speed arrived every {every} ms"
    );
}

#[tokio::test]
async fn nothing_is_sent_without_the_right_access() {
    let address = hub().await;
    let engine = connected(&address).await;

    let reason = refusal(&engine, send(Bus::Kcan, 0x711, "0322F197")).await;
    assert_eq!(reason, "sending is off for K-CAN");

    let access = |bus, access| Command::SetAccess { bus, access };
    let reason = refusal(&engine, access(Bus::Fcan, Access::Modules)).await;
    assert_eq!(reason, "F-CAN is read-only");

    engine
        .run(access(Bus::Kcan, Access::Modules))
        .await
        .unwrap();
    until(&engine, |state| {
        bus(state, Bus::Kcan).unwrap().access == Access::Modules
    })
    .await;
    let reason = refusal(&engine, send(Bus::Kcan, 0x398, "CFE7")).await;
    assert!(reason.contains("only module ids"), "{reason}");

    engine
        .run(send(Bus::Kcan, 0x711, "0322F197"))
        .await
        .unwrap();
    until(&engine, |state| bus(state, Bus::Kcan).unwrap().sent == 1).await;

    let second = connected(&address).await;
    // Sending to modules is on, but not for everyone.
    assert!(engine.state().borrow().reaches_modules());
    assert!(!second.state().borrow().reaches_modules());
    let reason = refusal(&second, access(Bus::Kcan, Access::Car)).await;
    assert!(reason.contains("already in use"), "{reason}");

    // Access ends with the connection that held it.
    drop(engine);
    until(&second, |state| {
        bus(state, Bus::Kcan).unwrap().access == Access::Listen
    })
    .await;
}

#[tokio::test]
async fn a_modules_settings_are_tried_saved_and_reverted() {
    let engine = connected(&hub().await).await;
    let steering = ModuleAddress::Can(Node::new(2));
    until(&engine, |state| state.modules.contains_key(&steering)).await;
    let ask = async |request| {
        let address = steering.clone();
        engine.run(Command::Module { address, request }).await
    };
    let module = || engine.state().borrow().modules[&steering].clone();
    let (active, third_curve) = (0x0100, 0x0112);

    assert_eq!(
        ask(ModuleRequest::ReadSettings).await,
        Err(CommandError::NeedsAccess)
    );
    let allow = Command::SetAccess {
        bus: Bus::Kcan,
        access: Access::Modules,
    };
    engine.run(allow).await.unwrap();
    until(&engine, |state| {
        bus(state, Bus::Kcan).unwrap().access == Access::Modules
    })
    .await;

    ask(ModuleRequest::ReadSettings).await.unwrap();
    assert_eq!(module().settings.len(), 4);
    assert_eq!(module().settings[&active], Value::Choice(0));
    assert!(matches!(
        module().settings[&third_curve],
        Value::SteeringCurve(_)
    ));

    let attempt = |id, value| ModuleRequest::Try { id, value };
    let refused = ask(attempt(active, Value::Choice(9))).await;
    assert!(matches!(refused, Err(CommandError::Failed(_))));
    ask(attempt(active, Value::Choice(2))).await.unwrap();
    assert!(module().announcement().unwrap().unsaved);
    assert_eq!(module().settings[&active], Value::Choice(2));

    assert_eq!(module().saved[&active], Value::Choice(0));

    ask(ModuleRequest::Save).await.unwrap();
    assert!(!module().announcement().unwrap().unsaved);
    assert_eq!(module().saved[&active], Value::Choice(2));
    ask(attempt(active, Value::Choice(3))).await.unwrap();
    ask(ModuleRequest::Restart).await.unwrap();
    assert_eq!(module().settings[&active], Value::Choice(2));
    ask(ModuleRequest::Defaults).await.unwrap();
    assert_eq!(module().settings[&active], Value::Choice(0));
    ask(ModuleRequest::Revert).await.unwrap();
    assert_eq!(module().settings[&active], Value::Choice(2));

    ask(ModuleRequest::ReadReadings).await.unwrap();
    assert_eq!(module().readings.len(), 3);

    let install = ModuleRequest::Install {
        module: "steering".into(),
    };
    assert!(matches!(ask(install).await, Err(CommandError::Failed(_))));
}

/// Nobody asks for anything after the first reading.
#[tokio::test]
async fn settings_follow_a_change_made_elsewhere() {
    let address = hub().await;
    let (engine, other) = (connected(&address).await, connected(&address).await);
    let steering = ModuleAddress::Can(Node::new(2));
    let active = 0x0100;
    until(&engine, |state| state.modules.contains_key(&steering)).await;
    let allow = |access| Command::SetAccess {
        bus: Bus::Kcan,
        access,
    };
    let button = |curve| send(Bus::Kcan, 0x732, &format!("01{curve:02X}"));
    let chosen = |state: &State, curve| {
        let module = &state.modules[&steering];
        module.settings.get(&active) == Some(&Value::Choice(curve))
    };

    engine.run(allow(Access::Modules)).await.unwrap();
    until(&engine, |state| state.access(Bus::Kcan) == Access::Modules).await;
    let read = Command::Module {
        address: steering.clone(),
        request: ModuleRequest::ReadSettings,
    };
    engine.run(read).await.unwrap();
    engine.run(button(1)).await.unwrap();
    let state = until(&engine, |state| chosen(state, 1)).await;
    assert_eq!(state.modules[&steering].saved[&active], Value::Choice(0));

    // Another laptop takes over. This one cannot read the change, so it shows nothing and says
    // nothing.
    engine.run(allow(Access::Listen)).await.unwrap();
    until(&other, |state| state.access(Bus::Kcan) == Access::Listen).await;
    other.run(allow(Access::Modules)).await.unwrap();
    until(&other, |state| state.access(Bus::Kcan) == Access::Modules).await;
    other.run(button(2)).await.unwrap();
    let state = until(&engine, |state| {
        state.modules[&steering].settings.is_empty()
    })
    .await;
    assert!(state.modules[&steering].saved.is_empty());
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert_eq!(engine.state().borrow().refusal, None);

    other.run(allow(Access::Listen)).await.unwrap();
    until(&engine, |state| state.access(Bus::Kcan) == Access::Listen).await;
    engine.run(allow(Access::Modules)).await.unwrap();
    until(&engine, |state| chosen(state, 2)).await;
}

#[tokio::test]
async fn losing_the_hub_answers_whoever_was_waiting() {
    let engine = connected(&hub().await).await;
    let pad = ModuleAddress::Can(Node::new(1));
    until(&engine, |state| state.modules.contains_key(&pad)).await;
    let allow = Command::SetAccess {
        bus: Bus::Kcan,
        access: Access::Modules,
    };
    engine.run(allow).await.unwrap();
    until(&engine, |state| {
        bus(state, Bus::Kcan).unwrap().access == Access::Modules
    })
    .await;
    let read = engine.run(Command::Module {
        address: pad,
        request: ModuleRequest::ReadSettings,
    });
    let leave = async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        engine.run(Command::Disconnect).await
    };
    let (read, left) = tokio::join!(read, leave);
    assert_eq!(
        (read, left),
        (Err(CommandError::Interrupted), Ok(Done::Done))
    );
}

#[tokio::test]
async fn anyone_connected_may_stop_a_bus_sending() {
    let address = hub().await;
    let (starter, stopper) = (connected(&address).await, connected(&address).await);
    let access = |access| Command::SetAccess {
        bus: Bus::Kcan,
        access,
    };
    starter.run(access(Access::Modules)).await.unwrap();
    until(&stopper, |state| state.access(Bus::Kcan) == Access::Modules).await;

    stopper.run(access(Access::Listen)).await.unwrap();
    until(&starter, |state| state.access(Bus::Kcan) == Access::Listen).await;
    let reason = refusal(&starter, send(Bus::Kcan, 0x711, "0322F197")).await;
    assert_eq!(reason, "sending is off for K-CAN");
}

#[tokio::test]
async fn commands_need_a_hub() {
    let engine = engine();
    let answer = engine.run(send(Bus::Kcan, 0x711, "00")).await;
    assert_eq!(answer, Err(CommandError::NotConnected));
}

#[tokio::test]
async fn known_messages_are_saved_as_they_change() {
    let root = project_folder();
    let engine = Engine::start(Project::open(&root).unwrap());
    let message = Message {
        bus: Bus::Kcan,
        id: CanId::new(0x123),
        name: "Glovebox".into(),
        confidence: Confidence::Likely,
        sender: None,
        notes: String::new(),
        evidence: vec!["2027-01-01 glovebox".into()],
        signals: vec![],
    };
    let save = Command::SaveMessage {
        message: message.clone(),
    };
    engine.run(save).await.unwrap();

    let text = fs::read_to_string(root.join("car/messages.toml")).unwrap();
    let saved = Messages::parse(&text).unwrap();
    assert_eq!(saved.get(message.bus, message.id), Some(&message));
    assert_eq!(
        engine
            .state()
            .borrow()
            .messages
            .get(message.bus, message.id),
        Some(&message)
    );
}

/// As on a real bench, where someone has to pretend to be the car.
#[tokio::test]
async fn a_bench_has_modules_and_no_car() {
    let engine = connected(&bench().await).await;
    let steering = ModuleAddress::Can(Node::new(2));
    let faults = |state: &State| Some(state.modules.get(&steering)?.announcement()?.faults);
    until(&engine, |state| faults(state) == Some(1)).await;
    let state = engine.state().borrow().clone();
    let all = [Bus::Kcan, Bus::Ptcan, Bus::Fcan];
    assert!(all.iter().all(|it| state.access(*it) == Access::Listen));
    let speed = CanId::new(0x1A0);
    assert!(
        !engine
            .trace()
            .borrow()
            .rows
            .contains_key(&(Bus::Kcan, speed))
    );

    let (bus, access) = (Bus::Kcan, Access::Car);
    engine
        .run(Command::SetAccess { bus, access })
        .await
        .unwrap();
    until(&engine, |state| state.may_send(Bus::Kcan, speed)).await;
    // 80.0 km/h.
    let frame = frame(Bus::Kcan, 0x1A0, "2093008000FF0F00");
    let (title, goal) = ("Bench".into(), String::new());
    let start = Command::StartInvestigation { title, goal };
    engine.run(start).await.unwrap();
    let frames = vec![frame];
    engine.run(Command::Approve { frames }).await.unwrap();
    let every_ms = 20;
    let frames = vec![RepeatingFrame { frame, every_ms }];
    let agent = engine.for_agent();
    agent.run(Command::SetRepeating { frames }).await.unwrap();
    until(&engine, |state| faults(state) == Some(0)).await;
    let (address, request) = (steering.clone(), ModuleRequest::ReadReadings);
    engine
        .run(Command::Module { address, request })
        .await
        .unwrap();
    let state = engine.state().borrow().clone();
    assert_eq!(
        state.modules[&steering].readings[&0x0300],
        Value::Number(80.0)
    );

    let frames = Vec::new();
    agent.run(Command::SetRepeating { frames }).await.unwrap();
    until(&engine, |state| faults(state) == Some(1)).await;
}
