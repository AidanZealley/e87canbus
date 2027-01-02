//! The fake car on a bench, with our modules.

mod common;

use std::fs;
use std::time::Duration;

use cancraft_core::action::{Button, Style};
use cancraft_core::can::{Access, Bus, CanId};
use cancraft_core::catalogue::Confidence;
use cancraft_core::fake_car::{Control, Controls, Dsc, Looks, Pace};
use cancraft_core::hub::HubRole;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::module::{Node, Value};
use cancraft_engine::{
    CarKind, Command, CommandError, Engine, ModuleRequest, StandIn, State, What,
};
use cancraft_hub::simulated::Simulated;
use common::*;
use tokio::time::timeout;

fn access(access: Access) -> Command {
    let bus = Bus::Kcan;
    Command::SetAccess { bus, access }
}

fn start() -> Command {
    let controls = Controls::default();
    Command::StartFakeCar { controls }
}

fn work(change: impl FnOnce(&mut Controls)) -> Command {
    let mut controls = Controls::default();
    change(&mut controls);
    Command::WorkFakeCar { controls }
}

fn is_on(state: &State) -> bool {
    state.stand_in == StandIn::FakeCar
}

async fn ready(engine: &Engine) {
    engine.run(access(Access::Car)).await.unwrap();
    until(engine, |state| state.plays_on().contains(&Bus::Kcan)).await;
}

async fn looks(engine: &Engine, wanted: impl Fn(&Looks) -> bool) {
    let mut looks = engine.looks().unwrap();
    let seen = looks.wait_for(|looks| looks.as_ref().is_some_and(&wanted));
    let seen = timeout(Duration::from_secs(5), seen).await;
    seen.expect("it never looked like that").unwrap();
}

