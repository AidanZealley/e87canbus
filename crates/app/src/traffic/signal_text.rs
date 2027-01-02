//! A signal as typed into the editor, and what it means.

use cancraft_core::can::Payload;
use cancraft_core::catalogue::{ByteOrder, NamedValue, Signal};

#[derive(Debug, Clone, PartialEq)]
pub struct SignalText {
    pub name: String,
    pub start: String,
    pub length: String,
    pub order: ByteOrder,
    pub signed: bool,
    pub scale: String,
    pub offset: String,
    pub unit: String,
    /// One `raw = name` on each line.
    pub values: String,
}

/// Which box a mistake is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Name,
    Bits,
    Scale,
    Values,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mistake {
    pub part: Part,
    pub text: String,
}

impl SignalText {
    /// A whole byte, which is where most signals start.
    pub fn starting_at(bit: usize) -> Self {
        Self {
            name: String::new(),
            start: bit.to_string(),
            length: "8".into(),
            order: ByteOrder::Little,
            signed: false,
            scale: "1".into(),
            offset: "0".into(),
            unit: String::new(),
            values: String::new(),
        }
    }

    /// The signal, or the first thing wrong with it.
    pub fn parse(&self) -> Result<Signal, Mistake> {
        let signal = self.layout()?;
        if signal.name.is_empty() {
            return Err(mistake(Part::Name, "Give this signal a name"));
        }
        Ok(signal)
    }

    /// Everything but the name, which a preview does not need.
    pub fn layout(&self) -> Result<Signal, Mistake> {
        let whole = |text: &str| text.trim().parse::<u8>().ok();
        let number = |text: &str| text.trim().parse::<f64>().ok().filter(|it| it.is_finite());
        let (Some(start), Some(length)) = (whole(&self.start), whole(&self.length)) else {
            return Err(mistake(Part::Bits, "Start and length are whole numbers"));
        };
        let (Some(scale), Some(offset)) = (number(&self.scale), number(&self.offset)) else {
            return Err(mistake(Part::Scale, "Scale and offset are numbers"));
        };
        if scale == 0.0 {
            return Err(mistake(Part::Scale, "A scale of 0 hides every change"));
        }
        let signal = Signal {
            name: self.name.trim().into(),
            start,
            length,
            order: self.order,
            signed: self.signed,
            scale,
            offset,
            unit: self.unit.trim().into(),
            values: named_values(&self.values)?,
        };
        if signal.decode(&Payload::from([0; 8])).is_none() {
            return Err(mistake(Part::Bits, "These bits do not fit in 8 bytes"));
        }
        Ok(signal)
    }
}

impl From<&Signal> for SignalText {
    fn from(signal: &Signal) -> Self {
        let values = signal.values.iter();
        let lines = values.map(|named| format!("{} = {}", named.raw, named.name));
        Self {
            name: signal.name.clone(),
            start: signal.start.to_string(),
            length: signal.length.to_string(),
            order: signal.order,
            signed: signal.signed,
            scale: signal.scale.to_string(),
            offset: signal.offset.to_string(),
            unit: signal.unit.clone(),
            values: lines.collect::<Vec<_>>().join("\n"),
        }
    }
}

/// What was read from a message, and what it really was.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub raw: f64,
    pub real: f64,
}

/// What to multiply by and then add, so that both readings come out right. `None` when they are too
/// alike to tell.
pub fn units(one: Reading, other: Reading) -> Option<(f64, f64)> {
    let scale = (other.real - one.real) / (other.raw - one.raw);
    if scale == 0.0 || !scale.is_finite() {
        return None;
    }
    // Nobody reads a gauge better than this, and more digits would only look exact.
    let scale = rounded(scale);
    Some((scale, rounded(one.real - one.raw * scale)))
}

/// To four digits that say something.
fn rounded(value: f64) -> f64 {
    let text = format!("{value:.3e}");
    // Adding 0 makes -0 into 0.
    text.parse::<f64>().expect("a number reads back") + 0.0
}

