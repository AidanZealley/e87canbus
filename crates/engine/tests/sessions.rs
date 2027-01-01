//! What a person and an agent can each do in a session.

mod common;

use common::{bus, connected, frame, hub, repository, until};
use e87_core::can::{Access, Bus, Frame};
use e87_core::module::Value;
use e87_core::module::uds::ModuleAddress;
use e87_engine::{
    Author, Command, CommandError, Done, Engine, EntryNumber, Lasted, ModuleRequest, Project,
    Session, What,
};

fn start(title: &str) -> Command {
    Command::StartSession {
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
    }
}

fn answer(entry: EntryNumber, yes: bool) -> Command {
    Command::Answer {
        entry,
        yes,
        text: String::new(),
    }
}

fn open(engine: &Engine) -> Session {
    let state = engine.state().borrow().clone();
    state.session.clone().expect("a session should be open")
}

fn refused(result: Result<Done, CommandError>) -> String {
    match result {
        Err(CommandError::NotAllowed(reason)) => reason,
        other => panic!("expected a refusal, not {other:?}"),
    }
}

#[tokio::test]
async fn a_person_and_an_agent_share_one_session() {
    let person = Engine::start(Project::open(repository()).unwrap());
    let agent = person.for_agent();

    assert_eq!(agent.run(ask(vec![])).await, Err(CommandError::NoSession));
    agent.run(start("DTC button!")).await.unwrap();
    assert!(person.run(start("Another")).await.is_err());

    assert_eq!(agent.run(ask(vec![])).await, Ok(Done::Added(1)));
    assert_eq!(person.run(mark(Some(1), true)).await, Ok(Done::Added(2)));
    assert_eq!(open(&agent).unanswered().count(), 1);
    person.run(Command::EndMark { entry: 2 }).await.unwrap();
    assert!(person.run(Command::EndMark { entry: 2 }).await.is_err());
    assert!(person.run(mark(Some(2), false)).await.is_err());
    person.run(answer(1, true)).await.unwrap();
    assert!(person.run(answer(1, false)).await.is_err());
    person.run(mark(None, true)).await.unwrap();

    let session = open(&agent);
    assert!(session.info.name.ends_with("-dtc-button"));
    assert_eq!(session.unanswered().count(), 0);
    let authors: Vec<Author> = session.entries.iter().map(|entry| entry.by).collect();
    assert_eq!(authors, [Author::Agent, Author::Person, Author::Person]);
    let What::Marker {
        ask: Some(1),
        lasted: Lasted::Until(until_us),
        ..
    } = session.entry(2).unwrap().what
    else {
        panic!("not a finished marker: {:?}", session.entry(2));
    };
    assert!(until_us >= session.entry(2).unwrap().at_us);

    person.run(Command::EndSession).await.unwrap();
    agent.run(start("DTC button")).await.unwrap();
    let state = person.state().borrow().clone();
    assert!(state.sessions[0].name.ends_with("-dtc-button-2"));
    assert!(state.sessions[1].ended_us.is_some());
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

    // Nothing is approved without a session, or by asking, or by the agent itself.
    refused(agent.run(send(wanted)).await);
    agent.run(start("Talk to the pad")).await.unwrap();
    assert_eq!(agent.run(ask(vec![wanted])).await, Ok(Done::Added(1)));
    refused(agent.run(send(wanted)).await);
    refused(agent.run(answer(1, true)).await);
    let approve = Command::Approve {
        frames: vec![wanted],
    };
    refused(agent.run(approve).await);

    person.run(answer(1, true)).await.unwrap();
    agent.run(send(wanted)).await.unwrap();
    until(&person, |state| bus(state, Bus::Kcan).unwrap().sent == 1).await;
    refused(agent.run(send(similar)).await);

    // An agent may always make things safer, and approval is not enough without access.
    agent.run(access(Access::Listen)).await.unwrap();
    at(Access::Listen).await;
    refused(agent.run(send(wanted)).await);

    // Approval ends with the session.
    person.run(access(Access::Modules)).await.unwrap();
    at(Access::Modules).await;
    person.run(Command::EndSession).await.unwrap();
    person.run(start("Next")).await.unwrap();
    refused(agent.run(send(wanted)).await);

    let read_only = frame(Bus::Fcan, 0x0C4, "00");
    assert!(agent.run(ask(vec![read_only])).await.is_err());
}

#[tokio::test]
async fn an_agent_may_look_at_a_module_but_not_change_it() {
    let person = Engine::start(Project::open(repository()).unwrap());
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
