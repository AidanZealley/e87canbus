//! Working through an investigation from both sides: the person in the window, the agent by its
//! handle.

use cancraft_core::can::{Frame, Payload};
use cancraft_engine::narrow::Expects;
use cancraft_engine::{Countdown, Done, EntryNumber, Investigation, Lasted, What};
use gpui_kit::{
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, SharedString, point, px,
};

use super::*;

impl App<'_> {
    fn start_investigation(&mut self) {
        self.press("secondary-3");
        self.run(Command::StartInvestigation {
            title: "DTC button".into(),
            goal: "Which message turns DSC off".into(),
        });
        self.wait("the investigation", |app| app.shows("end-investigation"));
    }

    /// Asks as the agent does, and waits for it to reach the screen.
    fn ask(&mut self, text: &str, frames: Vec<Frame>) -> EntryNumber {
        let agent = self.engine.for_agent();
        let command = Command::Ask {
            text: text.into(),
            frames,
            expects: None,
            why: String::new(),
            countdown: None,
        };
        let done = self.runtime.block_on(agent.run(command)).unwrap();
        let Done::Added(number) = done else {
            panic!("no entry was added");
        };
        self.wait("the request", |app| app.shows("waiting"));
        number
    }

    /// What was asked, found and so on, without what the engine notes by itself.
    fn entry(&self, number: EntryNumber) -> What {
        self.investigation().entry(number).unwrap().what.clone()
    }

    /// Any id whose part in a step is on screen.
    fn row_of_evidence(&mut self) -> Option<SharedString> {
        let heard = self.engine.trace().borrow().clone();
        let rows = heard.rows.keys();
        let mut rows = rows.map(|(bus, id)| format!("row-{bus}-{id}").into());
        rows.find(|row: &SharedString| self.shows(row.clone()))
    }

    /// Lets the shortest time for a marker pass.
    fn pass_shortest(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(600));
    }

    fn investigation(&self) -> Investigation {
        self.engine.state().borrow().investigation.clone().unwrap()
    }

    /// Every marker so far: its request, and how long it lasted once it has ended.
    fn markers(&self) -> Vec<(Option<u32>, Option<Duration>)> {
        let investigation = self.investigation();
        let markers = investigation.entries.iter().filter_map(|entry| {
            let What::Marker { ask, lasted, .. } = &entry.what else {
                return None;
            };
            let lasted = match lasted {
                Lasted::Until(until_us) => Some(Duration::from_micros(until_us - entry.at_us)),
                Lasted::Moment | Lasted::Ongoing => None,
            };
            Some((*ask, lasted))
        });
        markers.collect()
    }

    fn hold(&mut self, key: &'static str) {
        self.cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held: false,
            prefer_character_input: false,
        });
    }

    fn let_go(&mut self, key: &'static str) {
        self.cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(key).unwrap(),
        });
    }
}

/// One control on a request's card.
fn part(name: &str, request: EntryNumber) -> SharedString {
    format!("{name}-{request}").into()
}

fn button(data: [u8; 2]) -> Frame {
    Frame {
        bus: Bus::Kcan,
        id: CanId::new(0x316),
        data: Payload::new(&data).unwrap(),
    }
}

#[gpui_kit::test]
fn a_marker_lasts_as_long_as_its_key_is_held(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.start_investigation();
    let request = app.ask("Hold the DTC button", Vec::new());
    // From any page.
    app.press("secondary-2");
    app.hold("m");
    app.wait("the marker to start", |app| {
        app.markers() == [(Some(request), None)]
    });
    app.pass_shortest();
    std::thread::sleep(Duration::from_millis(300));
    app.hold("m");
    app.wait("a repeat to do nothing", |_| true);
    assert_eq!(app.markers(), [(Some(request), None)]);
    app.let_go("m");
    app.wait("the marker to end", |app| {
        matches!(app.markers()[..], [(_, Some(_))])
    });
    assert!(app.markers()[0].1.unwrap() >= Duration::from_millis(300));
}

