//! What an investigation leaves on disk.

mod common;

use std::fs;
use std::path::Path;
use std::time::Duration;

use cancraft_core::can::{Access, Bus, Frame, TimedFrame};
use cancraft_core::candump::parse_line;
use cancraft_core::hub::Link;
use cancraft_engine::{Author, Command, Engine, Investigation, Project, What};
use cancraft_hub::buses::{Buses, Health};
use common::{connected_in, frame, hub, hub_with, project_folder, until};
use tokio::sync::mpsc;

fn start() -> Command {
    Command::StartInvestigation {
        title: "Quiet car".into(),
        goal: String::new(),
    }
}

fn investigation_folder(root: &Path) -> std::path::PathBuf {
    let investigations = fs::read_dir(root.join("investigations")).unwrap();
    investigations
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_dir())
        .expect("there should be an investigation folder")
}

fn saved(root: &Path) -> Investigation {
    let text = fs::read_to_string(investigation_folder(root).join("investigation.toml")).unwrap();
    toml::from_str(&text).unwrap()
}

fn saved_frames(root: &Path) -> Vec<TimedFrame> {
    let text = fs::read_to_string(investigation_folder(root).join("frames.log")).unwrap();
    text.lines().map(|line| parse_line(line).unwrap()).collect()
}

#[tokio::test]
async fn a_investigation_is_usable_while_open_and_complete_once_closed() {
    let root = project_folder();
    let engine = connected_in(&root, &hub().await).await;
    engine.run(start()).await.unwrap();
    engine
        .run(Command::Note {
            text: "Ignition on".into(),
        })
        .await
        .unwrap();
    until(&engine, |state| {
        state
            .investigation
            .as_ref()
            .is_some_and(|it| it.frames > 100)
    })
    .await;

    // What a crash at this moment would leave.
    let open = saved(&root);
    assert_eq!(open.info.ended_us, None);
    assert_eq!(open.entries.len(), 2);
    assert!(saved_frames(&root).len() > 100);

    assert!(Project::open(&root).is_err(), "two engines share the files");
    drop(engine);
    let project = loop {
        match Project::open(&root) {
            Ok(project) => break project,
            Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
        }
    };
    let closed = saved(&root);
    let frames = saved_frames(&root);
    assert!(closed.info.ended_us.is_some());
    assert_eq!((closed.frames, closed.lost), (frames.len() as u64, 0));
    assert!(frames.is_sorted_by_key(|frame| frame.at_us));

    let reopened = Engine::start(project);
    assert_eq!(reopened.state().borrow().investigations, [closed.info]);
}

/// The most the three buses can carry together is about 9,000 frames a second.
#[tokio::test]
async fn full_load_is_recorded_without_loss() {
    let root = project_folder();
    let (frames, received) = mpsc::channel(4096);
    let address = hub_with(Struggling { dropped: None }, received).await;
    let engine = connected_in(&root, &address).await;
    engine.run(start()).await.unwrap();

    const SECOND: u32 = 9_000;
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    for number in 0..SECOND {
        if number % (SECOND / 100) == 0 {
            tick.tick().await;
        }
        let frame = TimedFrame {
            at_us: u64::from(number),
            frame: frame(Bus::Ptcan, 0x0A8, &format!("{number:08X}00000000")),
            sent: false,
        };
        frames.send(frame).await.unwrap();
    }
    until(&engine, |state| {
        state.investigation.as_ref().unwrap().frames == u64::from(SECOND)
    })
    .await;
    assert_eq!(saved_frames(&root).len(), SECOND as usize);
}

/// A hub that, when given a count to start from, drops 3 PT-CAN frames every status.
struct Struggling {
    dropped: Option<u64>,
}

impl Buses for Struggling {
    fn set_access(&mut self, _: Bus, _: Access) -> Result<(), String> {
        Ok(())
    }

    fn send(&mut self, _: Frame) -> Result<(), String> {
        Ok(())
    }

    fn health(&mut self, bus: Bus) -> Health {
        let dropped = self.dropped.as_mut().filter(|_| bus == Bus::Ptcan);
        Health {
            link: Link::Up,
            errors: 0,
            dropped: dropped.map_or(0, |total| {
                *total += 3;
                *total
            }),
        }
    }
}

#[tokio::test]
async fn lost_frames_are_counted_and_noted_once() {
    let root = project_folder();
    let (_frames, received) = mpsc::channel(1);
    let address = hub_with(Struggling { dropped: Some(50) }, received).await;
    let engine = connected_in(&root, &address).await;
    engine.run(start()).await.unwrap();
    let state = until(&engine, |state| {
        state.investigation.as_ref().is_some_and(|it| it.lost >= 6)
    })
    .await;
    let investigation = state.investigation.clone().unwrap();
    assert!(
        investigation.lost < 50,
        "counted losses from before the investigation"
    );
    let losses = investigation.entries.iter().filter(|entry| {
        entry.by == Author::Engine
            && matches!(&entry.what, What::Note { text } if text.contains("losing frames on PT-CAN"))
    });
    assert_eq!(losses.count(), 1);
    engine.run(Command::EndInvestigation).await.unwrap();
    assert!(saved(&root).lost >= 6);
}
