//! A whole investigation: an agent using only `cancraft`, a person at the app, and a car with a
//! button.

#[path = "../../engine/tests/common/mod.rs"]
mod common;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cancraft_core::can::{Access, Bus, Frame, TimedFrame};
use cancraft_core::fake_car::{Answer, Control};
use cancraft_core::hub::{HubRole, Link};
use cancraft_engine::{Command, Done, Engine, Project, State, now_us};
use cancraft_hub::buses::{Buses, Health, Received};
use cancraft_hub::simulated::Simulated;
use common::{connected_in, hub_as, hub_with, project_folder, until};
use tokio::sync::mpsc;

/// Runs `cancraft` in the project folder. Returns what it printed, or its error.
async fn cancraft(root: &Path, arguments: &[&str]) -> Result<String, String> {
    cancraft_reading(root, arguments, "").await
}

/// The same, with something for it to read.
async fn cancraft_reading(root: &Path, arguments: &[&str], text: &str) -> Result<String, String> {
    let input = root.join(format!("{}.txt", arguments[0]));
    std::fs::write(&input, text).unwrap();
    let input = std::fs::File::open(input).unwrap();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_cancraft"));
    command.current_dir(root).args(arguments).stdin(input);
    let output = tokio::task::spawn_blocking(move || command.output().unwrap())
        .await
        .unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    if output.status.success() {
        Ok(text(output.stdout))
    } else {
        Err(text(output.stderr))
    }
}

/// A car whose DTC button is `pressed`, among ids with counters and checksums.
struct Car;

impl Car {
    fn start(pressed: Arc<AtomicBool>) -> (Self, Received) {
        let (frames, received) = mpsc::channel(4096);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(10));
            for step in 0..=u64::MAX {
                tick.tick().await;
                let send = |bus, id, data: &[u8]| {
                    let data: String = data.iter().map(|byte| format!("{byte:02X}")).collect();
                    let _ = frames.try_send(TimedFrame {
                        at_us: now_us(),
                        frame: common::frame(bus, id, &data),
                        sent: false,
                    });
                };
                for id in 0..20_u16 {
                    let counter = (step % 15) as u8;
                    // Quick, so that no bit of it can turn over just once at every press.
                    let wander = ((step as f64 / 8.0 + f64::from(id)).sin() * 90.0) as i8 as u8;
                    let sum = counter ^ wander ^ id as u8;
                    send(
                        Bus::ALL[usize::from(id % 3)],
                        0x100 + id,
                        &[counter, wander, 7, sum],
                    );
                }
                if step % 10 == 0 {
                    let button = u8::from(pressed.load(Ordering::Relaxed));
                    send(Bus::Kcan, 0x316, &[0xFC | button, 0xFF]);
                }
            }
        });
        (Self, received)
    }
}

impl Buses for Car {
    fn set_access(&mut self, _: Bus, _: Access) -> Result<(), String> {
        Ok(())
    }

    fn send(&mut self, _: Frame) -> Result<(), String> {
        Ok(())
    }

    fn health(&mut self, _: Bus) -> Health {
        Health {
            link: Link::Up,
            errors: 0,
            dropped: 0,
        }
    }
}