async fn refused(engine: &Engine, command: Command) -> String {
    match engine.run(command).await {
        Err(CommandError::Failed(reason) | CommandError::NotAllowed(reason)) => reason,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn it_speaks_for_the_car_and_does_what_the_modules_ask() {
    let engine = connected(&bench().await).await;
    ready(&engine).await;
    assert_eq!(
        refused(&engine, work(|_| {})).await,
        "the fake car is not running"
    );
    engine.run(start()).await.unwrap();
    let fast = work(|controls| controls.pace = Pace::Jump(80.0));
    engine.run(fast).await.unwrap();
    looks(&engine, |looks| looks.kph == 80.0).await;

    let mut trace = engine.trace();
    let said = trace.wait_for(|trace| {
        let row = trace.rows.get(&(Bus::Kcan, CanId::new(0x1A0)));
        row.is_some_and(|row| row.latest.frame.data.to_string().starts_with("2093"))
    });
    let said = timeout(Duration::from_secs(5), said).await.unwrap();
    let buses: Vec<_> = said.unwrap().rows.keys().map(|(bus, _)| *bus).collect();
    assert!(buses.iter().all(|bus| *bus == Bus::Kcan), "others are off");

    // As the button pad asks for it.
    let frames = vec![frame(Bus::Kcan, 0x398, "CFE7")];
    engine.run(Command::Send { frames }).await.unwrap();
    looks(&engine, |looks| looks.dsc() == Dsc::Off).await;

    engine.run(Command::StopPlaying).await.unwrap();
    assert_eq!(*engine.looks().unwrap().borrow(), None);
    assert!(!is_on(&engine.state().borrow()));
}

#[tokio::test]
async fn it_ends_with_its_access_and_does_not_come_back() {
    let address = bench().await;
    let engine = connected(&address).await;
    refused(&engine, start()).await;
    ready(&engine).await;
    engine.run(start()).await.unwrap();
    engine.run(access(Access::Modules)).await.unwrap();
    until(&engine, |state| !is_on(state)).await;
    ready(&engine).await;
    refused(&engine, work(|_| {})).await;
    assert!(!is_on(&engine.state().borrow()));

    engine.run(start()).await.unwrap();
    engine.run(Command::Connect { address }).await.unwrap();
    until(&engine, |state| !is_on(state)).await;
    assert_eq!(*engine.looks().unwrap().borrow(), None);
}

#[tokio::test]
async fn only_a_person_drives_it_and_only_on_a_bench() {
    let engine = connected(&bench().await).await;
    ready(&engine).await;
    for command in [start(), work(|_| {})] {
        refused(&engine.for_agent(), command).await;
    }
    for role in [HubRole::Car, HubRole::Simulated, HubRole::Practice] {
        let (buses, received) = Simulated::start();
        let engine = connected(&hub_as(role, buses, received).await).await;
        ready(&engine).await;
        refused(&engine, start()).await;
        assert!(!is_on(&engine.state().borrow()));
    }
}

/// It uses the ids that the real one is thought to, so what is found in it proves nothing.
#[tokio::test]
async fn what_is_found_in_it_is_forgotten_and_its_recording_says_so() {
    let root = project_folder();
    let file = root.join("car/messages.toml");
    let before = fs::read_to_string(&file).unwrap();
    let engine = connected_in(&root, &bench().await).await;
    ready(&engine).await;
    let (title, goal) = ("Doors".into(), String::new());
    let record = Command::StartInvestigation { title, goal };
    engine.run(record).await.unwrap();
    engine.run(start()).await.unwrap();

    let known = engine.state().borrow().messages.clone();
    let mut message = known.messages[0].clone();
    message.confidence = Confidence::Confirmed;
    engine.run(Command::SaveMessage { message }).await.unwrap();
    assert_ne!(engine.state().borrow().messages, known);
    assert_eq!(fs::read_to_string(&file).unwrap(), before);

    let real = engine.state().borrow().actions.clone();
    let mut action = real.actions[0].clone();
    action.action.key = "found".into();
    action.action.sequence.steps[0].data = "CFE2".parse().unwrap();
    let sequence = action.action.sequence.clone();
    engine.run(Command::SaveAction { action }).await.unwrap();
    // A pad on a bench is a real one.
    let (colour, style) = ([255, 0, 0], Style::Solid);
    let put = |sequence| {
        let button = Button {
            colour,
            style,
            sequence,
        };
        let value = Value::Button(Some(button));
        let address = ModuleAddress::Can(Node::new(1));
        let request = ModuleRequest::Try { id: 0x0200, value };
        engine.run(Command::Module { address, request })
    };
    let refused = put(sequence).await;
    assert!(matches!(refused, Err(CommandError::NotAllowed(_))));
    let allowed = put(real.actions[0].action.sequence.clone()).await;
    assert!(!matches!(allowed, Err(CommandError::NotAllowed(_))));

    engine.run(Command::StopPlaying).await.unwrap();
    let state = engine.state().borrow().clone();
    assert_eq!((&state.messages, &state.actions), (&known, &real));
    assert_eq!(state.investigations[0].car, CarKind::Fake);
    // Nor is it about the real one once the fake one has gone.
    let message = known.messages[0].clone();
    let save = Command::SaveMessage { message };
    assert!(engine.run(save).await.is_err());
    let entries = &state.investigation.as_ref().unwrap().entries;
    let notes = entries.iter().filter(
        |entry| matches!(&entry.what, What::Note { text } if text.starts_with("The fake car")),
    );
    assert_eq!(notes.count(), 2);
}

#[tokio::test]
async fn one_thing_speaks_for_the_car_at_a_time() {
    let root = project_folder();
    let folder = root.join("investigations/drive");
    fs::create_dir_all(&folder).unwrap();
    let about =
        "frames = 2\nlost = 0\n[info]\nname = \"drive\"\ntitle = \"Drive\"\nstarted_us = 0\n";
    fs::write(folder.join("investigation.toml"), about).unwrap();
    let frames = "(1700000000.000001) kcan 5F0#01\n(1700000009.000001) kcan 5F0#01\n";
    fs::write(folder.join("frames.log"), frames).unwrap();
    let engine = connected_in(&root, &bench().await).await;
    ready(&engine).await;
    let investigation = "drive".into();
    let play = Command::Play { investigation };
    for _ in 0..2 {
        engine.run(start()).await.unwrap();
        assert!(engine.state().borrow().playing().is_none());
        engine.run(play.clone()).await.unwrap();
        assert!(engine.state().borrow().playing().is_some());
        refused(&engine, work(|it| it.set(Control::Brake, 1.0))).await;
        assert_eq!(*engine.looks().unwrap().borrow(), None);
    }
}
