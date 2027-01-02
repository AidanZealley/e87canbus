use std::collections::{BTreeMap, BTreeSet};

use super::*;

fn run(car: &mut Car, controls: &Controls, seconds: f32) -> Vec<Frame> {
    let steps = (seconds / STEP) as usize;
    (0..steps).flat_map(|_| car.step(controls)).collect()
}

fn with(control: Control, position: f32) -> Controls {
    let mut controls = Controls::default();
    controls.set(control, position);
    controls
}

fn latest(frames: &[Frame], bus: Bus, id: u16) -> String {
    let mut frames = frames.iter().rev();
    let frame = frames.find(|it| (it.bus, it.id) == (bus, CanId::new(id)));
    frame.expect("it is sent").data.to_string()
}

fn driving(kph: f32) -> Controls {
    let mut controls = with(Control::Handbrake, 0.0);
    controls.pace = Pace::Jump(kph);
    controls
}

/// Without its counter and checksum, which come from how long the car has been running.
fn bytes(data: &str, at: std::ops::Range<usize>) -> &str {
    &data[at.start * 2..at.end * 2]
}

#[test]
fn messages_look_like_the_recorded_and_published_ones() {
    let mut car = Car::new();
    let frames = run(&mut car, &driving(80.0), 1.0);
    let speed = latest(&frames, Bus::Kcan, 0x1A0);
    assert_eq!(bytes(&speed, 0..2), "2093");
    assert_eq!(road_speed(&speed.parse().unwrap()), Some(80.0));
    assert_eq!(bytes(&latest(&frames, Bus::Kcan, 0x0CE), 0..4), "00050005");
    assert_eq!(bytes(&latest(&frames, Bus::Kcan, 0x19E), 0..2), "00E0");

    let mut controls = with(Control::Brake, 0.34);
    controls.set(Control::Lights, 2.0);
    controls.set(Control::DriversDoor, 1.0);
    let frames = run(&mut car, &controls, 6.0);
    assert_eq!(latest(&frames, Bus::Kcan, 0x21A), "8512F7");
    assert_eq!(latest(&frames, Bus::Kcan, 0x2FC), "810100FFFFFFFF");
    assert_eq!(latest(&frames, Bus::Kcan, 0x0EA), "81FFE7FDFFFFFFFF");
    assert_eq!(latest(&frames, Bus::Kcan, 0x34F), "FEFF");
    assert_eq!(bytes(&latest(&frames, Bus::Kcan, 0x19E), 3..7), "FCFE4122");
}

/// Whole frames copied from a recording, in which the last byte has to follow from the rest.
#[test]
fn checksums_agree_with_recorded_frames() {
    let content = |text: &str| -> [u8; 8] {
        let data: Payload = text.parse().unwrap();
        let mut bytes = [0; 8];
        bytes[..data.as_slice().len()].copy_from_slice(data.as_slice());
        bytes
    };
    let sign = |id: u16, recorded: &str, count: u8| {
        let all = messages::all();
        let mut all = all.into_iter();
        let mut message = all
            .find(|it| (it.bus, it.id) == (Bus::Kcan, CanId::new(id)))
            .unwrap();
        message.sign_as(content(recorded), count)
    };
    for (id, recorded, count) in [
        (0x1A0, "4390 14A0 000A B1E5", 11),
        (0x1B4, "43C0 E2FD 0430 FCCB", 13),
        (0x0AA, "9F22 FF00 400F 8003", 2),
        (0x0A8, "7A21 FF40 01FD 0F62", 1),
        (0x130, "4141 A10F E4", 4),
        (0x130, "5541 A19F 90", 0),
    ] {
        let recorded = recorded.replace(' ', "");
        assert_eq!(sign(id, &recorded, count), content(&recorded), "{id:#x}");
    }
}

#[test]
fn it_says_as_much_as_a_real_car() {
    let mut car = Car::new();
    let mut seen: BTreeMap<_, BTreeSet<String>> = BTreeMap::new();
    let mut kcan = 0;
    for frame in run(&mut car, &Controls::default(), 30.0) {
        kcan += usize::from(frame.bus == Bus::Kcan);
        let values = seen.entry((frame.bus, frame.id)).or_default();
        values.insert(frame.data.to_string());
    }
    assert!((150..210).contains(&(kcan / 30)), "{} a second", kcan / 30);
    assert!((140..175).contains(&seen.len()), "{} ids", seen.len());
    let busy = seen.values().filter(|values| values.len() > 3).count();
    assert!((40..90).contains(&busy), "{busy} are never still");
}

#[test]
fn every_id_is_sent_once_and_leaves_ours_alone() {
    for messages in [messages::all(), Car::shuffled(1).messages] {
        let ids: BTreeSet<_> = messages.iter().map(|it| (it.bus, it.id)).collect();
        assert_eq!(ids.len(), messages.len());
        assert!(ids.iter().all(|(_, id)| id.raw() < 0x700));
        // It has part of the chassis number in it.
        let real = messages::all();
        assert!(real.iter().all(|it| it.id != CanId::new(0x380)));
    }
}

