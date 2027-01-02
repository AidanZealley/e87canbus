//! What there is to see of the car from each place, and what it is called.

use std::borrow::Cow;

use cancraft_core::fake_car::{Control, Ignition, Kind, Looks};

use super::shape::{FRONT_AXLE, LENGTH, REAR_AXLE, WHEEL, plan as from_above, side as from_beside};
use super::style::Ink;
use super::{DOWN, Label, Line, Pose, Side, Spot, UP, View};
use crate::look::Lamp;

/// The front doors. The driver sits on the right.
const LEFT: Control = Control::PassengersDoor;
const RIGHT: Control = Control::DriversDoor;

/// Both outside views have the same scale, and the nose is under the nose.
const WIDTH: f32 = 5400.;
/// From the left of the page to the nose.
const NOSE: f32 = 640.;
/// How far a door or a lid opens, in degrees.
const DOOR: f32 = 30.;
const BONNET: f32 = 24.;
const BOOT: f32 = 52.;

/// What a control is doing, in a word.
pub fn says(control: Control, looks: &Looks) -> String {
    let on = looks.at.is_on(control);
    let text = match control {
        Control::DriversDoor
        | Control::PassengersDoor
        | Control::RearRightDoor
        | Control::RearLeftDoor
        | Control::Boot
        | Control::Bonnet => match on {
            true => "Open",
            false => "Closed",
        },
        Control::DriversWindow => match looks.window {
            0. => "Closed",
            1. => "Open",
            open => return format!("{:.0}% open", open * 100.),
        },
        Control::Lights if looks.lamps().main => "Main beam",
        Control::Brake if looks.at.get(control) > 0. => "On",
        _ => match control.kind() {
            Kind::Choice(names) => names[looks.at.choice(control)],
            Kind::Dial { .. } => "Off",
            Kind::Button | Kind::Switch if on => "On",
            Kind::Button | Kind::Switch => "Off",
        },
    };
    text.into()
}

struct Page {
    view: View,
    /// Where the shape's own zero is.
    origin: (f32, f32),
}

impl Page {
    fn new(width: f32, height: f32, origin: (f32, f32)) -> Self {
        let view = View {
            width,
            height,
            lines: Vec::new(),
            labels: Vec::new(),
            spots: Vec::new(),
        };
        Self { view, origin }
    }

    fn line(&mut self, ink: Ink, at: Pose, path: impl Into<Cow<'static, str>>) {
        let at = at.moved(self.origin.0, self.origin.1);
        let path = path.into();
        self.view.lines.push(Line { path, at, ink });
    }