#[gpui_kit::test]
fn a_tap_still_makes_a_marker_worth_comparing(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.start_investigation();
    app.hold("m");
    // Let go before the engine has answered.
    app.let_go("m");
    app.wait("the marker to start", |app| app.markers().len() == 1);
    std::thread::sleep(Duration::from_millis(100));
    app.wait("anything that would end it", |_| true);
    assert_eq!(app.markers(), [(None, None)]);
    app.pass_shortest();
    app.wait("the marker to end", |app| app.markers()[0].1.is_some());
}

#[gpui_kit::test]
fn a_marker_held_when_its_investigation_ends_does_not_touch_the_next(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.start_investigation();
    app.click("mark");
    app.wait("the marker", |app| app.markers().len() == 1);
    app.run(Command::EndInvestigation);
    app.wait("the investigation to end", |app| {
        !app.shows("end-investigation")
    });
    app.start_investigation();
    app.click("mark");
    app.wait("a second marker", |app| app.markers().len() == 1);
    app.pass_shortest();
    std::thread::sleep(Duration::from_millis(100));
    app.wait("the first marker to be forgotten", |_| true);
    assert_eq!(app.markers(), [(None, None)]);
    app.click("mark");
    app.wait("the second to end", |app| app.markers()[0].1.is_some());
}

#[gpui_kit::test]
fn m_is_a_letter_while_typing_a_finding(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.start_investigation();
    app.click("said");
    app.press("m");
    app.type_text("y guess is kcan:0x316");
    app.click("add-finding");
    app.wait("the finding", |app| app.shows("open-2-0"));
    let What::Finding { text, ids } = app.entry(2) else {
        panic!("not a finding");
    };
    assert_eq!(text, "my guess is kcan:0x316");
    assert_eq!(ids, [(Bus::Kcan, CanId::new(0x316))]);
    assert!(app.markers().is_empty());
    // And it leads to the traffic.
    app.click("open-2-0");
    app.wait("the detail", |app| app.shows("detail"));
}

#[gpui_kit::test]
fn allowing_a_request_allows_only_its_frames(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.start_investigation();
    let (wanted, refused) = (button([0xFD, 0xFF]), button([0xFC, 0xFF]));
    let first = app.ask("Can I press the button?", vec![wanted]);
    let second = app.ask("And let go of it?", vec![refused]);
    app.wait("both requests", |app| app.shows(part("yes", second)));
    app.click(part("yes", first));
    app.wait("the first answer", |app| !app.shows(part("yes", first)));
    app.click(part("no", second));
    app.wait("the second answer", |app| !app.shows("waiting"));
    let investigation = app.investigation();
    assert!(investigation.has_approved(&wanted));
    assert!(!investigation.has_approved(&refused));

    app.click(("take-back", 0_usize));
    app.wait("it to be taken back", |app| {
        app.investigation().approved.is_empty()
    });
}

#[gpui_kit::test]
fn a_reply_stays_with_its_request(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.start_investigation();
    let fogs = app.ask("Turn the fogs on", Vec::new());
    app.click(part("reply", fogs));
    app.type_text("They are broken");
    // The agent asks for something else meanwhile, and the person looks elsewhere.
    let brake = app.ask("Press the brake", Vec::new());
    app.press("secondary-2");
    app.click("waiting");
    app.wait("both requests", |app| app.shows(part("yes", brake)));
    app.click(part("no", fogs));
    app.wait("the answer", |app| !app.shows(part("no", fogs)));
    let What::Ask { answer, .. } = app.entry(fogs) else {
        panic!("not a request");
    };
    let answer = answer.unwrap();
    assert!(!answer.yes);
    assert_eq!(answer.text, "They are broken");
}

#[gpui_kit::test]
fn a_investigation_is_started_and_handed_to_an_agent(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.press("secondary-3");
    app.click("investigation-title");
    app.type_text("Fog lights");
    app.click("start-investigation");
    app.wait("the investigation", |app| app.shows("end-investigation"));
    app.click("invite-agent");
    let copied = app.cx.read_from_clipboard().unwrap().text().unwrap();
    assert!(copied.contains("\"Fog lights\""));
    assert!(copied.contains("docs/sniffing.md"));
}

