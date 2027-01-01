//! A simulated hub and an engine, talking over a real socket.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use e87_core::can::{Bus, CanId, Frame};
use e87_core::hub::HubRole;
use e87_engine::{Command, Connection, Engine, Project, State};
use e87_hub::server::{Identity, serve};
use e87_hub::simulated::Simulated;
use tokio::net::TcpListener;
use tokio::time::timeout;

pub async fn hub() -> String {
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

pub fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub async fn connected(address: &str) -> Engine {
    let engine = Engine::start(Project::open(repository()).unwrap());
    let address = address.to_owned();
    engine.run(Command::Connect { address }).await.unwrap();
    until(&engine, |state| bus(state, Bus::Kcan).is_some()).await;
    engine
}

pub async fn until(engine: &Engine, wanted: impl Fn(&State) -> bool) -> Arc<State> {
    let mut state = engine.state();
    timeout(
        Duration::from_secs(5),
        state.wait_for(|state| wanted(state)),
    )
    .await
    .expect("the state never arrived")
    .unwrap()
    .clone()
}

pub fn bus(state: &State, bus: Bus) -> Option<&e87_core::hub::BusStatus> {
    match &state.connection {
        Connection::Connected { buses, .. } => buses.iter().find(|status| status.bus == bus),
        _ => None,
    }
}

pub fn frame(bus: Bus, id: u16, data: &str) -> Frame {
    Frame {
        bus,
        id: CanId::new(id),
        data: data.parse().unwrap(),
    }
}