#[tokio::test]
async fn an_agent_and_a_person_find_a_button() {
    let root = project_folder();
    let nothing = cancraft(&root, &["status"]).await.unwrap_err();
    assert!(nothing.contains("open the app"), "{nothing}");

    let pressed = Arc::new(AtomicBool::new(false));
    let (car, received) = Car::start(pressed.clone());
    let person = connected_in(&root, &hub_with(car, received).await).await;
    cancraft(&root, &["start", "Find DTC", "--goal", "Its message"])
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;

    let asking = tokio::spawn({
        let root = root.clone();
        async move {
            cancraft(
                &root,
                &[
                    "ask",
                    "Hold the DTC button, three times",
                    "--expect",
                    "change",
                ],
            )
            .await
        }
    });
    let state = until(&person, |state| {
        state.investigation.as_ref().unwrap().unanswered().count() == 1
    })
    .await;
    let ask = state
        .investigation
        .as_ref()
        .unwrap()
        .unanswered()
        .next()
        .unwrap()
        .number;
    // Anything written meanwhile reaches the agent at once, and the request stays.
    let text = "Which one is that?".into();
    person.run(Command::Note { text }).await.unwrap();
    let asked = asking.await.unwrap().unwrap();
    assert!(asked.contains("note: Which one is that?"), "{asked}");
    assert!(asked.contains("Still waiting"), "{asked}");
    let since = asked.trim_end().rsplit(' ').next().unwrap().to_owned();
    for _ in 0..3 {
        let label = String::new();
        let ask = Some(ask);
        let mark = Command::Mark {
            label,
            ask,
            ongoing: true,
        };
        pressed.store(true, Ordering::Relaxed);
        let Done::Added(entry) = person.run(mark).await.unwrap() else {
            panic!("a marker is an entry");
        };
        tokio::time::sleep(Duration::from_millis(300)).await;
        pressed.store(false, Ordering::Relaxed);
        person.run(Command::EndMark { entry }).await.unwrap();
        tokio::time::sleep(Duration::from_millis(1200)).await;
    }
    let next = ["next", "--since", &since];
    let seen = cancraft(&root, &next).await.unwrap();
    assert_eq!(seen.matches("try at").count(), 3, "{seen}");
    assert!(!seen.contains("Which one"), "told twice: {seen}");
    let since = seen.trim_end().rsplit(' ').next().unwrap().to_owned();
    let waiting = tokio::spawn({
        let root = root.clone();
        async move { cancraft(&root, &["next", "--since", &since]).await }
    });
    let text = "Done".into();
    let answer = Command::Answer {
        entry: ask,
        yes: true,
        text,
    };
    person.run(answer).await.unwrap();
    let answered = waiting.await.unwrap().unwrap();
    assert!(answered.contains("yes Done"), "{answered}");
    assert!(answered.contains("change, 3 (marker 7): 1"), "{answered}");
    assert!(answered.contains("kcan:0x316"), "{answered}");

    let found = cancraft(&root, &["compare"]).await.unwrap();
    assert_eq!(found.matches("otherwise)").count(), 1, "{found}");
    assert!(found.contains("kcan:0x316"), "{found}");
    assert!(
        found.contains("byte 0 mask 01: 00→01→00, 00→01→00, 00→01→00"),
        "{found}"
    );
    let ask = ask.to_string();
    let history = ["history", "kcan:0x316", "--entries", &ask];
    let history = cancraft(&root, &history).await.unwrap();
    assert!(history.contains("6 changes in"), "{history}");

    // What it learns reaches the person's screen and the file.
    cancraft(&root, &["highlight", "kcan:0x316"]).await.unwrap();
    until(&person, |state| state.highlights.len() == 1).await;
    cancraft(&root, &["finding", "Bit 0", "--id", "kcan:0x316"])
        .await
        .unwrap();
    let log = cancraft(&root, &["log"]).await.unwrap();
    assert!(log.contains("agent finding: Bit 0 kcan:0x316"), "{log}");

    // And can become something for a button to do, if the person agrees.
    let copied = cancraft(&root, &["function", "copy", "kcan:0x316"]);
    let copied = copied.await.unwrap();
    assert!(copied.contains("FDFF"), "{copied}");
    let proposing = tokio::spawn({
        let (root, copied) = (root.clone(), copied.clone());
        let propose = ["function", "propose", "Press DTC from the pad"];
        async move { cancraft_reading(&root, &propose, &copied).await }
    });
    let waiting = |state: &State| {
        let open = state.investigation.as_ref().unwrap();
        open.unanswered().next().map(|entry| entry.number)
    };
    let state = until(&person, |state| waiting(state).is_some()).await;
    let answer = Command::Answer {
        entry: waiting(&state).unwrap(),
        yes: true,
        text: String::new(),
    };
    person.run(answer).await.unwrap();
    let answered = proposing.await.unwrap().unwrap();
    assert!(answered.contains("-> yes"), "{answered}");
    let functions = cancraft(&root, &["function", "list"]).await.unwrap();
    assert!(functions.contains("dtc-button likely"), "{functions}");

    let refused = cancraft(&root, &["send", "kcan:711#00"]).await.unwrap_err();
    assert!(refused.contains("has not been approved"), "{refused}");

    // And it can all be gone through again later.
    cancraft(&root, &["end"]).await.unwrap();
    cancraft(&root, &["reopen"]).await.unwrap();
    let status = cancraft(&root, &["status"]).await.unwrap();
    assert!(status.contains("reopened"), "{status}");
    let log = cancraft(&root, &["move", "7", "--by", "-1.5"]).await;
    log.unwrap();
    let narrowed = cancraft(&root, &["narrow"]).await.unwrap();
    assert!(narrowed.contains("change, 3 (marker 7): 0"), "{narrowed}");
    cancraft(&root, &["move", "7", "--by", "1.5"])
        .await
        .unwrap();
    let narrowed = cancraft(&root, &["narrow"]).await.unwrap();
    assert!(narrowed.contains("change, 3 (marker 7): 1"), "{narrowed}");
    let log = cancraft(&root, &["log"]).await.unwrap();
    assert!(log.contains("added later agent moved marker 7"), "{log}");
    let at = |at| ["mark", "a door", "--at", at, "--seconds", "1"];
    cancraft(&root, &at("2.5")).await.unwrap();
    assert!(cancraft(&root, &at("900")).await.is_err());
    let log = cancraft(&root, &["log"]).await.unwrap();
    assert!(
        log.contains("+2.50s agent marker \"a door\", 1.0 s"),
        "{log}"
    );
    let refused = cancraft(&root, &["mark", "now"]).await.unwrap_err();
    assert!(refused.contains("has ended"), "{refused}");
    let quiet = cancraft(&root, &["next", "--timeout", "1"]).await;
    assert!(quiet.unwrap_err().contains("nothing yet"));
    let waiting = tokio::spawn({
        let root = root.clone();
        async move { cancraft(&root, &["next"]).await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let text = "Was it the right one?".into();
    person.run(Command::Note { text }).await.unwrap();
    let asked = waiting.await.unwrap().unwrap();
    assert!(asked.contains("added later person note: Was"), "{asked}");
    // A note changes nothing about the search.
    assert!(!asked.contains("kcan:0x316"), "{asked}");
    assert!(!asked.contains("ended the"), "{asked}");
}

/// A practice car must be a fair place to learn, whichever ids it happens to hide things in.
#[tokio::test]
async fn a_button_hidden_in_a_practice_car_can_be_found() {
    let root = project_folder();
    let (cockpit, buses, received) = Simulated::practice(7);
    let person = connected_in(&root, &hub_as(HubRole::Practice, buses, received).await).await;
    cancraft(&root, &["start", "Lock"]).await.unwrap();
    let wait = |ms| tokio::time::sleep(Duration::from_millis(ms));
    wait(4000).await;
    let press = async |control: Control, then_ms| {
        let turn = |to| cockpit.controls.send_modify(|it| it.set(control, to));
        let mark = Command::Mark {
            label: String::new(),
            ask: None,
            ongoing: true,
        };
        let Done::Added(entry) = person.run(mark).await.unwrap() else {
            panic!("a marker is an entry");
        };
        turn(1.);
        wait(600).await;
        turn(0.);
        person.run(Command::EndMark { entry }).await.unwrap();
        wait(then_ms).await;
        entry.to_string()
    };
    let mut right = Vec::new();
    // The key says nothing between presses, and has to have been silent for three seconds for the next
    // to be news. An even beat would let counters that keep the same time look right.
    for then_ms in [3600, 5600, 3600] {
        right.push(press(Control::Lock, then_ms).await);
    }
    let wrong = press(Control::Hazards, 3600).await;
    let mut change = vec!["test", "change"];
    change.extend(right.iter().map(String::as_str));
    cancraft(&root, &change).await.unwrap();
    cancraft(&root, &["test", "no-change", &wrong])
        .await
        .unwrap();
    let again = cancraft(&root, &["test", "quiet", &wrong]).await;
    assert!(again.unwrap_err().contains("already tested"));

    let found = cancraft(&root, &["narrow"]).await.unwrap();
    // What follows from it changes only the first time, as the car is locked already.
    let itself = |it: &&Answer| it.control == Control::Lock && it.itself;
    for answer in cockpit.answers.iter().filter(itself) {
        let id = format!("{}:{}", answer.bus.interface(), answer.id);
        assert!(found.contains(&id), "{id} is not in {found}");
    }
    assert!(found.matches("otherwise)").count() < 8, "{found}");
    assert!(!found.contains("DTC"), "named after the real car: {found}");
}

#[tokio::test]
async fn a_steering_wheel_hidden_in_a_practice_car_can_be_found() {
    let found = follow(Control::Steering, &["Left", "Right", "--from-middle"]).await;
    assert!(found.contains("signed = true"), "{found}");
}

#[tokio::test]
async fn an_accelerator_hidden_in_a_practice_car_can_be_found() {
    follow(Control::Accelerator, &["Released", "Pressed"]).await;
}

/// Someone moves it after a target, a little late and never quite right.
async fn follow(control: Control, between: &[&'static str]) -> String {
    let root = project_folder();
    let (cockpit, buses, received) = Simulated::practice(7);
    let person = connected_in(&root, &hub_as(HubRole::Practice, buses, received).await).await;
    cancraft(&root, &["start", "Dial"]).await.unwrap();
    let asking = tokio::spawn({
        let root = root.clone();
        let ask = ["ask", "Move it", "--expect", "follow", "--seconds", "10"];
        let ask = [ask.as_slice(), &["--between"], between].concat();
        async move { cancraft(&root, &ask).await }
    });
    let asked = until(&person, |state| {
        let open = state.investigation.as_ref();
        open.is_some_and(|it| it.unanswered().next().is_some())
    });
    let asked = asked.await;
    let asked = asked.investigation.as_ref().unwrap();
    let entry = asked.unanswered().next().unwrap().number;
    let plan = asked.countdown(entry).unwrap().clone();
    let by_hand = Command::Mark {
        label: String::new(),
        ask: Some(entry),
        ongoing: false,
    };
    assert!(person.run(by_hand).await.is_err(), "nobody was led");
    person.run(Command::StartCountdown { entry }).await.unwrap();
    let counting = until(&person, |state| state.counting.is_some()).await;
    let started_us = counting.counting.unwrap().started_us;
    let mut shake = 0_f64;
    while let Some(cue) = plan.cue(started_us, now_us()) {
        shake += 0.11;
        let place = plan.target(cue.into_us - 300_000).unwrap() + shake.sin() * 0.03;
        cockpit
            .controls
            .send_modify(|it| it.set(control, place.clamp(0., 1.) as f32));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let told = asking.await.unwrap().unwrap();
    assert!(told.contains("alike"), "{told}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    let found = cancraft(&root, &["narrow"]).await.unwrap();
    let itself = cockpit
        .answers
        .iter()
        .find(|it| it.control == control && it.itself)
        .unwrap();
    let id = format!("{}:{} ", itself.bus.interface(), itself.id);
    assert!(found.contains(&id), "{id} is not in {found}");
    // Others follow it too, such as the engine's speed. Few do so by chance.
    let follows = |line: &&str| {
        let mut answers = cockpit.answers.iter().filter(|it| it.control == control);
        answers.any(|it| line.starts_with(&format!("{}:{} ", it.bus.interface(), it.id)))
    };
    let alike = found.lines().filter(|line| line.contains("alike"));
    assert!(alike.filter(|line| !follows(line)).count() < 3, "{found}");
    found
}

#[tokio::test]
async fn waiting_for_a_change_ignores_what_always_changes() {
    let root = project_folder();
    let pressed = Arc::new(AtomicBool::new(false));
    let (car, received) = Car::start(pressed.clone());
    let person = connected_in(&root, &hub_with(car, received).await).await;
    tokio::time::sleep(Duration::from_secs(1)).await;

    let waiting = tokio::spawn({
        let root = root.clone();
        let wait = ["watch", "kcan:0x316", "kcan:0x102", "--timeout", "5"];
        async move { cancraft(&root, &wait).await }
    });
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert!(!waiting.is_finished(), "a counter is not a change");
    pressed.store(true, Ordering::Relaxed);
    let seen = waiting.await.unwrap().unwrap();
    assert!(seen.starts_with("kcan:0x316 FCFF→FDFF"), "{seen}");
    drop(person);
}

#[tokio::test]
async fn it_works_without_the_app() {
    let root = project_folder();
    let (car, received) = Car::start(Arc::default());
    let address = hub_with(car, received).await;
    // Killed with this test, even one that fails.
    let mut serve = tokio::process::Command::new(env!("CARGO_BIN_EXE_cancraft"))
        .current_dir(&root)
        .args(["serve", "--hub", &address])
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    while Engine::join(&root).await.unwrap().is_none() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(Project::open(&root).is_err(), "two engines share the files");
    cancraft(&root, &["start", "Alone"]).await.unwrap();
    let unheard = cancraft(&root, &["ask", "Press it"]).await.unwrap_err();
    assert!(unheard.contains("nobody can see"), "{unheard}");
    cancraft(&root, &["mark", "pressed", "--seconds", "0.1"])
        .await
        .unwrap();
    cancraft(&root, &["end"]).await.unwrap();
    serve.kill().await.unwrap();

    let investigations = cancraft(&root, &["investigations"]).await.unwrap();
    assert!(investigations.contains("alone"), "{investigations}");
    drop(Project::open(&root).expect("the files should be free again"));
}