#[test]
fn every_control_shows_in_the_id_it_names() {
    let answers = Car::new().answers();
    for control in Control::ALL {
        let itself = answers.iter().find(|it| it.control == control && it.itself);
        let itself = itself.unwrap_or_else(|| panic!("{control:?} shows nowhere"));
        assert_eq!((itself.bus, itself.id), (Bus::Kcan, control.id()));
    }
}

#[test]
fn a_shuffled_car_hides_its_controls_somewhere_else() {
    let [one, same, other] = [1, 1, 2].map(|seed| Car::shuffled(seed).answers());
    assert_eq!(one, same);
    let ids =
        |answers: &[Answer]| -> BTreeSet<_> { answers.iter().map(|it| (it.bus, it.id)).collect() };
    assert!(ids(&one).intersection(&ids(&other)).count() < 5);
    assert_eq!(one.len(), Car::new().answers().len(), "the same car");
    // Working a control really does show where the answers say.
    let mut car = Car::shuffled(1);
    run(&mut car, &Controls::default(), 1.0);
    let door = one.iter().find(|it| it.control == Control::DriversDoor);
    let door = door.unwrap();
    let frames = car.step(&with(Control::DriversDoor, 1.0));
    assert!(
        frames
            .iter()
            .any(|it| (it.bus, it.id) == (door.bus, door.id))
    );
}

#[test]
fn a_press_is_noticed_however_short_and_only_once() {
    let mut car = Car::new();
    car.step(&with(Control::Hazards, 1.0));
    run(&mut car, &Controls::default(), 1.0);
    assert!(car.looks().hazards);
    run(&mut car, &with(Control::Hazards, 1.0), 5.0);
    assert!(!car.looks().hazards);
    let frames = car.step(&with(Control::Dtc, 1.0));
    assert_eq!(latest(&frames, Bus::Kcan, 0x316), "FDFF");
}

#[test]
fn the_dtc_button_does_as_it_says_in_the_handbook() {
    let mut car = Car::new();
    let mut press = |seconds| {
        run(&mut car, &with(Control::Dtc, 1.0), seconds);
        run(&mut car, &Controls::default(), 0.5);
        car.looks().dsc()
    };
    assert_eq!(press(0.2), Dsc::Dtc);
    assert_eq!(press(0.2), Dsc::On);
    assert_eq!(press(3.0), Dsc::Off);
    assert_eq!(press(0.2), Dsc::On);
}

#[test]
fn it_does_what_the_button_pad_asks() {
    let mut car = Car::new();
    let mut hear = |id, data: &str| {
        let data = data.parse().unwrap();
        car.hear(&Frame {
            bus: Bus::Kcan,
            id: CanId::new(id),
            data,
        });
        let frames = run(&mut car, &Controls::default(), 0.3);
        (car.looks().clone(), frames)
    };
    let (looks, frames) = hear(0x398, "CFE7");
    assert_eq!(looks.dsc(), Dsc::Off);
    assert_eq!(bytes(&latest(&frames, Bus::Kcan, 0x19E), 1..2), "E4");
    assert_eq!(hear(0x398, "CFF3").0.dsc(), Dsc::Dtc);
    assert_eq!(hear(0x398, "CFE3").0.dsc(), Dsc::On);
    assert!(hear(0x6F1, "7206300307070064").0.lamps().front_fogs);
    assert!(!hear(0x6F1, "7206300307070000").0.lamps().front_fogs);
    hear(0x2B4, "0200");
    let flashes: Vec<bool> = (0..70)
        .map(|_| {
            car.step(&Controls::default());
            car.looks().lamps().main
        })
        .collect();
    assert!(flashes.contains(&true) && flashes.contains(&false));
}

#[test]
fn it_drives_as_a_car_could() {
    let mut car = Car::new();
    let mut floor = with(Control::Accelerator, 1.0);
    run(&mut car, &floor, 5.0);
    assert_eq!(car.looks().kph, 0.0, "the handbrake is on");
    floor.set(Control::Handbrake, 0.0);
    run(&mut car, &floor, 8.0);
    let fast = car.looks().kph;
    assert!((80.0..130.0).contains(&fast), "{fast} km/h after 8 s");
    floor.pace = Pace::Toward(20.0);
    let before = car.looks().kph;
    run(&mut car, &floor, 1.0);
    assert!((before - car.looks().kph - 20.0).abs() < 0.5);
    floor.pace = Pace::Jump(0.0);
    car.step(&floor);
    assert_eq!(car.looks().kph, 0.0);
}

#[test]
fn the_inside_wheels_turn_slower() {
    let mut car = Car::new();
    let mut left = driving(30.0);
    left.set(Control::Steering, 0.2);
    run(&mut car, &left, 0.5);
    let [front_left, front_right, ..] = car.looks().wheels();
    assert!(car.looks().steering > 0.0 && front_left < front_right);
}