fn named_values(text: &str) -> Result<Vec<NamedValue>, Mistake> {
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    lines
        .map(|line| {
            let named = line.split_once('=').and_then(|(raw, name)| {
                let (raw, name) = (raw.trim(), name.trim());
                let raw = match raw.strip_prefix("0x") {
                    Some(hex) => i64::from_str_radix(hex, 16).ok()?,
                    None => raw.parse().ok()?,
                };
                (!name.is_empty()).then(|| NamedValue {
                    raw,
                    name: name.into(),
                })
            });
            named.ok_or_else(|| mistake(Part::Values, format!("Write {line:?} as 1 = On")))
        })
        .collect()
}

fn mistake(part: Part, text: impl Into<String>) -> Mistake {
    Mistake {
        part,
        text: text.into(),
    }
}

/// The DBC numbers of the bits a signal is made of, as one bit each.
pub fn covered(signal: &Signal) -> u64 {
    // Asks the real decoder, so this can never disagree with it about byte order.
    let value = |bits: u64| {
        let decoded = signal.decode(&Payload::from(bits.to_le_bytes()));
        decoded.map(|decoded| decoded.value)
    };
    (0..64)
        .filter(|bit| value(1 << bit) != value(0))
        .fold(0, |bits, bit| bits | 1 << bit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_readings_give_the_units() {
        let at = |raw, real| Reading { raw, real };
        // A steering wheel held straight and then half a turn to the left, by eye.
        assert_eq!(units(at(0., 0.), at(4101., 180.)), Some((0.04389, 0.)));
        // An outside temperature, whose zero is not 0.
        assert_eq!(units(at(100., 10.), at(120., 20.)), Some((0.5, -40.)));
        assert_eq!(units(at(100., 20.), at(50., 70.)), Some((-1., 120.)));
        assert_eq!(units(at(100., 20.), at(100., 30.)), None);
        assert_eq!(units(at(100., 20.), at(120., 20.)), None);
    }
    use cancraft_core::catalogue::Messages;

    #[test]
    fn every_known_signal_survives_being_edited() {
        let messages = Messages::parse(include_str!("../../../../car/messages.toml")).unwrap();
        for signal in messages.messages.iter().flat_map(|it| &it.signals) {
            assert_eq!(SignalText::from(signal).parse().as_ref(), Ok(signal));
        }
    }

    #[test]
    fn mistakes_say_which_box_they_are_in() {
        let part = |edit: fn(&mut SignalText)| {
            let mut text = SignalText {
                name: "Speed".into(),
                ..SignalText::starting_at(0)
            };
            edit(&mut text);
            text.parse().map_err(|mistake| mistake.part)
        };
        assert!(part(|_| ()).is_ok());
        assert_eq!(part(|it| it.name = " ".into()), Err(Part::Name));
        assert_eq!(part(|it| it.start = "60".into()), Err(Part::Bits));
        assert_eq!(part(|it| it.length = "0".into()), Err(Part::Bits));
        assert_eq!(part(|it| it.scale = "0".into()), Err(Part::Scale));
        assert_eq!(part(|it| it.values = "On".into()), Err(Part::Values));
        assert!(part(|it| it.values = "0x1F = On\n\n0=Off".into()).is_ok());
    }

    #[test]
    fn covered_bits_follow_the_byte_order() {
        let bits = |start: &str, length: &str, order| {
            let text = SignalText {
                start: start.into(),
                length: length.into(),
                order,
                ..SignalText::starting_at(0)
            };
            covered(&text.layout().unwrap())
        };
        assert_eq!(bits("4", "8", ByteOrder::Little), 0x0FF0);
        // From the high bit of byte 0 down, then the high half of byte 1.
        assert_eq!(bits("7", "12", ByteOrder::Big), 0xF0FF);
    }
}
