//! What the car's units say, and how often.
//!
//! The ids, lengths, timing and meaning on K-CAN come from recordings of an E90 and an E92 M3
//! unless a comment says otherwise. What else is in those recordings stays out of here: see
//! `docs/fake-car.md`.

use fastrand::Rng;

use super::{Control, Dsc, Ignition, Looks, STEP_MS};
use crate::can::{Bus, CanId, Frame, Payload};

type Content = [u8; 8];

#[derive(Clone)]
pub struct Message {
    pub bus: Bus,
    pub id: CanId,
    len: usize,
    rhythm: Rhythm,
    says: Says,
    /// Four bits that count from 0 to 14, to show that the sender is alive.
    counter: Option<Nibble>,
    check: Check,
    /// Which of its steps it is sent on, so that they are not all sent at once.
    phase: u64,
    count: u8,
    /// What it said last, without the counter.
    last: Content,
    /// How many more times to say that it has changed.
    repeats: u8,
}

#[derive(Debug, Clone, Copy)]
enum Rhythm {
    /// In milliseconds.
    Every(u32),
    /// The same, and at once when it changes.
    Prompt(u32),
    /// At once when it changes, and then only until it is back where it rests.
    Busy(u32),
}

#[derive(Clone, Copy)]
enum Says {
    Known(fn(&Looks) -> Content),
    /// Nobody knows what it means, so it only behaves as the real one does.
    Unknown(Content, Moves),
}

/// How a byte that nobody understands behaves.
#[derive(Debug, Clone, Copy)]
enum Moves {
    Still,
    Counter(usize),
    /// Like a measurement, which is never quite still.
    Measures(usize),
    /// Changes now and then for reasons of its own.
    Wanders(usize),
}

#[derive(Debug, Clone, Copy)]
enum Nibble {
    Low(usize),
    High(usize),
}

#[derive(Debug, Clone, Copy)]
enum Check {
    None,
    /// This byte is the folded sum of the others and the id.
    Byte(usize),
    /// The same, folded once more into the high half of this byte.
    Nibble(usize),
}

use Check::{Byte, Nibble as Half};
use Nibble::{High, Low};
use Rhythm::{Busy, Every, Prompt};