#[gpui_kit::test]
fn a_test_without_an_agent_shows_what_it_ruled_out(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.start_investigation();
    app.click("new-test");
    app.wait("the menu", |_| true);
    // Leave everything alone, do it, and do something else.
    for key in ["down", "down", "enter"] {
        app.press(key);
    }
    app.wait("the request", |app| app.shows("waiting"));
    app.hold("m");
    app.pass_shortest();
    std::thread::sleep(Duration::from_millis(600));
    app.let_go("m");
    app.wait("the marker to end", |app| {
        matches!(app.markers()[..], [(Some(_), Some(_))])
    });
    let request = app.markers()[0].0.unwrap();
    app.click(part("yes", request));
    app.wait("the try", |app| app.shows(("step", 0_usize)));
    app.wait("what each id did", |app| app.row_of_evidence().is_some());
    let one = app.row_of_evidence().unwrap();

    app.click(one.clone());
    app.wait("that id from the start", |app| app.shows("open-chosen"));
    app.click(("step", 0_usize));
    app.wait("the try again", |app| !app.shows("open-chosen"));
    app.click(one.clone());
    app.wait("that id", |app| app.shows("open-chosen"));
    app.click("latest");
    app.wait("the latest", |app| !app.shows("latest"));
    app.click(one.clone());
    app.wait("that id", |app| app.shows("open-chosen"));
    app.click("open-chosen");
    app.wait("its traffic", |app| app.shows("detail"));
}

#[gpui_kit::test]
fn a_countdown_marks_for_you_and_can_be_done_again(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.start_investigation();
    let ask = Command::Ask {
        text: "Hold the DTC button".into(),
        frames: Vec::new(),
        expects: Some(Expects::Change),
        why: String::new(),
        countdown: Some(Countdown::Hold {
            times: 1,
            hold_ms: 500,
        }),
    };
    app.run(ask);
    let request = app.investigation().unanswered().next().unwrap().number;
    app.wait("the request", |app| app.shows(part("start", request)));
    app.click(part("start", request));
    app.wait("the countdown", |app| app.shows("countdown"));
    assert!(!app.shows("search"));
    assert!(!app.shows(part("start", request)));
    app.click("stop-countdown");
    app.wait("the search again", |app| app.shows("search"));
    assert!(app.markers().is_empty());

    app.click(part("start", request));
    app.wait("the countdown", |app| app.shows("countdown"));
    std::thread::sleep(Duration::from_millis(4600));
    app.wait("its try", |app| app.shows(("step", 0_usize)));
    let held = Duration::from_millis(500);
    assert_eq!(app.markers(), [(Some(request), Some(held))]);
    app.wait("a way to do it again", |app| app.shows("again"));
    app.click("again");
    app.wait("the same request again", |app| {
        let waiting = app.investigation().unanswered().next().map(|it| it.number);
        waiting.is_some_and(|number| number != request && app.shows(part("start", number)))
    });
}

#[gpui_kit::test]
fn a_target_is_followed_and_never_marked_by_hand(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.start_investigation();
    let plans = [
        Countdown::Follow {
            seconds: 10,
            low: "Left".into(),
            high: "Right".into(),
            from_middle: true,
        },
        Countdown::Settings {
            settings: vec![1, 3, 2, 4],
            each_ms: 2000,
        },
    ];
    for plan in plans {
        app.run(Command::Ask {
            text: "Turn it".into(),
            frames: Vec::new(),
            expects: Some(Expects::Follow),
            why: String::new(),
            countdown: Some(plan),
        });
        let request = app.investigation().unanswered().next().unwrap().number;
        app.wait("the request", |app| app.shows(part("start", request)));
        assert!(!app.shows(part("try", request)));
        app.click(part("start", request));
        app.wait("the target", |app| app.shows("countdown"));
        app.click("stop-countdown");
        app.wait("the search again", |app| app.shows("search"));
        app.click(part("no", request));
        app.wait("no requests", |app| {
            app.investigation().unanswered().next().is_none()
        });
    }
    assert!(app.markers().is_empty());
}

