//! What is found in a practice car is never mistaken for something true of the real one.

mod common;

use std::fs;

use cancraft_core::can::{Bus, CanId};
use cancraft_core::catalogue::{Confidence, Message, Messages};
use cancraft_core::hub::HubRole;
use cancraft_engine::{Command, State};
use cancraft_hub::simulated::practice;
use common::*;

#[tokio::test]
async fn names_given_in_a_practice_car_never_reach_the_real_one() {
    let root = project_folder();
    let file = root.join("car/messages.toml");
    let before = fs::read_to_string(&file).unwrap();
    let (_cockpit, buses, received) = practice::start(1);
    let address = hub_as(HubRole::Practice, buses, received).await;
    let engine = connected_in(&root, &address).await;
    let known = engine.state().borrow().messages.messages.len();
    assert_eq!(known, 0, "the real car's names are on it");

    let (bus, id) = (Bus::Kcan, CanId::new(0x316));
    let message = Message {
        bus,
        id,
        name: "Lock button".into(),
        confidence: Confidence::Likely,
        sender: None,
        notes: String::new(),
        evidence: vec![],
        signals: vec![],
    };
    let save = Command::SaveMessage { message };
    engine.run(save).await.unwrap();
    let named = engine.state().borrow().messages.get(bus, id).cloned();
    assert_eq!(named.unwrap().name, "Lock button");

    engine.run(Command::Disconnect).await.unwrap();
    let real = Messages::parse(&before).unwrap();
    assert_eq!(engine.state().borrow().messages, real);
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
}

#[tokio::test]
async fn an_investigation_that_met_a_practice_car_says_so() {
    let root = project_folder();
    let engine = connected_in(&root, &hub().await).await;
    let start = Command::StartInvestigation {
        title: "Lock".into(),
        goal: String::new(),
    };
    engine.run(start).await.unwrap();
    assert!(!engine.state().borrow().investigations[0].practice);
    let (_cockpit, buses, received) = practice::start(1);
    let address = hub_as(HubRole::Practice, buses, received).await;
    engine.run(Command::Connect { address }).await.unwrap();
    until(&engine, State::is_practice).await;
    until(&engine, |state| state.investigations[0].practice).await;
    engine.run(Command::EndInvestigation).await.unwrap();
    assert!(engine.state().borrow().investigations[0].practice);

    // Nor does looking through it later let anything in it pass for the real car.
    engine.run(Command::Disconnect).await.unwrap();
    let investigation = engine.state().borrow().investigations[0].name.clone();
    engine.run(Command::Reopen { investigation }).await.unwrap();
    let message = engine.state().borrow().messages.messages[0].clone();
    let save = Command::SaveMessage { message };
    assert!(engine.run(save.clone()).await.is_err());
    engine.run(Command::EndInvestigation).await.unwrap();
    engine.run(save).await.unwrap();
}