/// Every message of a car that has not been shuffled, always in the same order.
pub fn all() -> Vec<Message> {
    let known = |bus, id, len, rhythm, says, counter, check| {
        Message::new(bus, id, len, rhythm, Says::Known(says), counter, check)
    };
    let k = Bus::Kcan;
    let none = Check::None;
    let mut all = vec![
        known(k, 0x0A8, 8, Every(100), torque, Some(Low(1)), Byte(0)),
        known(k, 0x0AA, 8, Every(100), engine, Some(Low(1)), Byte(0)),
        known(k, 0x0C4, 7, Every(200), steering, None, none),
        known(k, 0x0C8, 6, Every(200), steering_slow, Some(High(2)), none),
        known(k, 0x0CE, 8, Every(100), wheels, None, none),
        known(k, 0x0E2, 8, Prompt(2000), passengers_lock, None, none),
        known(k, 0x0E6, 8, Prompt(2000), rear_lock, None, none),
        known(k, 0x0EA, 8, Prompt(2000), drivers_lock, None, none),
        known(k, 0x0EE, 8, Prompt(2000), rear_lock, None, none),
        known(k, 0x0FA, 3, Busy(100), window_switch, None, none),
        known(k, 0x130, 5, Every(100), terminals, Some(Low(4)), Half(4)),
        known(k, 0x19E, 8, Every(200), stability, Some(High(2)), Byte(7)),
        known(k, 0x1A0, 8, Every(100), speed, Some(High(6)), Byte(7)),
        known(k, 0x1A6, 8, Every(100), distance, Some(Low(7)), none),
        known(k, 0x1B4, 8, Every(100), cluster, Some(Low(3)), Byte(7)),
        known(k, 0x1D0, 8, Every(100), temperatures, Some(Low(2)), none),
        known(k, 0x1D6, 2, Prompt(1000), wheel_buttons, None, none),
        known(k, 0x1E8, 2, Busy(100), seat_button, None, none),
        // Documented, and sent this often only while something flashes.
        known(k, 0x1F6, 2, Busy(200), indicators, None, none),
        known(k, 0x21A, 3, Prompt(5000), lamps, None, none),
        known(k, 0x22A, 3, Prompt(10_000), seat_heating, None, none),
        known(k, 0x23A, 4, Busy(100), remote, None, none),
        // What the fan does here is a guess.
        known(k, 0x242, 5, Prompt(10_000), fan, None, none),
        known(k, 0x252, 2, Busy(1000), wipers, None, none),
        known(k, 0x2CA, 2, Every(1000), outside, None, none),
        known(k, 0x2FC, 7, Prompt(5000), openings, None, none),
        // Documented. The recorded cars had no such button, or nobody pressed it.
        known(k, 0x316, 2, Busy(100), dtc_button, None, none),
        known(k, 0x34F, 2, Prompt(5000), handbrake, None, none),
        known(k, 0x3B4, 8, Every(1000), battery, None, none),
        known(k, 0x3B6, 3, Busy(150), window, None, none),
    ];
    // Nobody recorded these two buses. The ids are documented and the timing is a guess.
    for (bus, id, len, every, says, counter, check) in [
        (
            Bus::Ptcan,
            0x0A8,
            8,
            10,
            torque as fn(&Looks) -> Content,
            Low(1),
            Byte(0),
        ),
        (Bus::Ptcan, 0x0AA, 8, 10, engine, Low(1), Byte(0)),
        (Bus::Ptcan, 0x0C8, 6, 200, steering_slow, High(2), none),
        (Bus::Ptcan, 0x130, 5, 100, terminals, Low(4), Half(4)),
        (Bus::Ptcan, 0x19E, 8, 200, stability, High(2), Byte(7)),
        (Bus::Ptcan, 0x1A0, 8, 20, speed, High(6), Byte(7)),
        (Bus::Ptcan, 0x1D0, 8, 200, temperatures, Low(2), none),
        (Bus::Fcan, 0x0C9, 8, 10, steering_slow, High(2), none),
        (Bus::Fcan, 0x1A0, 8, 20, speed, High(6), Byte(7)),
    ] {
        all.push(known(
            bus,
            id,
            len,
            Every(every),
            says,
            Some(counter),
            check,
        ));
    }
    for (bus, id, len, every, says) in [
        (Bus::Ptcan, 0x0CE, 8, 20, wheels as fn(&Looks) -> Content),
        (Bus::Fcan, 0x0C4, 7, 10, steering),
        (Bus::Fcan, 0x0CD, 8, 10, yaw),
        (Bus::Fcan, 0x0CE, 8, 10, wheels),
    ] {
        all.push(known(bus, id, len, Every(every), says, None, none));
    }
    // The same invented bytes in every car.
    let mut rng = Rng::with_seed(0xE90);
    for (bus, unknown) in [
        (k, KCAN_UNKNOWN),
        (Bus::Ptcan, PTCAN_UNKNOWN),
        (Bus::Fcan, FCAN_UNKNOWN),
    ] {
        for &(id, every, len, moves) in unknown {
            let ordinary = [0x00, 0xFF, 0x00, 0xFF, 0xF0, 0x7F];
            let content = std::array::from_fn(|_| match rng.bool() {
                true => ordinary[rng.usize(..ordinary.len())],
                false => rng.u8(..),
            });
            let (rhythm, says) = (Every(every), Says::Unknown(content, moves));
            let counter = match moves {
                Moves::Counter(byte) => Some(Low(byte)),
                _ => None,
            };
            all.push(Message::new(bus, id, len, rhythm, says, counter, none));
        }
    }
    all
}

impl Message {
    fn new(
        bus: Bus,
        id: u16,
        len: usize,
        rhythm: Rhythm,
        says: Says,
        counter: Option<Nibble>,
        check: Check,
    ) -> Self {
        Self {
            bus,
            id: CanId::new(id),
            len,
            rhythm,
            says,
            counter,
            check,
            phase: 0,
            count: 0,
            last: [0; 8],
            repeats: 0,
        }
    }

    pub fn start(&mut self, looks: &Looks, rng: &mut Rng) {
        self.phase = rng.u64(..self.every());
        self.last = self.content(looks);
    }

    /// In steps.
    fn every(&self) -> u64 {
        let (Every(ms) | Prompt(ms) | Busy(ms)) = self.rhythm;
        u64::from(ms / STEP_MS)
    }

