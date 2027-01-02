//! What is found in a practice car is never mistaken for something true of the real one.

mod common;

use std::fs;

use cancraft_core::action::{Button, Style};
use cancraft_core::can::{Bus, CanId};
use cancraft_core::catalogue::{Actions, Confidence, Message, Messages};
use cancraft_core::hub::HubRole;
use cancraft_core::module::Value;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::profile::{Profile, Profiles};
use cancraft_engine::{Command, CommandError, ModuleRequest, State};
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
    let action = engine.state().borrow().actions.actions[0].clone();
    let refused = engine.run(Command::SaveAction { action }).await;
    assert!(refused.is_err());
    engine.run(Command::EndInvestigation).await.unwrap();
    engine.run(save).await.unwrap();

    // Its name is not evidence either.
    let mut action = engine.state().borrow().actions.actions[0].clone();
    action.evidence = vec![engine.state().borrow().investigations[0].name.clone()];
    let refused = engine.run(Command::SaveAction { action }).await;
    assert!(matches!(refused, Err(CommandError::Failed(_))));
}

#[tokio::test]
async fn what_a_button_did_in_a_practice_car_never_reaches_the_real_one() {
    let root = project_folder();
    let file = root.join("car/actions.toml");
    let before = fs::read_to_string(&file).unwrap();
    let real = Actions::parse(&before).unwrap();
    let (_cockpit, buses, received) = practice::start(1);
    let address = hub_as(HubRole::Practice, buses, received).await;
    let engine = connected_in(&root, &address).await;
    until(&engine, State::is_practice).await;
    assert_eq!(engine.state().borrow().actions, Actions::default());
    // Our own modules are the same in any car.
    let for_modules = engine.state().borrow().button_actions().count();
    assert!(for_modules > 0);

    let action = real.actions[0].clone();
    engine.run(Command::SaveAction { action }).await.unwrap();
    assert_eq!(engine.state().borrow().actions.actions.len(), 1);
    // It is not for a real pad, which is what one plugged in by USB is.
    let found = &real.actions[0].action;
    let button = Value::Button(Some(Button {
        colour: [255, 0, 0],
        style: Style::Solid,
        sequence: found.sequence.clone(),
    }));
    for request in [
        ModuleRequest::Try {
            id: 0x0200,
            value: button.clone(),
        },
        ModuleRequest::SaveTogether {
            values: vec![(0x0200, button)],
        },
    ] {
        let address = ModuleAddress::Usb("/dev/ttyACM0".into());
        let refused = engine.run(Command::Module { address, request }).await;
        assert!(matches!(refused, Err(CommandError::NotAllowed(_))));
    }

    let profile = Profile {
        name: "Practice".into(),
        buttons: vec![],
    };
    engine.run(Command::AddProfile { profile }).await.unwrap();
    assert_eq!(engine.state().borrow().profiles.profiles.len(), 1);
    engine.run(Command::Disconnect).await.unwrap();
    assert_eq!(engine.state().borrow().profiles, Profiles::default());
    assert!(!root.join("car/profiles.toml").exists());
    assert_eq!(engine.state().borrow().actions, real);
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
}
