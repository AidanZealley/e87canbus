//! A simulated hub and an engine, talking over a real socket.

// Each test file uses a different part of this.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use cancraft_core::can::{Bus, CanId, Frame};
use cancraft_core::hub::HubRole;
use cancraft_engine::{Command, Connection, Engine, Project, State};
use cancraft_hub::buses::{Buses, Received};
use cancraft_hub::server::{Identity, serve};
use cancraft_hub::simulated::Simulated;
use tokio::net::TcpListener;
use tokio::time::timeout;

pub async fn hub() -> String {
    let (buses, received) = Simulated::start();
    hub_with(buses, received).await
}

/// Our modules with no car.
pub async fn bench() -> String {
    let (buses, received) = Simulated::bench();
    hub_as(HubRole::Bench, buses, received).await
}

pub async fn hub_with(buses: impl Buses, received: Received) -> String {
    hub_as(HubRole::Simulated, buses, received).await
}

pub async fn hub_as(role: HubRole, buses: impl Buses, received: Received) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let identity = Identity {
        name: "Test hub".into(),
        role,
    };
    tokio::spawn(serve(listener, identity, buses, received));
    address
}

/// A fresh copy of the repository's data files, so tests can write and run side by side.
pub fn project_folder() -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("project-{}-{number}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for folder in ["car", "modules"] {
        fs::create_dir_all(root.join(folder)).unwrap();
        for entry in fs::read_dir(repository.join(folder)).unwrap() {
            let file = entry.unwrap();
            fs::copy(file.path(), root.join(folder).join(file.file_name())).unwrap();
        }
    }
    // Whatever pads are laid out like now, tests start with none.
    let _ = fs::remove_file(root.join("car/profiles.toml"));
    root
}

pub fn engine() -> Engine {
    Engine::start(Project::open(project_folder()).unwrap())
}

pub async fn connected(address: &str) -> Engine {
    connected_in(&project_folder(), address).await
}

pub async fn connected_in(root: &Path, address: &str) -> Engine {
    let engine = Engine::start(Project::open(root).unwrap());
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

pub fn bus(state: &State, bus: Bus) -> Option<&cancraft_core::hub::BusStatus> {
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