    /// What it has to say now, without the counter and the checksum.
    pub fn content(&self, looks: &Looks) -> Content {
        match self.says {
            Says::Known(says) => says(looks),
            Says::Unknown(content, _) => content,
        }
    }

    /// `None` until it is due.
    pub fn say(&mut self, step: u64, looks: &Looks, rng: &mut Rng) -> Option<Frame> {
        let mut content = self.content(looks);
        let changed = content != self.last;
        let on_time = step % self.every() == self.phase;
        let due = match self.rhythm {
            Every(_) => on_time,
            Prompt(_) => on_time || changed,
            Busy(_) => {
                if changed {
                    // Said three times altogether, as a real unit does.
                    self.repeats = 3;
                }
                let rests = content == self.content(&Looks::default());
                changed || (on_time && (!rests || self.repeats > 0))
            }
        };
        if !due {
            return None;
        }
        self.repeats = self.repeats.saturating_sub(1);
        self.last = content;
        if let Says::Unknown(known, moves) = &mut self.says {
            match *moves {
                Moves::Still | Moves::Counter(_) => {}
                Moves::Measures(byte) => content[byte] = 120 + rng.u8(..16),
                Moves::Wanders(byte) => {
                    // About twice a minute, however often it is sent.
                    if rng.f32() < self.rhythm.seconds() / 30.0 {
                        known[byte] ^= 1 << rng.u8(..8);
                        content = *known;
                        self.last = content;
                    }
                }
            }
        }
        self.sign(&mut content);
        Some(Frame {
            bus: self.bus,
            id: self.id,
            data: Payload::new(&content[..self.len]).expect("no message is longer than 8 bytes"),
        })
    }

    fn sign(&mut self, content: &mut Content) {
        match self.counter {
            Some(Low(byte)) => content[byte] = content[byte] & 0xF0 | self.count,
            Some(High(byte)) => content[byte] = content[byte] & 0x0F | self.count << 4,
            None => {}
        }
        self.count = (self.count + 1) % 15;
        match self.check {
            Check::None => {}
            Byte(byte) => {
                content[byte] = 0;
                content[byte] = self.sum(content);
            }
            Half(byte) => {
                content[byte] &= 0x0F;
                let sum = self.sum(content);
                content[byte] |= ((sum >> 4) + (sum & 0x0F)) << 4;
            }
        }
    }

    #[cfg(test)]
    pub fn sign_as(&mut self, mut content: Content, count: u8) -> Content {
        self.count = count;
        self.sign(&mut content);
        content
    }

    /// Of every byte and the id, with what does not fit in a byte added back on.
    fn sum(&self, content: &Content) -> u8 {
        let id = self.id.raw().to_le_bytes();
        let bytes = content[..self.len].iter().chain(&id);
        let mut sum: u32 = bytes.map(|byte| u32::from(*byte)).sum();
        while sum > 0xFF {
            sum = (sum & 0xFF) + (sum >> 8);
        }
        sum as u8
    }
}

impl Rhythm {
    fn seconds(self) -> f32 {
        let (Every(ms) | Prompt(ms) | Busy(ms)) = self;
        ms as f32 / 1000.0
    }
}

/// A whole number of units, lowest byte first.
fn word(value: f32, unit: f32) -> [u8; 2] {
    ((value / unit).round() as i16).to_le_bytes()
}

/// The same in the low twelve bits, as a sign and eleven bits.
fn twelve(value: f32, unit: f32) -> u16 {
    ((value / unit).round().clamp(-2048.0, 2047.0) as i16).cast_unsigned() & 0x0FFF
}

fn torque(looks: &Looks) -> Content {
    let [low, high] = (twelve(looks.torque(), 0.5) << 4).to_le_bytes();
    let clutch = if looks.at.is_on(Control::Clutch) {
        0xFD
    } else {
        0xFC
    };
    let running = if looks.ignition() == Ignition::Running {
        0x02
    } else {
        0
    };
    let brake = if looks.lamps().brake { 0x60 } else { 0 };
    [0, low, high, low, high, clutch, 0x0F, brake | running]
}

fn engine(looks: &Looks) -> Content {
    let pedal = (looks.at.get(Control::Accelerator) * 100.0 / 0.390_63) as u8;
    let [low, high] = ((looks.rpm * 4.0) as u16).to_le_bytes();
    let state = match (looks.ignition(), pedal) {
        (Ignition::Running, 0) => 0x80,
        (Ignition::Running, _) => 0x94,
        _ => 0x84,
    };
    let fuel = (looks.rpm / 200.0) as u8;
    [0, 0, 0, pedal, low, high, state, fuel]
}

