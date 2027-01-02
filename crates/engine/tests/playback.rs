//! Sending a saved investigation to a bench hub.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use cancraft_core::can::{Access, Bus, CanId};
use cancraft_core::hub::HubRole;
use cancraft_engine::{Command, CommandError, Engine};
use cancraft_hub::simulated::Simulated;
use common::{connected_in, hub, hub_as, project_folder, until};
use tokio::time::timeout;

/// Two seconds of a message every 20 ms, with frames that must not be played.
fn folder_with_a_recording() -> PathBuf {
    let root = project_folder();
    let folder = root.join("investigations/drive");
    fs::create_dir_all(&folder).unwrap();
    let about =
        "frames = 0\nlost = 0\n[info]\nname = \"drive\"\ntitle = \"Drive\"\nstarted_us = 0\n";
    fs::write(folder.join("investigation.toml"), about).unwrap();
    let mut frames = String::from(
        "(1700000000.000001) fcan 0C4#01\n\
         (1700000000.000002) kcan 701#01\n\
         (1700000000.000003) kcan 5F1#01 T\n",
    );
    for n in 0..100 {
        let (seconds, rest) = (1_700_000_000 + n / 50, n % 50 * 20_000);
        frames += &format!("({seconds}.{rest:06}) kcan 5F0#{n:02X}\n");
    }
    fs::write(folder.join("frames.log"), frames).unwrap();
    root
}

fn play() -> Command {
    Command::Play {
        investigation: "drive".into(),
    }
}

fn access(access: Access) -> Command {
    let bus = Bus::Kcan;
    Command::SetAccess { bus, access }
}

async fn ready(root: &Path) -> Engine {
    let engine = connected_in(root, &hub().await).await;
    engine.run(access(Access::Car)).await.unwrap();
    until(&engine, |state| state.access(Bus::Kcan) == Access::Car).await;
    engine
}

#[tokio::test]
async fn a_recording_is_sent_in_order_at_the_speed_it_was_made() {
    let engine = ready(&folder_with_a_recording()).await;
    let mut frames = engine.frames().unwrap();
    engine.run(play()).await.unwrap();
    assert!(engine.state().borrow().playing.is_some());

    let mut sent: BTreeMap<(Bus, CanId), Vec<(u64, u8)>> = BTreeMap::new();
    let collecting = async {
        while engine.state().borrow().playing.is_some() {
            for it in frames.recv().await.unwrap().iter().filter(|it| it.sent) {
                let values = sent.entry((it.frame.bus, it.frame.id)).or_default();
                values.push((it.at_us, it.frame.data.as_slice()[0]));
            }
        }
    };
    timeout(Duration::from_secs(5), collecting).await.unwrap();

    let (played, values) = sent.pop_first().unwrap();
    assert!(sent.is_empty(), "also played {sent:?}");
    assert_eq!(played, (Bus::Kcan, CanId::new(0x5F0)));
    // The last few may still be on their way back from the hub.
    assert!(values.len() > 90, "only {} came back", values.len());
    assert!(values.iter().map(|(_, n)| *n).eq(0..values.len() as u8));
    let took = values.last().unwrap().0 - values[0].0;
    let recorded = (values.len() as u64 - 1) * 20_000;
    assert!(took.abs_diff(recorded) < 500_000, "{took} µs");
}

#[tokio::test]
async fn playing_ends_when_told_to_and_with_its_access() {
    let engine = ready(&folder_with_a_recording()).await;
    engine.run(play()).await.unwrap();
    engine.run(Command::StopPlaying).await.unwrap();
    assert!(engine.state().borrow().playing.is_none());

    engine.run(play()).await.unwrap();
    engine.run(access(Access::Listen)).await.unwrap();
    until(&engine, |state| state.playing.is_none()).await;
    let refused = engine.run(play()).await;
    assert!(matches!(refused, Err(CommandError::Failed(_))));
}

#[tokio::test]
async fn playing_ends_when_another_laptop_takes_the_bus() {
    let address = hub().await;
    let engine = connected_in(&folder_with_a_recording(), &address).await;
    let other = connected_in(&project_folder(), &address).await;
    let mine = |engine: &Engine| {
        engine
            .state()
            .borrow()
            .may_send(Bus::Kcan, CanId::new(0x5F0))
    };
    engine.run(access(Access::Car)).await.unwrap();
    until(&engine, |_| mine(&engine)).await;
    engine.run(play()).await.unwrap();

    other.run(access(Access::Listen)).await.unwrap();
    other.run(access(Access::Car)).await.unwrap();
    until(&other, |_| mine(&other)).await;
    until(&engine, |state| {
        state.access(Bus::Kcan) == Access::Car && state.playing.is_none()
    })
    .await;
    let refused = engine.run(play()).await;
    assert!(matches!(refused, Err(CommandError::Failed(_))));
}

#[tokio::test]
async fn only_a_person_plays_and_never_to_a_car() {
    let root = folder_with_a_recording();
    let engine = ready(&root).await;
    let refused = engine.for_agent().run(play()).await;
    assert!(matches!(refused, Err(CommandError::NotAllowed(_))));
    drop(engine);

    let (buses, received) = Simulated::start();
    let car = hub_as(HubRole::Car, buses, received).await;
    let engine = connected_in(&folder_with_a_recording(), &car).await;
    engine.run(access(Access::Car)).await.unwrap();
    until(&engine, |state| state.access(Bus::Kcan) == Access::Car).await;
    let refused = engine.run(play()).await;
    assert!(matches!(refused, Err(CommandError::Failed(_))));
}
