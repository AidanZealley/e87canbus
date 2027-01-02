//! What a person and an agent can each do in an investigation.

mod common;

use std::time::Duration;

use cancraft_core::can::{Access, Bus, Frame};
use cancraft_core::hub::RepeatingFrame;
use cancraft_core::module::Value;
use cancraft_core::module::uds::ModuleAddress;
use cancraft_engine::narrow::Expects;
use cancraft_engine::{
    Author, Command, CommandError, Countdown, Done, Engine, EntryNumber, Investigation, Lasted,
    ModuleRequest, What,
};
use common::{bus, connected, engine, frame, hub, until};

fn start(title: &str) -> Command {
    Command::StartInvestigation {
        title: title.into(),
        goal: "find the DTC button".into(),
    }
}

fn mark(ask: Option<EntryNumber>, ongoing: bool) -> Command {
    Command::Mark {
        label: "held DTC".into(),
        ask,
        ongoing,
    }
}

fn ask(frames: Vec<Frame>) -> Command {
    Command::Ask {
        text: "Hold the DTC button, three times".into(),
        frames,
        expects: None,
        why: String::new(),
        countdown: None,
    }
}

fn answer(entry: EntryNumber, yes: bool) -> Command {
    Command::Answer {
        entry,
        yes,
        text: String::new(),
    }
}

fn open(engine: &Engine) -> Investigation {
    let state = engine.state().borrow().clone();
    state
        .investigation
        .clone()
        .expect("an investigation should be open")
}

fn refused(result: Result<Done, CommandError>) -> String {
    match result {
        Err(CommandError::NotAllowed(reason)) => reason,
        other => panic!("expected a refusal, not {other:?}"),
    }
}

#[tokio::test]
async fn a_person_and_an_agent_share_one_investigation() {
    let person = engine();
    let agent = person.for_agent();

    assert_eq!(
        agent.run(ask(vec![])).await,
        Err(CommandError::NoInvestigation)
    );
    agent.run(start("DTC button!")).await.unwrap();
    assert!(person.run(start("Another")).await.is_err());

    assert_eq!(agent.run(ask(vec![])).await, Ok(Done::Added(2)));
    assert_eq!(person.run(mark(Some(2), true)).await, Ok(Done::Added(3)));
    assert_eq!(open(&agent).unanswered().count(), 1);
    person.run(Command::EndMark { entry: 3 }).await.unwrap();
    assert!(person.run(Command::EndMark { entry: 3 }).await.is_err());
    assert!(person.run(mark(Some(3), false)).await.is_err());
    person.run(answer(2, true)).await.unwrap();
    assert!(person.run(answer(2, false)).await.is_err());
    person.run(mark(None, true)).await.unwrap();

    let investigation = open(&agent);
    assert!(investigation.info.name.ends_with("-dtc-button"));
    assert_eq!(investigation.unanswered().count(), 0);
    let authors: Vec<Author> = investigation.entries.iter().map(|entry| entry.by).collect();
    let person_and_agent = [Author::Agent, Author::Person, Author::Person];
    assert_eq!(authors[0], Author::Engine);
    assert_eq!(authors[1..], person_and_agent);
    let What::Marker {
        ask: Some(2),
        lasted: Lasted::Until(until_us),
        ..
    } = investigation.entry(3).unwrap().what
    else {
        panic!("not a finished marker: {:?}", investigation.entry(3));
    };
    assert!(until_us >= investigation.entry(3).unwrap().at_us);

    person.run(Command::EndInvestigation).await.unwrap();
    agent.run(start("DTC button")).await.unwrap();
    let state = person.state().borrow().clone();
    assert!(state.investigations[0].name.ends_with("-dtc-button-2"));
    assert!(state.investigations[1].ended_us.is_some());
}