const ANGLE: f32 = 0.043_95;

fn steering(looks: &Looks) -> Content {
    let [low, high] = word(looks.steering, ANGLE);
    let [slow, fast] = word(looks.steering_speed.clamp(-1400.0, 1400.0), ANGLE);
    [low, high, 0xFC, slow, fast, 0xFF, 0xF1, 0]
}

fn steering_slow(looks: &Looks) -> Content {
    let [low, high, _, slow, fast, ..] = steering(looks);
    [low, high, 0, slow, fast, 0x5C, 0, 0]
}

fn wheels(looks: &Looks) -> Content {
    let [front_left, front_right, rear_left, rear_right] = looks.wheels();
    let [[a, b], [c, d], [e, f], [g, h]] =
        [front_left, front_right, rear_left, rear_right].map(|kph| word(kph, 0.0625));
    [a, b, c, d, e, f, g, h]
}

fn yaw(looks: &Looks) -> Content {
    let [low, high] = word(looks.yaw(), 0.05);
    [low, high, 0, 0, 0, 0, 0xFF, 0xFF]
}

fn speed(looks: &Looks) -> Content {
    let way: u8 = match (looks.kph > 0.0, looks.reversing) {
        (false, _) => 0x80,
        (true, false) => 0x90,
        (true, true) => 0xA0,
    };
    let [low, high] = ((looks.kph * 10.0).round().min(4095.0) as u16).to_le_bytes();
    let forward = twelve(looks.acceleration, 0.025);
    let sideways = twelve(looks.kph / 3.6 * looks.yaw().to_radians(), 0.025);
    let yaw = twelve(looks.yaw(), 0.05);
    [
        low,
        way | high,
        forward as u8,
        (forward >> 8) as u8 | (sideways << 4) as u8,
        (sideways >> 4) as u8,
        yaw as u8,
        (yaw >> 8) as u8,
        0,
    ]
}

fn distance(looks: &Looks) -> Content {
    let [low, high] = ((looks.metres * 47.0) as u32 as u16).to_le_bytes();
    [low, high, low, high, low, high, 0xD0, 0xF0]
}

/// The cluster shows a little more than the real speed.
fn cluster(looks: &Looks) -> Content {
    let [low, high] = ((looks.kph * 10.4).round().min(4095.0) as u16).to_le_bytes();
    let handbrake = if looks.at.is_on(Control::Handbrake) {
        0x32
    } else {
        0x30
    };
    [low, 0xC0 | high, 0xE2, 0xF0, 0, handbrake, 0xFC, 0]
}

fn temperatures(looks: &Looks) -> Content {
    let [water, oil] = [looks.coolant, looks.oil].map(|degrees| (degrees + 48.0) as u8);
    let running = if looks.ignition() == Ignition::Running {
        0x20
    } else {
        0
    };
    let [low, high] = ((looks.rpm * 3.0) as u16).to_le_bytes();
    [water, oil, running, 0xD3, low, high, 0x0D, 0x9C]
}

fn stability(looks: &Looks) -> Content {
    let mode = match looks.dsc() {
        Dsc::On => 0,
        Dsc::Off => 1,
        Dsc::Fault => 2,
        Dsc::Dtc => 4,
    };
    let pressure = (looks.at.get(Control::Brake) * 100.0) as u8;
    let braking = if pressure > 0 { 0x41 } else { 0 };
    [0, 0xE0 | mode << 2, 0x0F, 0xFC, 0xFE, braking, pressure, 0]
}

fn terminals(looks: &Looks) -> Content {
    let (terminals, third) = match looks.ignition() {
        Ignition::Off => (0x40, 0x0F),
        Ignition::On => (0x45, 0x8F),
        Ignition::Running => (0x45, 0x8F),
    };
    [terminals, 0x41, 0x21, third, 0, 0, 0, 0]
}

fn lock(looks: &Looks, open: Control) -> Content {
    let locked = if looks.locked { 0x83 } else { 0x81 };
    let open = if looks.at.is_on(open) { 0xFD } else { 0xFC };
    [locked, 0xFF, 0xE7, open, 0xFF, 0xFF, 0xFF, 0xFF]
}