#[gpui_kit::test]
fn an_old_investigation_is_opened_and_tested(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.start_investigation();
    for made in 1..=2 {
        app.hold("m");
        app.pass_shortest();
        std::thread::sleep(Duration::from_millis(600));
        app.let_go("m");
        app.wait("the marker to end", |app| {
            app.markers().len() == made && app.markers()[made - 1].1.is_some()
        });
    }
    let name = app.investigation().info.name;
    app.click("end-investigation");
    let open: SharedString = format!("open-{name}").into();
    app.wait("the list", |app| app.shows(open.clone()));
    app.click(open.clone());
    app.wait("the investigation", |app| app.shows("close-investigation"));
    assert!(!app.shows("new-test"));
    assert!(!app.shows("mark"));
    app.click("as-try-2");
    app.wait("its step", |app| app.shows(("step", 0_usize)));
    assert!(!app.shows("as-try-2"));
    app.click("as-decoy-3");
    app.wait("the other step", |app| app.shows(("step", 1_usize)));

    // A mark made late is dragged to where it belongs, and can be put back.
    app.click(("step", 0_usize));
    app.wait("its mark", |app| app.shows("grip"));
    let from = app.middle_of("grip");
    let over = from + point(px(20.), px(0.));
    let (left, none) = (MouseButton::Left, Modifiers::default());
    app.cx.simulate_mouse_down(from, left, none);
    app.cx
        .simulate_mouse_move(from + point(px(8.), px(0.)), left, none);
    app.cx.simulate_mouse_move(over, left, none);
    app.let_things_settle();
    assert!((app.middle_of("grip").x - over.x).abs() < px(2.));
    assert!(!app.shows("put-back"), "moved while being dragged");
    // Never to before the recording began.
    app.cx
        .simulate_mouse_move(from - point(px(300.), px(0.)), left, none);
    app.let_things_settle();
    assert!((app.middle_of("grip").x - from.x).abs() < px(20.));
    app.cx.simulate_mouse_move(over, left, none);
    app.cx.simulate_mouse_up(over, left, none);
    app.wait("the mark to move", |app| app.shows("put-back"));
    let when = |app: &App| {
        let investigation = app.investigation();
        let marker = investigation.entry(2).unwrap();
        (investigation.when(marker).unwrap(), marker.made().unwrap())
    };
    let (now, made) = when(&app);
    assert!(now.from_us > made.from_us);
    assert_eq!(now.until_us - now.from_us, made.until_us - made.from_us);
    app.click("put-back");
    app.wait("the mark to be back", |app| !app.shows("put-back"));
    let (now, made) = when(&app);
    assert_eq!(now, made);

    app.click("close-investigation");
    app.wait("the list", |app| app.shows(open.clone()));
    app.click(open.clone());
    app.wait("it again", |app| app.shows("close-investigation"));
    // Last, as being told that nothing is recorded covers the button.
    app.hold("m");
    app.let_go("m");
    app.let_things_settle();
    assert_eq!(app.markers().len(), 2);
}

#[gpui_kit::test]
fn enter_sends_a_message_to_the_agent(cx: &mut TestAppContext) {
    let mut app = App::open(cx);
    app.start_investigation();
    app.click("said");
    app.type_text("It only works above 5 km/h");
    app.press("enter");
    // Twice in a row still sends it once.
    app.press("enter");
    app.wait("the note", |app| app.investigation().entries.len() > 1);
    let What::Note { text, .. } = app.entry(2) else {
        panic!("not a note");
    };
    assert_eq!(text, "It only works above 5 km/h");
    app.let_things_settle();
    assert_eq!(app.investigation().entries.len(), 2);
}