#[tokio::test]
async fn an_agent_sends_only_what_a_person_approved_and_only_with_access() {
    let person = connected(&hub().await).await;
    let agent = person.for_agent();
    let wanted = frame(Bus::Kcan, 0x711, "0322F197");
    let similar = frame(Bus::Kcan, 0x711, "0322F198");
    let send = |frame: Frame| Command::Send {
        frames: vec![frame],
    };
    let access = |access| Command::SetAccess {
        bus: Bus::Kcan,
        access,
    };
    let at = |wanted| {
        until(&person, move |state| {
            bus(state, Bus::Kcan).unwrap().access == wanted
        })
    };

    let reason = refused(agent.run(access(Access::Modules)).await);
    assert!(reason.contains("only a person"), "{reason}");
    person.run(access(Access::Modules)).await.unwrap();
    at(Access::Modules).await;

    // Nothing is approved without an investigation, or by asking, or by the agent itself.
    refused(agent.run(send(wanted)).await);
    agent.run(start("Talk to the pad")).await.unwrap();
    assert_eq!(agent.run(ask(vec![wanted])).await, Ok(Done::Added(2)));
    refused(agent.run(send(wanted)).await);
    refused(agent.run(answer(2, true)).await);
    let approve = Command::Approve {
        frames: vec![wanted],
    };
    refused(agent.run(approve).await);

    person.run(answer(2, true)).await.unwrap();
    agent.run(send(wanted)).await.unwrap();
    until(&person, |state| bus(state, Bus::Kcan).unwrap().sent == 1).await;
    refused(agent.run(send(similar)).await);

    // An agent may always make things safer, and approval is not enough without access.
    agent.run(access(Access::Listen)).await.unwrap();
    at(Access::Listen).await;
    refused(agent.run(send(wanted)).await);

    // Approval ends with the investigation.
    person.run(access(Access::Modules)).await.unwrap();
    at(Access::Modules).await;
    person.run(Command::EndInvestigation).await.unwrap();
    person.run(start("Next")).await.unwrap();
    refused(agent.run(send(wanted)).await);

    let read_only = frame(Bus::Fcan, 0x0C4, "00");
    assert!(agent.run(ask(vec![read_only])).await.is_err());
}

#[tokio::test]
async fn an_agent_may_look_at_a_module_but_not_change_it() {
    let person = engine();
    let agent = person.for_agent();
    let nobody = ModuleAddress::Usb("nowhere".into());
    let ask = |request| Command::Module {
        address: nobody.clone(),
        request,
    };
    let looks = [
        ModuleRequest::Identify,
        ModuleRequest::ReadSettings,
        ModuleRequest::ReadReadings,
    ];
    let changes = [
        ModuleRequest::Try {
            id: 1,
            value: Value::Toggle(true),
        },
        ModuleRequest::SetAccess {
            access: Access::Listen,
        },
        ModuleRequest::Save,
        ModuleRequest::Revert,
        ModuleRequest::Defaults,
        ModuleRequest::Restart,
        ModuleRequest::Install {
            module: "button-pad".into(),
        },
    ];
    // Reaching the missing module shows that the request itself was allowed.
    let allowed = Err(CommandError::NoModule(nobody.clone()));
    for request in looks {
        assert_eq!(agent.run(ask(request)).await, allowed);
    }
    for request in changes {
        refused(agent.run(ask(request.clone())).await);
        assert_eq!(person.run(ask(request)).await, allowed);
    }
    // Opening a USB port can restart the board on the other end.
    refused(agent.run(Command::UseUsb { on: true }).await);
}