fn drivers_lock(looks: &Looks) -> Content {
    lock(looks, Control::DriversDoor)
}

fn passengers_lock(looks: &Looks) -> Content {
    lock(looks, Control::PassengersDoor)
}

/// Whether these two say when their doors are open has not been seen.
fn rear_lock(looks: &Looks) -> Content {
    let locked = if looks.locked { 0x83 } else { 0x81 };
    [locked, 0xFF, 0xE7, 0xFC, 0xFF, 0xFF, 0xFF, 0xFF]
}

fn openings(looks: &Looks) -> Content {
    let bit = |control, bit: u8| u8::from(looks.at.is_on(control)) << bit;
    let doors = bit(Control::DriversDoor, 0)
        | bit(Control::PassengersDoor, 2)
        | bit(Control::RearRightDoor, 4)
        | bit(Control::RearLeftDoor, 6);
    let ends = bit(Control::Boot, 0) | bit(Control::Bonnet, 2);
    let locked = if looks.locked { 0x84 } else { 0x81 };
    [locked, doors, ends, 0xFF, 0xFF, 0xFF, 0xFF, 0]
}

fn lamps(looks: &Looks) -> Content {
    let lamps = looks.lamps();
    let lit = [
        (lamps.dipped, 0x01),
        (lamps.main, 0x02),
        (lamps.side, 0x04),
        (lamps.front_fogs, 0x20),
        (lamps.rear_fogs, 0x40),
        (lamps.brake, 0x80),
    ];
    let lit = lit.iter().filter(|(on, _)| *on).map(|(_, bit)| bit).sum();
    [lit, 0x12 | u8::from(lamps.reverse), 0xF7, 0, 0, 0, 0, 0]
}

fn indicators(looks: &Looks) -> Content {
    let on = looks.ignition() > Ignition::Off;
    let which = match (looks.hazards, looks.at.choice(Control::Indicator)) {
        (true, _) => 0xB1,
        (false, 1) if on => 0x91,
        (false, 2) if on => 0xA1,
        _ => 0x80,
    };
    let second = if which == 0x80 { 0xF0 } else { 0xF1 };
    [which, second, 0, 0, 0, 0, 0, 0]
}

fn held(looks: &Looks, button: Control, off: u8, on: u8) -> Content {
    let first = if looks.at.is_on(button) { on } else { off };
    [first, 0xFF, 0, 0, 0, 0, 0, 0]
}

fn seat_button(looks: &Looks) -> Content {
    held(looks, Control::SeatHeating, 0xFC, 0xFD)
}

fn dtc_button(looks: &Looks) -> Content {
    held(looks, Control::Dtc, 0xFC, 0xFD)
}

fn handbrake(looks: &Looks) -> Content {
    held(looks, Control::Handbrake, 0xFD, 0xFE)
}

fn wipers(looks: &Looks) -> Content {
    let first = if looks.is_wiping() { 0xCD } else { 0xCE };
    [first, 0xFF, 0, 0, 0, 0, 0, 0]
}

fn wheel_buttons(looks: &Looks) -> Content {
    let m = if looks.at.is_on(Control::MButton) {
        0x4C
    } else {
        0x0C
    };
    [0xC0, m, 0, 0, 0, 0, 0, 0]
}

fn seat_heating(looks: &Looks) -> Content {
    [looks.seat_heating << 4, 0xC0, 0xF0, 0, 0, 0, 0, 0]
}

fn remote(looks: &Looks) -> Content {
    let button = match (
        looks.at.is_on(Control::Lock),
        looks.at.is_on(Control::Unlock),
    ) {
        (true, _) => 0x04,
        (false, true) => 0x01,
        (false, false) => 0x00,
    };
    // The first and last bytes say which key it is, so these are made up.
    [0x12, 0x30, button, 0x6F, 0, 0, 0, 0]
}

fn fan(looks: &Looks) -> Content {
    let speed = looks.at.choice(Control::Fan) as u8;
    [speed << 4 | 0x01, 0xF1, 0xFC, 0xFF, 0xFF, 0, 0, 0]
}

fn battery(looks: &Looks) -> Content {
    let volts = match looks.ignition() {
        Ignition::Running => 14.4,
        _ => 12.3,
    };
    let [low, high] = word(volts, 0.015);
    [low, 0xF0 | high, 0x00, 0xFC, 0xFF, 0xFF, 0xFF, 0xFF]
}

