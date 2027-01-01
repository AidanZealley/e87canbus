//! The engine and the hub talking over a real socket.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use e87_core::can::{Access, Bus, CanId, Frame};
use e87_core::catalogue::{Confidence, Message, Messages};
use e87_core::hub::HubRole;
use e87_core::module::Node;
use e87_core::module::Value;
use e87_core::module::uds::ModuleAddress;
use e87_engine::{Command, CommandError, Connection, Engine, ModuleRequest, Project, State};
use e87_hub::server::{Identity, serve};
use e87_hub::simulated::Simulated;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::time::timeout;

async fn hub() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (buses, received) = Simulated::start();
    let identity = Identity {
        name: "Test hub".into(),
        role: HubRole::Simulated,
    };
    tokio::spawn(serve(listener, identity, buses, received));
    address
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

async fn connected(address: &str) -> Engine {
    let engine = Engine::start(Project::open(repository()).unwrap());
    let address = address.to_owned();
    engine.run(Command::Connect { address }).await.unwrap();
    until(&engine, |state| bus(state, Bus::Kcan).is_some()).await;
    engine
}

async fn until(engine: &Engine, wanted: impl Fn(&State) -> bool) -> Arc<State> {
    let mut state: watch::Receiver<Arc<State>> = engine.state();
    timeout(
        Duration::from_secs(5),
        state.wait_for(|state| wanted(state)),
    )
    .await
    .expect("the state never arrived")
    .unwrap()
    .clone()
}

fn bus(state: &State, bus: Bus) -> Option<&e87_core::hub::BusStatus> {
    match &state.connection {
        Connection::Connected { buses, .. } => buses.iter().find(|status| status.bus == bus),
        _ => None,
    }
}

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
        frames: vec![Frame {
            bus,
            id: CanId::new(id),
            data: data.parse().unwrap(),
        }],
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
        (10.0..40.0).contains(&every),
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

    ask(ModuleRequest::Save).await.unwrap();
    assert!(!module().announcement().unwrap().unsaved);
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
    assert_eq!((read, left), (Err(CommandError::Interrupted), Ok(())));
}

#[tokio::test]
async fn commands_need_a_hub() {
    let engine = Engine::start(Project::open(repository()).unwrap());
    let answer = engine.run(send(Bus::Kcan, 0x711, "00")).await;
    assert_eq!(answer, Err(CommandError::NotConnected));
}

#[tokio::test]
async fn known_messages_are_saved_as_they_change() {
    let root = std::env::temp_dir().join(format!("e87-engine-{}", std::process::id()));
    for folder in ["car", "modules"] {
        fs::create_dir_all(root.join(folder)).unwrap();
        for entry in fs::read_dir(repository().join(folder)).unwrap() {
            let file = entry.unwrap();
            fs::copy(file.path(), root.join(folder).join(file.file_name())).unwrap();
        }
    }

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
    fs::remove_dir_all(root).unwrap();
}