#[tokio::test]
async fn an_agents_repeats_last_only_as_long_as_their_approval_and_access() {
    let person = connected(&hub().await).await;
    let agent = person.for_agent();
    let (ping, pong) = (frame(Bus::Kcan, 0x711, "01"), frame(Bus::Kcan, 0x711, "02"));
    let repeat = |frame| Command::SetRepeating {
        frames: vec![RepeatingFrame {
            frame,
            every_ms: 20,
        }],
    };
    let access = |access| Command::SetAccess {
        bus: Bus::Kcan,
        access,
    };
    let approve = |frames| Command::Approve { frames };
    let sending = async || {
        let sent = || {
            let trace = person.trace();
            let row = trace.borrow().rows.get(&(Bus::Kcan, ping.id)).copied();
            row.map_or(0, |row| row.count)
        };
        // Long enough for what was already on its way to arrive.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let before = sent();
        tokio::time::sleep(Duration::from_millis(200)).await;
        sent() > before
    };
    let at = |wanted| until(&person, move |state| state.access(Bus::Kcan) == wanted);

    person.run(start("Repeat")).await.unwrap();
    person.run(access(Access::Modules)).await.unwrap();
    at(Access::Modules).await;
    refused(agent.run(repeat(ping)).await);
    let noted = |what: &What| matches!(what, What::Note { text } if text.contains("Modules"));
    until(&person, move |state| {
        let investigation = state.investigation.as_ref().unwrap();
        investigation.entries.iter().any(|entry| noted(&entry.what))
    })
    .await;
    person.run(approve(vec![ping, pong])).await.unwrap();
    for handle in [&person, &agent] {
        let frames = vec![RepeatingFrame {
            frame: ping,
            every_ms: 1,
        }];
        let too_fast = handle.run(Command::SetRepeating { frames }).await;
        assert!(matches!(too_fast, Err(CommandError::Failed(_))));
        let state = person.state().borrow().clone();
        let approved = &state.investigation.as_ref().unwrap().approved;
        assert!(state.repeating.is_empty() && approved.iter().all(|it| it.every_ms.is_none()));
    }
    agent.run(repeat(ping)).await.unwrap();
    assert!(sending().await);

    // Approving something else as well leaves it running. Dropping the approval stops it.
    person.run(approve(vec![ping])).await.unwrap();
    assert!(sending().await);
    person.run(approve(vec![pong])).await.unwrap();
    assert!(!sending().await);

    agent.run(repeat(pong)).await.unwrap();
    assert!(sending().await);
    person.run(access(Access::Listen)).await.unwrap();
    at(Access::Listen).await;
    person.run(access(Access::Modules)).await.unwrap();
    at(Access::Modules).await;
    assert!(!sending().await, "it came back with access");

    agent.run(repeat(pong)).await.unwrap();
    assert!(sending().await);
    person.run(Command::EndInvestigation).await.unwrap();
    assert!(!sending().await, "it outlived the investigation");
}

#[tokio::test]
async fn nothing_repeats_while_another_laptop_has_the_bus() {
    let address = hub().await;
    let (person, other) = (connected(&address).await, connected(&address).await);
    let agent = person.for_agent();
    let ping = frame(Bus::Kcan, 0x711, "01");
    let repeat = || Command::SetRepeating {
        frames: vec![RepeatingFrame {
            frame: ping,
            every_ms: 20,
        }],
    };
    let access = |access| Command::SetAccess {
        bus: Bus::Kcan,
        access,
    };
    let repeats = || {
        let state = person.state().borrow().clone();
        let mut approved = state.investigation.iter().flat_map(|it| &it.approved);
        approved.any(|it| it.every_ms.is_some()) || !state.repeating.is_empty()
    };
    person.run(start("Repeat")).await.unwrap();
    let frames = vec![ping];
    person.run(Command::Approve { frames }).await.unwrap();

    person.run(access(Access::Modules)).await.unwrap();
    until(&person, |it| it.may_send(Bus::Kcan, ping.id)).await;
    agent.run(repeat()).await.unwrap();
    assert!(repeats());

    // The other laptop takes the bus, at the same level.
    other.run(access(Access::Listen)).await.unwrap();
    other.run(access(Access::Modules)).await.unwrap();
    until(&other, |it| it.may_send(Bus::Kcan, ping.id)).await;
    until(&person, |it| {
        it.access(Bus::Kcan) == Access::Modules && !it.may_send(Bus::Kcan, ping.id)
    })
    .await;
    assert!(!repeats(), "shown as repeating when the hub stopped it");

    let reason = refused(agent.run(repeat()).await);
    assert!(reason.contains("another computer"), "{reason}");
    assert!(matches!(
        person.run(repeat()).await,
        Err(CommandError::Failed(_))
    ));
    assert!(!repeats());
    // Nor was anything sent for the hub to refuse.
    assert_eq!(person.state().borrow().refusal, None);
}