/// 18.5 degrees.
fn outside(_: &Looks) -> Content {
    [0x75, 0xFF, 0, 0, 0, 0, 0, 0]
}

/// Which way it is moving, if it is.
fn window_moves(looks: &Looks) -> std::cmp::Ordering {
    let wanted = looks.at.get(Control::DriversWindow);
    wanted.total_cmp(&looks.window)
}

fn window_switch(looks: &Looks) -> Content {
    let pressed = match window_moves(looks) {
        std::cmp::Ordering::Greater => 0xC1,
        std::cmp::Ordering::Equal => 0xC0,
        std::cmp::Ordering::Less => 0xC3,
    };
    [pressed, 0xC0, 0xFF, 0, 0, 0, 0, 0]
}

/// Nobody opened it all the way in the recordings, so how far this goes is a guess.
fn window(looks: &Looks) -> Content {
    let moving = match window_moves(looks) {
        std::cmp::Ordering::Greater => 0xE8,
        std::cmp::Ordering::Equal => 0xE0,
        std::cmp::Ordering::Less => 0xF0,
    };
    let down = (looks.window * 80.0) as u8;
    let ajar = if down > 0 { 0xFD } else { 0xFC };
    [down, ajar, moving, 0, 0, 0, 0, 0]
}

/// An id, how many milliseconds apart it is sent, its length and which byte moves.
type Unknown = (u16, u32, usize, Moves);

use Moves::{Counter, Measures, Still, Wanders};

const KCAN_UNKNOWN: &[Unknown] = &[
    (0x0C0, 200, 2, Counter(0)),
    (0x0C1, 5000, 2, Counter(0)),
    (0x0D7, 200, 2, Measures(0)),
    (0x0F2, 10000, 8, Still),
    (0x135, 10000, 2, Still),
    (0x175, 100, 3, Counter(0)),
    (0x1B5, 500, 7, Wanders(2)),
    (0x1B6, 1000, 8, Measures(4)),
    (0x1C2, 2000, 8, Measures(4)),
    (0x1C6, 2000, 4, Still),
    (0x1D2, 200, 6, Counter(3)),
    (0x1EE, 1000, 2, Still),
    (0x200, 200, 8, Wanders(3)),
    (0x202, 5000, 2, Wanders(0)),
    (0x226, 10000, 5, Still),
    (0x232, 10000, 3, Still),
    (0x246, 1000, 5, Measures(2)),
    (0x24A, 2000, 2, Wanders(0)),
    (0x24B, 10000, 2, Wanders(0)),
    (0x26E, 2000, 8, Wanders(0)),
    (0x27E, 1000, 3, Counter(2)),
    (0x286, 500, 2, Still),
    (0x292, 5000, 2, Wanders(1)),
    (0x2A0, 5000, 8, Still),
    (0x2A6, 1000, 2, Still),
    (0x2BA, 5000, 5, Wanders(4)),
    (0x2C0, 10000, 3, Still),
    (0x2CF, 20000, 2, Still),
    (0x2D0, 20000, 2, Still),
    (0x2D1, 2000, 2, Counter(0)),
    (0x2D2, 5000, 3, Wanders(0)),
    (0x2D3, 20000, 4, Still),
    (0x2D5, 5000, 2, Still),
    (0x2D6, 20000, 3, Still),
    (0x2E6, 1000, 8, Measures(3)),
    (0x2EA, 10000, 8, Still),
    (0x2EE, 5000, 2, Still),
    (0x2F0, 2000, 2, Still),
    (0x2F1, 1000, 3, Counter(0)),
    (0x2F4, 5000, 4, Still),
    (0x2F6, 5000, 2, Wanders(0)),
    (0x2F8, 20000, 8, Wanders(2)),
    (0x2FA, 5000, 5, Still),
    (0x304, 1000, 2, Wanders(0)),
    (0x306, 1000, 2, Wanders(0)),
    (0x308, 500, 3, Measures(0)),
    (0x311, 10000, 2, Still),
    (0x314, 2000, 3, Still),
    (0x315, 10000, 2, Measures(0)),
    (0x31D, 5000, 2, Still),
    (0x328, 1000, 6, Measures(0)),
    (0x32E, 1000, 8, Measures(4)),
    (0x330, 10000, 8, Wanders(4)),
    (0x332, 10000, 2, Wanders(0)),
    (0x336, 10000, 7, Wanders(1)),
    (0x34B, 1000, 2, Counter(0)),
    (0x34D, 1000, 2, Counter(0)),
    (0x349, 200, 5, Measures(0)),
    (0x35C, 5000, 4, Still),
    (0x35E, 5000, 8, Wanders(2)),
    (0x360, 5000, 7, Still),
    (0x362, 5000, 7, Still),
    (0x364, 5000, 7, Still),
    (0x366, 5000, 4, Wanders(1)),
    (0x367, 3000, 7, Wanders(0)),
    (0x399, 10000, 6, Counter(0)),
    (0x3AC, 10000, 2, Still),
    (0x3B3, 700, 6, Measures(1)),
    (0x3BD, 5000, 2, Still),
    (0x3BE, 10000, 2, Still),
    (0x480, 1000, 8, Still),
    (0x481, 1000, 8, Still),
    (0x4A4, 1000, 8, Still),
    (0x4C0, 1000, 8, Still),
    (0x4D6, 1000, 8, Still),
    (0x4DF, 1000, 8, Still),
    (0x4E0, 1000, 8, Still),
    (0x4E2, 1000, 8, Still),
    (0x4E4, 1000, 8, Still),
    (0x4E7, 1000, 8, Still),
    (0x4ED, 1000, 8, Still),
    (0x4EE, 1000, 8, Still),
    (0x4F2, 1000, 8, Still),
    (0x4F8, 1000, 8, Still),
    (0x580, 2000, 8, Still),
    (0x581, 10000, 8, Still),
    (0x592, 5000, 8, Still),
    (0x5A9, 10000, 8, Still),
    (0x5C0, 2000, 8, Still),
    (0x5D6, 10000, 8, Still),
    (0x5E0, 1000, 8, Still),
    (0x5F2, 5000, 8, Still),
    (0x5F8, 3000, 8, Still),
];

