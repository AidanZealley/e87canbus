//! What is found in a practice car is never mistaken for something true of the real one.

mod common;

use std::fs;

use cancraft_core::action::{Button, Style};
use cancraft_core::can::{Bus, CanId};
use cancraft_core::catalogue::{Actions, CarAction, Confidence, Message, Messages};
use cancraft_core::hub::HubRole;
use cancraft_core::module::Value;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_core::profile::{Placed, Profile, Profiles};
use cancraft_engine::{CarKind, Command, CommandError, ModuleRequest};
use cancraft_hub::simulated::Simulated;
use common::*;

#[tokio::test]
async fn names_given_in_a_practice_car_never_reach_the_real_one() {
    let root = project_folder();
    let file = root.join("car/messages.toml");
    let before = fs::read_to_string(&file).unwrap();
    let (_cockpit, buses, received) = Simulated::practice(1);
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
    let (buses, received) = Simulated::bench();
    let real = hub_as(HubRole::Car, buses, received).await;
    let engine = connected_in(&root, &real).await;
    let start = Command::StartInvestigation {
        title: "Lock".into(),
        goal: String::new(),
    };
    engine.run(start).await.unwrap();
    assert!(engine.state().borrow().investigations[0].car.is_real());
    let (_cockpit, buses, received) = Simulated::practice(1);
    let address = hub_as(HubRole::Practice, buses, received).await;
    engine.run(Command::Connect { address }).await.unwrap();
    until(&engine, |state| state.car() == CarKind::Practice).await;
    until(&engine, |state| {
        state.investigations[0].car == CarKind::Practice
    })
    .await;
    engine.run(Command::EndInvestigation).await.unwrap();
    assert_eq!(
        engine.state().borrow().investigations[0].car,
        CarKind::Practice
    );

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
    let (_cockpit, buses, received) = Simulated::practice(1);
    let address = hub_as(HubRole::Practice, buses, received).await;
    let engine = connected_in(&root, &address).await;
    until(&engine, |state| state.car() == CarKind::Practice).await;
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

/// It uses the ids that the real one is thought to, so its names are shown, but it proves nothing.
#[tokio::test]
async fn nothing_found_on_a_simulated_hub_is_saved() {
    let root = project_folder();
    let file = root.join("car/messages.toml");
    let before = fs::read_to_string(&file).unwrap();
    let engine = connected_in(&root, &hub().await).await;
    let known = engine.state().borrow().messages.clone();
    let mut message = known.messages[0].clone();
    message.confidence = Confidence::Confirmed;
    let (bus, id) = (message.bus, message.id);
    engine.run(Command::SaveMessage { message }).await.unwrap();
    let confidence = |engine: &cancraft_engine::Engine| {
        let messages = engine.state().borrow().messages.clone();
        messages.get(bus, id).unwrap().confidence
    };
    assert_eq!(confidence(&engine), Confidence::Confirmed);
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    engine.run(Command::Disconnect).await.unwrap();
    assert_eq!(engine.state().borrow().messages, known);
}

#[tokio::test]
async fn a_function_found_in_a_fake_car_stays_there() {
    let root = project_folder();
    let file = root.join("car/actions.toml");
    let before = fs::read_to_string(&file).unwrap();
    let engine = connected_in(&root, &hub().await).await;
    let start = Command::StartInvestigation {
        title: "Lock".into(),
        goal: String::new(),
    };
    engine.run(start).await.unwrap();
    engine.run(Command::EndInvestigation).await.unwrap();
    let investigation = engine.state().borrow().investigations[0].clone();
    assert_eq!(investigation.car, CarKind::Fake);

    let known = engine.state().borrow().actions.actions[0].clone();
    let mut found = known.clone();
    found.action.key = "found".into();
    found.action.sequence.steps[0].data = "CFE2".parse().unwrap();
    found.evidence = vec![investigation.name];
    let save = Command::SaveAction {
        action: found.clone(),
    };
    engine.run(save.clone()).await.unwrap();

    // What is saved about the real car may go on a real pad. What was found here may not.
    let put = async |action: &CarAction| {
        let button = Value::Button(Some(Button {
            colour: [255, 0, 0],
            style: Style::Solid,
            sequence: action.action.sequence.clone(),
        }));
        let request = ModuleRequest::SaveTogether {
            values: vec![(0x0200, button)],
        };
        let address = ModuleAddress::Usb("/dev/ttyACM0".into());
        engine.run(Command::Module { address, request }).await
    };
    assert!(matches!(
        put(&found).await,
        Err(CommandError::NotAllowed(_))
    ));
    // Nothing is plugged in here.
    assert!(!matches!(
        put(&known).await,
        Ok(_) | Err(CommandError::NotAllowed(_))
    ));

    // The same goes for profiles, which are the real ones.
    let profile = |action: &CarAction| Command::AddProfile {
        profile: Profile {
            name: action.key().into(),
            buttons: vec![Placed {
                number: 1,
                action: action.key().into(),
                colour: [255, 0, 0],
                style: Style::Solid,
            }],
        },
    };
    assert!(engine.run(profile(&found)).await.is_err());
    engine.run(profile(&known)).await.unwrap();
    let kept = fs::read_to_string(root.join("car/profiles.toml")).unwrap();
    assert_eq!(Profiles::parse(&kept).unwrap().profiles.len(), 1);

    engine.run(Command::Disconnect).await.unwrap();
    assert_eq!(engine.state().borrow().actions.get("found"), None);
    assert_eq!(engine.state().borrow().profiles.profiles.len(), 1);
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    assert!(engine.run(save).await.is_err(), "it is no evidence");
}