#[tokio::test]
async fn a_person_and_an_agent_never_repeat_the_same_message() {
    let person = connected(&hub().await).await;
    let agent = person.for_agent();
    let (ping, pong) = (frame(Bus::Kcan, 0x711, "01"), frame(Bus::Kcan, 0x711, "02"));
    let repeat = |frames: Vec<Frame>| {
        let every_ms = 20;
        let frames = frames.into_iter();
        let frames = frames.map(|frame| RepeatingFrame { frame, every_ms });
        let frames = frames.collect();
        Command::SetRepeating { frames }
    };
    let failed = |result| match result {
        Err(CommandError::Failed(reason)) => reason,
        other => panic!("expected a failure, not {other:?}"),
    };
    let (bus, access) = (Bus::Kcan, Access::Modules);
    person
        .run(Command::SetAccess { bus, access })
        .await
        .unwrap();
    until(&person, |it| it.may_send(Bus::Kcan, ping.id)).await;
    person.run(start("Repeat")).await.unwrap();
    let frames = vec![ping];
    person.run(Command::Approve { frames }).await.unwrap();

    person.run(repeat(vec![pong])).await.unwrap();
    let reason = failed(agent.run(repeat(vec![ping])).await);
    assert_eq!(reason, "the person is already repeating 0x711");
    // Their own can be changed.
    person.run(repeat(vec![ping])).await.unwrap();
    person.run(repeat(vec![])).await.unwrap();

    agent.run(repeat(vec![ping])).await.unwrap();
    let reason = failed(person.run(repeat(vec![pong])).await);
    assert_eq!(reason, "an agent is already repeating 0x711");
    agent.run(repeat(vec![])).await.unwrap();
    person.run(repeat(vec![pong])).await.unwrap();
}

fn led(times: u32) -> Command {
    Command::Ask {
        text: "Hold the DTC button".into(),
        frames: vec![],
        expects: Some(Expects::Change),
        why: "It should change every time".into(),
        countdown: Some(Countdown::Hold {
            times,
            hold_ms: 500,
        }),
    }
}