/// Documented ids. Everything else about them is a guess.
const PTCAN_UNKNOWN: &[Unknown] = &[
    (0x0A9, 10, 8, Measures(2)),
    (0x0B6, 20, 5, Counter(1)),
    (0x0BF, 20, 5, Counter(1)),
    (0x0C0, 200, 2, Counter(0)),
    (0x0C4, 10, 7, Still),
    (0x0D7, 200, 2, Counter(0)),
    (0x0E1, 20, 8, Counter(1)),
    (0x135, 1000, 8, Still),
    (0x193, 200, 8, Counter(0)),
    (0x194, 200, 4, Counter(1)),
    (0x1A3, 100, 8, Measures(0)),
    (0x1A6, 100, 8, Counter(7)),
    (0x1FC, 200, 2, Counter(0)),
    (0x200, 200, 8, Wanders(3)),
    (0x2B3, 100, 5, Measures(1)),
    (0x2C7, 1000, 8, Still),
    (0x304, 1000, 2, Still),
    (0x315, 1000, 2, Counter(0)),
    (0x31D, 5000, 2, Still),
    (0x335, 1000, 8, Wanders(1)),
    (0x337, 1000, 2, Still),
    (0x374, 1000, 5, Still),
    (0x38E, 5000, 8, Still),
    (0x399, 1000, 6, Counter(0)),
    (0x3A0, 1000, 8, Wanders(0)),
    (0x3AC, 5000, 2, Still),
    (0x492, 1000, 8, Still),
    (0x4A9, 1000, 8, Still),
    (0x592, 1000, 8, Still),
    (0x5A9, 1000, 8, Still),
];

const FCAN_UNKNOWN: &[Unknown] = &[
    (0x0D1, 10, 8, Counter(6)),
    (0x118, 10, 8, Counter(1)),
    (0x11E, 10, 8, Counter(1)),
    (0x120, 10, 8, Counter(1)),
    (0x12A, 20, 8, Measures(0)),
    (0x12C, 20, 8, Measures(2)),
    (0x130, 100, 5, Counter(4)),
    (0x135, 1000, 8, Still),
    (0x140, 100, 2, Still),
    (0x1A3, 20, 8, Measures(0)),
    (0x374, 1000, 5, Still),
    (0x4A9, 1000, 8, Still),
];