    fn lines(&mut self, ink: Ink, at: Pose, paths: &[&'static str]) {
        for path in paths {
            self.line(ink, at, *path);
        }
    }

    fn both(&mut self, ink: Ink, paths: &[&'static str]) {
        self.lines(ink, UP, paths);
        self.lines(ink, DOWN, paths);
    }

    fn text(&mut self, x: f32, y: f32, side: Side, name: impl Into<Cow<'static, str>>) {
        self.view.labels.push(Label {
            x: self.origin.0 + x,
            y: self.origin.1 + y,
            side,
            name: name.into(),
            says: None,
        });
    }

    /// A line from a part to what it is called and what it is doing. Down the page from the origin.
    fn call(
        &mut self,
        from: (f32, f32),
        to: (f32, f32),
        side: Side,
        control: Control,
        looks: &Looks,
    ) {
        let foot = if side == Side::Before { -60. } else { 60. };
        let (x, y) = to;
        let path = format!("M {} {} L {x} {y} L {} {y}", from.0, from.1, x + foot);
        self.line(Ink::Measure, DOWN, path);
        self.line(Ink::Dot, DOWN, circle(from.0, from.1, 16.));
        self.text(x + foot * 1.5, y, side, control.name());
        if let Some(label) = self.view.labels.last_mut() {
            label.says = Some(says(control, looks));
        }
    }

    /// Down the page from the origin.
    fn spot(&mut self, control: Control, from: (f32, f32), to: (f32, f32)) {
        self.view.spots.push(Spot {
            control,
            x: self.origin.0 + from.0,
            y: self.origin.1 + from.1,
            width: to.0 - from.0,
            height: to.1 - from.1,
        });
    }
}

fn circle(x: f32, y: f32, radius: f32) -> String {
    let (left, right, r) = (x - radius, x + radius, radius);
    format!("M {left} {y} A {r} {r} 0 1 1 {right} {y} A {r} {r} 0 1 1 {left} {y} Z")
}

/// Light spreading from a lamp towards the front.
fn beam(x: f32, y: f32, length: f32) -> String {
    let rays = (0..7).map(|ray| {
        let angle = (ray as f32 / 6. - 0.5) * 0.42;
        let (sin, cos) = angle.sin_cos();
        let (near, far) = (60., 60. + length);
        format!(
            "M {:.0} {:.0} L {:.0} {:.0}",
            x - near * cos,
            y + near * sin * 4.,
            x - far * cos,
            y + near * sin * 4. + length * sin
        )
    });
    rays.collect::<Vec<_>>().join(" ")
}

/// How bright the headlamps and the tail lights are, and how far the light reaches.
fn brightness(looks: &Looks) -> (f32, f32, Option<f32>) {
    let lamps = looks.lamps();
    let head = match (lamps.side, lamps.dipped || lamps.main) {
        (_, true) => 1.,
        (true, false) => 0.35,
        (false, false) => 0.,
    };
    let tail = match (lamps.side, lamps.brake) {
        (_, true) => 1.,
        (true, false) => 0.4,
        (false, false) => 0.,
    };
    let reach = match (lamps.main, lamps.dipped) {
        (true, _) => Some(520.),
        (false, true) => Some(330.),
        (false, false) => None,
    };
    (head, tail, reach)
}

fn lit(lamp: Lamp, on: bool) -> Ink {
    Ink::Light(lamp, if on { 1. } else { 0. })
}

/// How far the wheels have turned since the car was new, in degrees. The nose is on the left, so
/// forwards is against the clock.
fn rolled(looks: &Looks) -> f32 {
    let round = WHEEL / 1000. * std::f32::consts::TAU;
    (looks.metres / round).fract() * 360.
}

/// The left side of the car.
pub fn side(looks: &Looks) -> View {
    use from_beside as shape;
    let mut page = Page::new(WIDTH, 2260., (NOSE, 1900.));
    let is_open = |control| looks.at.is_on(control);
    let door = |control| {
        if is_open(control) {
            Ink::Moved
        } else {
            Ink::Part
        }
    };

    dimensions(&mut page);
    page.line(Ink::Outline, UP, shape::OUTLINE);
    page.lines(
        Ink::Detail,
        UP,
        &[
            shape::SCREEN,
            shape::REAR_GLASS,
            shape::ROOFLINE,
            shape::SILL,
            shape::INTAKE,
            shape::CREASE,
            shape::LOWER_CREASE,
            shape::SHOULDER,
            shape::REAR_BUMPER_EDGE,
        ],
    );
    page.lines(
        Ink::Part,
        UP,
        &[shape::GRILLE, shape::FRONT_BUMPER, shape::REAR_BUMPER],
    );
    page.line(door(Control::RearLeftDoor), UP, shape::REAR_DOOR);
    page.line(door(LEFT), UP, shape::FRONT_DOOR);
    page.lines(
        Ink::Part,
        UP,
        &[
            shape::GLASS,
            shape::FRONT_WINDOW,
            shape::REAR_WINDOW,
            shape::QUARTER_LIGHT,
            shape::FRONT_HANDLE,
            shape::REAR_HANDLE,
        ],
    );
    page.line(Ink::Solid, UP, shape::MIRROR);
    let bonnet = match is_open(Control::Bonnet) {
        true => (Ink::Moved, UP.turned(-BONNET, (1500., 905.))),
        false => (Ink::Part, UP),
    };
    page.line(bonnet.0, bonnet.1, shape::BONNET);
    if is_open(Control::Boot) {
        let boot = UP.turned(BOOT, (4010., 1076.));
        page.line(Ink::Moved, boot, shape::BOOT);
    }

    let lamps = looks.lamps();
    let (head, tail, reach) = brightness(looks);
    if let Some(reach) = reach {
        page.line(Ink::Beam(Lamp::White), DOWN, beam(40., -640., reach));
    }
    page.line(Ink::Light(Lamp::White, head), UP, shape::LAMP);
    page.line(Ink::Detail, UP, shape::LAMP_SPLIT);
    page.line(lit(Lamp::Amber, lamps.left), UP, circle(330., 655., 24.));
    page.line(lit(Lamp::Amber, lamps.left), UP, shape::REPEATER);
    page.line(
        lit(Lamp::White, lamps.front_fogs),
        UP,
        circle(150., 340., 30.),
    );
    page.line(Ink::Light(Lamp::Red, tail), UP, shape::TAIL);
    page.line(Ink::Detail, UP, shape::TAIL_SPLIT);
    page.line(lit(Lamp::Amber, lamps.left), UP, circle(4300., 895., 24.));
    page.line(
        lit(Lamp::White, lamps.reverse),
        UP,
        circle(4300., 825., 20.),
    );
    page.line(
        lit(Lamp::Red, lamps.rear_fogs),
        UP,
        circle(4370., 775., 20.),
    );

    for axle in [FRONT_AXLE, REAR_AXLE] {
        let wheel = UP.moved(axle, -WHEEL);
        for radius in [WHEEL, 222.] {
            page.line(Ink::Part, wheel, circle(0., 0., radius));
        }
        for radius in [205., 34.] {
            page.line(Ink::Detail, wheel, circle(0., 0., radius));
        }
        let turned = wheel.turned(rolled(looks), (0., 0.));
        page.line(Ink::Detail, turned, shape::SPOKES);
        let axis = "M -455 0 L 455 0 M 0 -400 L 0 440";
        page.line(Ink::Axis, wheel, axis);
    }

    let mut call = |from, to, side, control| page.call(from, to, side, control, looks);
    // Clear of the bonnet and the boot lid when they are open.
    call((170., -690.), (-90., -1080.), Side::Before, Control::Lights);
    call((800., -870.), (1060., -1470.), Side::After, Control::Bonnet);
    call((2060., -560.), (1900., -1660.), Side::Before, LEFT);
    let rear = Control::RearLeftDoor;
    call((2800., -640.), (2900., -1660.), Side::After, rear);
    call(
        (4200., -1070.),
        (4060., -1500.),
        Side::Before,
        Control::Boot,
    );
    call(
        (4330., -900.),
        (4600., -1660.),
        Side::Before,
        Control::Brake,
    );

    page.spot(Control::Bonnet, (420., -960.), (1330., -720.));
    page.spot(LEFT, (1380., -920.), (2430., -300.));
    page.spot(rear, (2440., -960.), (3400., -310.));
    page.spot(Control::Boot, (3930., -1110.), (4460., -950.));
    page.spot(Control::Lights, (30., -740.), (430., -540.));
    page.view
}

/// Published, and what the drawing was made from.
fn dimensions(page: &mut Page) {
    page.line(
        Ink::Measure,
        DOWN,
        "M -560 0 L 4660 0 M 0 20 L 0 290 M 755 60 L 755 170 M 3515 60 L 3515 170 \
         M 4520 20 L 4520 290 M 0 120 L 4520 120 M 0 260 L 4520 260",
    );
    let between = (FRONT_AXLE + REAR_AXLE) / 2.;
    let behind = (REAR_AXLE + LENGTH) / 2.;
    page.text(FRONT_AXLE / 2., 120., Side::Around, "755");
    page.text(between, 120., Side::Around, "2760");
    page.text(behind, 120., Side::Around, "1005");
    page.text(LENGTH / 2., 260., Side::Around, "4520");
}

/// From above. The car's right side is at the top, as its nose is on the left.
pub fn plan(looks: &Looks) -> View {
    use from_above as shape;
    let mut page = Page::new(WIDTH, 3160., (NOSE, 1620.));
    let is_open = |control| looks.at.is_on(control);

    page.line(Ink::Axis, DOWN, "M -120 0 L 4660 0");
    for (axle, turn) in [(FRONT_AXLE, -looks.wheel_angle()), (REAR_AXLE, 0.)] {
        for out in [-742., 742.] {
            let tyre = "M -276 -102 L 276 -102 C 302 -102 316 -88 316 -62 L 316 62 \
                        C 316 88 302 102 276 102 L -276 102 C -302 102 -316 88 -316 62 \
                        L -316 -62 C -316 -88 -302 -102 -276 -102 Z";
            let wheel = DOWN.turned(turn, (0., 0.)).moved(axle, out);
            page.line(Ink::Detail, wheel, tyre);
        }
    }
    page.both(Ink::Outline, &[shape::OUTLINE]);
    page.both(
        Ink::Detail,
        &[
            shape::ROOF_EDGE,
            shape::FRONT_BUMPER,
            shape::REAR_BUMPER,
            shape::MIDDLE_PILLAR,
            shape::REAR_PILLAR,
            shape::BONNET_CREASE,
            shape::COWL,
            shape::REAR_INNER,
            shape::SLATS,
        ],
    );
    page.line(Ink::Detail, UP, shape::FUEL);
    page.line(Ink::Detail, DOWN, circle(150., 0., 40.));
    page.both(Ink::Part, &[shape::SCREEN, shape::REAR_GLASS, shape::GLASS]);
    page.both(Ink::Part, &[shape::GRILLE]);
    let lid = |control| {
        if is_open(control) {
            Ink::Moved
        } else {
            Ink::Part
        }
    };
    page.both(
        lid(Control::Bonnet),
        &[shape::BONNET_EDGE, shape::BONNET_FRONT],
    );
    page.both(lid(Control::Boot), &[shape::BOOT]);

    // Lying under the screen until they sweep up it.
    for pivot in [-430., 190.] {
        let wiper = DOWN.turned(-82. * looks.wiper(), (0., 0.));
        let arm = "M 0 0 L 60 560 M 20 180 L 84 170 L 130 590";
        page.line(Ink::Part, wiper.moved(1420., pivot), arm);
    }

    let doors = [
        (Control::RearRightDoor, UP, shape::REAR_DOOR, (2456., 889.)),
        (Control::RearLeftDoor, DOWN, shape::REAR_DOOR, (2456., 889.)),
        (RIGHT, UP, shape::FRONT_DOOR, (1390., 868.)),
        (LEFT, DOWN, shape::FRONT_DOOR, (1390., 868.)),
    ];
    for (control, half, door, hinge) in doors {
        match is_open(control) {
            true => page.line(Ink::Moved, half.turned(DOOR, hinge), door),
            false => page.line(Ink::Part, half, door),
        }
    }
    page.both(Ink::Detail, &[shape::FRONT_HANDLE, shape::REAR_HANDLE]);
    page.both(Ink::Solid, &[shape::MIRROR]);

    // The glass slides down into the door, so a gap is all there is to see from here.
    if looks.window > 0. {
        let from = 1600. + 860. * (1. - looks.window);
        let gap = format!("M {from} 690 L 2460 626 L 2460 764 L {from} 752 Z");
        page.line(Ink::Moved, UP, gap);
    }

    let lamps = looks.lamps();
    let (head, tail, reach) = brightness(looks);
    for (half, indicator) in [(UP, lamps.right), (DOWN, lamps.left)] {
        if let Some(reach) = reach {
            page.line(Ink::Beam(Lamp::White), half, beam(70., 650., reach));
        }
        page.line(Ink::Light(Lamp::White, head), half, shape::LAMP);
        page.line(Ink::Detail, half, shape::LAMP_SPLIT);
        page.line(lit(Lamp::Amber, indicator), half, circle(330., 735., 36.));
        page.line(
            lit(Lamp::White, lamps.front_fogs),
            half,
            circle(62., 400., 30.),
        );
        page.line(Ink::Light(Lamp::Red, tail), half, shape::TAIL);
        page.line(lit(Lamp::Amber, indicator), half, circle(4228., 762., 26.));
        page.line(
            lit(Lamp::White, lamps.reverse),
            half,
            circle(4348., 690., 24.),
        );
        page.line(
            lit(Lamp::Red, lamps.rear_fogs),
            half,
            circle(4420., 560., 24.),
        );
    }

    let mut call = |from, to, side, control| page.call(from, to, side, control, looks);
    let window = Control::DriversWindow;
    call((1700., -720.), (1180., -1180.), Side::Before, window);
    call((2050., -850.), (1740., -1440.), Side::Before, RIGHT);
    let rear = Control::RearRightDoor;
    call((3000., -850.), (3200., -1320.), Side::After, rear);
    call((330., 735.), (560., 1180.), Side::After, Control::Indicator);

    page.spot(Control::Wipers, (1310., -560.), (1960., 560.));
    page.spot(Control::Bonnet, (240., -460.), (1200., 460.));
    page.spot(Control::Boot, (4040., -560.), (4430., 560.));
    for (control, top, bottom) in [(RIGHT, -910., -790.), (LEFT, 790., 910.)] {
        page.spot(control, (1390., top), (2450., bottom));
    }
    for (control, top, bottom) in [
        (Control::RearRightDoor, -910., -790.),
        (Control::RearLeftDoor, 790., 910.),
    ] {
        page.spot(control, (2460., top), (3340., bottom));
    }
    page.spot(window, (1560., -780.), (2460., -600.));
    for (top, bottom) in [(-800., -470.), (470., 800.)] {
        page.spot(Control::Lights, (60., top), (450., bottom));
    }
    page.view
}

/// What the driver sees: the two dials and the steering wheel.
pub fn cabin(looks: &Looks) -> View {
    let mut page = Page::new(WIDTH, 1560., (0., 0.));
    let wheel = UP.moved(960., 780.);
    for radius in [690., 612.] {
        page.line(Ink::Part, wheel, circle(0., 0., radius));
    }
    let turned = wheel.turned(looks.steering, (0., 0.));
    page.line(
        Ink::Part,
        turned,
        "M -604 90 C -480 110 -330 130 -250 170 C -120 236 120 236 250 170 \
         C 330 130 480 110 604 90 M -598 -130 C -480 -100 -330 -90 -262 -120 \
         C -220 -170 -190 -230 -170 -300 C -150 -400 -130 -500 -128 -598 \
         M 598 -130 C 480 -100 330 -90 262 -120 C 220 -170 190 -230 170 -300 \
         C 150 -400 130 -500 128 -598",
    );
    page.line(Ink::Detail, turned, circle(0., 30., 168.));
    page.line(Ink::Detail, turned, circle(0., 30., 58.));
    page.line(
        Ink::Moved,
        turned,
        "M -46 604 L -46 688 L 46 688 L 46 604 Z",
    );
    page.line(Ink::Axis, wheel, "M 0 -760 L 0 760 M -780 0 L 780 0");

    let dials = [
        (2560., looks.kph, 260., 40., 20., "km/h"),
        (4060., looks.rpm / 1000., 8., 1., 0.5, "x1000 rpm"),
    ];
    for (x, value, most, number_every, tick_every, unit) in dials {
        dial(&mut page, x, value, most, number_every, tick_every, unit);
    }
    let lamps = looks.lamps();
    let lights = [
        (3070., Lamp::Amber, lamps.left, "M 70 -60 L -30 0 L 70 60 Z"),
        (
            3550.,
            Lamp::Amber,
            lamps.right,
            "M -70 -60 L 30 0 L -70 60 Z",
        ),
    ];
    for (x, lamp, on, arrow) in lights {
        page.line(lit(lamp, on), DOWN.moved(x, 210.), arrow);
    }
    let gear = match (looks.ignition(), looks.reversing, looks.gear()) {
        (Ignition::Off, ..) => String::new(),
        (_, true, _) => "R".into(),
        (_, false, None) => "N".into(),
        (_, false, Some(gear)) => (gear + 1).to_string(),
    };
    page.text(3310., 210., Side::Around, gear);
    page.view
}

/// From lower left round to lower right.
fn dial(
    page: &mut Page,
    x: f32,
    value: f32,
    most: f32,
    number_every: f32,
    tick_every: f32,
    unit: &'static str,
) {
    const ROUND: f32 = 240.;
    let angle = |value: f32| (210. - value / most * ROUND).to_radians();
    let at = |value: f32, radius: f32| {
        let (sin, cos) = angle(value).sin_cos();
        (radius * cos, radius * sin)
    };
    let middle = UP.moved(x, 840.);
    page.line(Ink::Part, middle, circle(0., 0., 640.));
    let ticks = (0..=(most / tick_every) as usize).map(|tick| {
        let value = tick as f32 * tick_every;
        let long = value % number_every == 0.;
        let (near, far) = (at(value, if long { 560. } else { 590. }), at(value, 622.));
        format!("M {:.1} {:.1} L {:.1} {:.1}", near.0, near.1, far.0, far.1)
    });
    let ticks: Vec<_> = ticks.collect();
    page.line(Ink::Part, middle, ticks.join(" "));
    for number in 0..=(most / number_every) as usize {
        let (right, up) = at(number as f32 * number_every, 470.);
        let number = (number as f32 * number_every).to_string();
        page.text(x + right, 840. - up, Side::Around, number);
    }
    page.text(x, 840. + 330., Side::Around, unit);
    // Short of the numbers, which would hide it.
    let (tip, tail) = (at(value.min(most), 390.), at(value.min(most), -90.));
    let needle = format!("M {:.1} {:.1} L {:.1} {:.1}", tail.0, tail.1, tip.0, tip.1);
    page.line(Ink::Needle, middle, needle);
    page.line(Ink::Dot, middle, circle(0., 0., 44.));
}