/// Every marker, by the request it is a try at.
fn tries(investigation: &Investigation) -> Vec<(EntryNumber, Lasted)> {
    let entries = investigation.entries.iter();
    entries
        .filter_map(|entry| match entry.what {
            What::Marker {
                ask: Some(ask),
                lasted,
                ..
            } => Some((ask, lasted)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_countdown_marks_every_try_and_can_be_done_again() {
    let person = connected(&hub().await).await;
    let agent = person.for_agent();
    agent.run(start("DTC button")).await.unwrap();
    let Ok(Done::Added(request)) = agent.run(led(1)).await else {
        panic!("not added");
    };
    let begin = Command::StartCountdown { entry: request };
    refused(agent.run(begin.clone()).await);

    // Stopping leaves nothing behind.
    person.run(begin.clone()).await.unwrap();
    assert!(person.run(begin.clone()).await.is_err());
    assert!(person.run(mark(None, true)).await.is_err());
    person.run(Command::StopCountdown).await.unwrap();
    assert!(tries(&open(&person)).is_empty());
    assert_eq!(open(&person).unanswered().count(), 1);

    person.run(begin.clone()).await.unwrap();
    let started_us = person.state().borrow().counting.unwrap().started_us;
    let state = until(&person, |state| state.counting.is_none()).await;
    let investigation = state.investigation.clone().unwrap();
    assert_eq!(investigation.unanswered().count(), 0);
    let marked = tries(&investigation);
    assert_eq!(marked, [(request, Lasted::Until(started_us + 3_500_000))]);
    // The agent is told of it even if it has said something meanwhile.
    let news = investigation.news(started_us + 3_600_000);
    assert!(news.iter().any(|(_, entry)| entry.number == request));
    assert!(person.run(begin).await.is_err());

    let again = Command::Again { entry: request };
    refused(agent.run(again.clone()).await);
    let Ok(Done::Added(second)) = person.run(again.clone()).await else {
        panic!("not added");
    };
    let investigation = open(&person);
    let What::Ask { answer, .. } = &investigation.entry(request).unwrap().what else {
        panic!("not a request");
    };
    assert!(!answer.as_ref().unwrap().yes);
    let asked: Vec<EntryNumber> = investigation.unanswered().map(|it| it.number).collect();
    assert_eq!(asked, [second]);
    let test = investigation.test_of(second);
    assert_eq!(test, Some((Expects::Change, "It should change every time")));
    assert!(investigation.countdown(second).is_some());
    // It is not done yet, so it cannot have gone wrong.
    assert!(person.run(Command::Again { entry: second }).await.is_err());
}

#[tokio::test]
async fn a_countdown_ends_with_whatever_it_depends_on() {
    let person = connected(&hub().await).await;
    let begin = async || {
        let Ok(Done::Added(entry)) = person.run(led(3)).await else {
            panic!("not added");
        };
        let begin = Command::StartCountdown { entry };
        person.run(begin).await.unwrap();
        entry
    };
    person.run(start("One")).await.unwrap();
    let request = begin().await;
    person.run(answer(request, false)).await.unwrap();
    until(&person, |state| state.counting.is_none()).await;

    begin().await;
    person.run(Command::EndInvestigation).await.unwrap();
    until(&person, |state| state.counting.is_none()).await;

    person.run(start("Two")).await.unwrap();
    let request = begin().await;
    person.run(Command::Disconnect).await.unwrap();
    until(&person, |state| state.counting.is_none()).await;
    assert!(tries(&open(&person)).is_empty());
    let begin = Command::StartCountdown { entry: request };
    assert_eq!(person.run(begin).await, Err(CommandError::NotConnected));
}

#[tokio::test]
async fn an_ended_investigation_is_added_to_but_nothing_more_is_tried() {
    let person = connected(&hub().await).await;
    let agent = person.for_agent();
    let wanted = frame(Bus::Kcan, 0x711, "0322F197");
    person.run(start("One")).await.unwrap();
    let one = open(&person).info.name;
    person.run(mark(None, false)).await.unwrap();
    agent.run(ask(vec![wanted])).await.unwrap();
    person.run(answer(3, true)).await.unwrap();
    agent.run(ask(vec![])).await.unwrap();
    assert!(open(&person).has_approved(&wanted));

    let reopen = |name: &str| Command::Reopen {
        investigation: name.into(),
    };
    // Not over one that is being recorded, and only what exists.
    assert!(agent.run(reopen(&one)).await.is_err());
    person.run(Command::EndInvestigation).await.unwrap();
    assert!(agent.run(reopen("../car")).await.is_err());
    agent.run(reopen(&one)).await.unwrap();

    let before = open(&person);
    assert!(!before.is_recording());
    assert!(!before.has_approved(&wanted));
    // The request from back then can no longer be done.
    assert_eq!(before.unanswered().count(), 0);

    for refused in [
        mark(None, true),
        ask(vec![wanted]),
        led(1),
        Command::Approve {
            frames: vec![wanted],
        },
        Command::Again { entry: 3 },
    ] {
        assert!(person.run(refused.clone()).await.is_err(), "{refused:?}");
    }
    let test = Command::Test {
        expects: Expects::Change,
        of: vec![2],
        why: String::new(),
    };
    agent.run(test).await.unwrap();
    agent.run(ask(vec![])).await.unwrap();
    assert_eq!(open(&person).unanswered().count(), 1);
    // Traffic is still heard, and none of it ends up here.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(open(&person).frames, before.frames);
    assert_eq!(open(&person).info.ended_us, before.info.ended_us);

    // Starting another closes it by itself.
    person.run(start("Two")).await.unwrap();
    assert!(open(&person).is_recording());
    let state = person.state().borrow().clone();
    assert_eq!(state.investigations[1].ended_us, before.info.ended_us);
}

#[tokio::test]
async fn one_that_was_cut_short_ends_where_its_recording_did() {
    let root = common::project_folder();
    let address = hub().await;
    let person = common::connected_in(&root, &address).await;
    person.run(start("Crash")).await.unwrap();
    until(&person, |state| {
        state.investigation.as_ref().is_some_and(|it| it.frames > 0)
    })
    .await;
    let name = open(&person).info.name;
    person.run(Command::EndInvestigation).await.unwrap();
    // As a crash would have left it.
    let file = root
        .join("investigations")
        .join(&name)
        .join("investigation.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let lines = text.lines().filter(|line| !line.starts_with("ended_us"));
    std::fs::write(&file, lines.collect::<Vec<_>>().join("\n")).unwrap();

    let investigation = name;
    person.run(Command::Reopen { investigation }).await.unwrap();
    let info = open(&person).info;
    let ended_us = info.ended_us.unwrap();
    assert!(ended_us >= info.started_us && ended_us <= cancraft_engine::now_us());
}
