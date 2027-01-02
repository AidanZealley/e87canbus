//! What a button on the pad does.
//!
//! The pad stores the CAN frames themselves, not names of features. Pointing a button at
//! something new is a settings change, never a firmware change.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::can::{CanError, CanId, Payload};

pub const MAX_STEPS: usize = 4;
/// A rule's message counts as seen recently for this long. The DSC status it was chosen for
/// repeats about every 200 ms.
pub const RULE_FRESH_MS: u32 = 1_000;
/// A repeating button must wait at least this long in each round.
pub const SHORTEST_ROUND_MS: u32 = 10;
pub const FORMAT: u8 = 1;
pub const HEADER_LEN: usize = 20;
pub const STEP_LEN: usize = 13;

/// Something a button can be pointed at, from `car/actions.toml` or a module definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub key: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(flatten)]
    pub sequence: Sequence,
}

/// K-CAN frames to send, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sequence {
    #[serde(default)]
    pub trigger: Trigger,
    /// How many times to run the steps for one press. Ignored while held.
    #[serde(default = "once")]
    pub repeat: u8,
    pub steps: Vec<Step>,
    /// Do nothing while this matches, or when its message has not been seen recently. Checked
    /// before every round.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_when: Option<Rule>,
    /// Light the button fully while this matches and dimly otherwise, including when its message
    /// has not been seen recently.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lit_when: Option<Rule>,
}

fn once() -> u8 {
    1
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    #[default]
    Press,
    /// Keep repeating until released, always finishing the steps it has started. A tap runs them
    /// once.
    WhileHeld,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub id: CanId,
    pub data: Payload,
    /// Pause after sending, before the next step.
    #[serde(default)]
    pub wait_ms: u16,
}

/// A test on one byte of a K-CAN message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: CanId,
    pub byte: u8,
    pub mask: u8,
    #[serde(flatten)]
    pub test: Test,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Test {
    Equals(u8),
    Differs(u8),
}

/// One button's complete setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Button {
    pub colour: [u8; 3],
    #[serde(default)]
    pub style: Style,
    #[serde(flatten)]
    pub sequence: Sequence,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    #[default]
    Solid,
    Blink,
    Breathe,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ButtonError {
    #[error("a button sends 1 to {MAX_STEPS} messages, not {0}")]
    Steps(usize),
    #[error("a button must repeat at least once")]
    Repeat,
    #[error("a rule can test bytes 0 to 7, not {0}")]
    RuleByte(u8),
    #[error("a button that repeats must wait at least {SHORTEST_ROUND_MS} ms between rounds")]
    TooFast,
    #[error(
        "this could turn stability control off, so it has to do nothing while that is intervening"
    )]
    StabilityControl,
    #[error("not a button setting this version understands")]
    Format,
    #[error(transparent)]
    Can(#[from] CanError),
}

/// Stability control is doing nothing at the moment. As a rule for being blocked, this also blocks
/// when nobody has said lately.
pub const WHILE_STABILITY_CONTROL_WORKS: Rule = Rule {
    id: CanId::new(0x19E),
    byte: 0,
    mask: 0x07,
    test: Test::Differs(0),
};

impl Step {
    /// Whether this may make the car's stability control do less. Errs towards yes, and says no only
    /// where that is known. None of this has been tried on the car.
    pub fn may_weaken_stability_control(&self) -> bool {
        match (self.id.raw(), self.data.as_slice()) {
            // Asks for it to be on.
            (0x398, [0xCF, 0xE3]) => false,
            // The mode request, and the button that the DSC unit times itself.
            (0x398 | 0x316, _) => true,
            // A diagnostic request can do anything to the unit it is for. Only the lights' unit is
            // known to have no part in this.
            (0x6F1, [0x72, ..]) => false,
            (0x6F1, _) => true,
            _ => false,
        }
    }
}

impl Sequence {
    pub fn may_weaken_stability_control(&self) -> bool {
        self.steps.iter().any(Step::may_weaken_stability_control)
    }

    /// Whether a button may be given this. Everything on its way to a pad or to the list of
    /// functions passes through here, so nothing turns stability control off at a bad moment.
    pub fn validate(&self) -> Result<(), ButtonError> {
        self.check_shape()?;
        if self.may_weaken_stability_control()
            && self.blocked_when != Some(WHILE_STABILITY_CONTROL_WORKS)
        {
            return Err(ButtonError::StabilityControl);
        }
        Ok(())
    }

    /// Whether it makes sense at all, which is enough for showing what a pad already has.
    fn check_shape(&self) -> Result<(), ButtonError> {
        if self.steps.is_empty() || self.steps.len() > MAX_STEPS {
            return Err(ButtonError::Steps(self.steps.len()));
        }
        if self.repeat == 0 {
            return Err(ButtonError::Repeat);
        }
        let repeats = self.repeat > 1 || self.trigger == Trigger::WhileHeld;
        let round: u32 = self.steps.iter().map(|step| u32::from(step.wait_ms)).sum();
        if repeats && round < SHORTEST_ROUND_MS {
            return Err(ButtonError::TooFast);
        }
        for rule in [self.blocked_when, self.lit_when].into_iter().flatten() {
            if rule.byte > 7 {
                return Err(ButtonError::RuleByte(rule.byte));
            }
        }
        Ok(())
    }
}

/// The setting as the pad stores it. An unassigned button is a single zero byte.
///
/// ```text
/// 0      format (1)          8..14   blocked rule: id, byte, mask, value, 0 equals / 1 differs
/// 1..4   red, green, blue    14..20  lit rule, same shape; id 0 means no rule
/// 4      style               20..    steps of 13 bytes: id, length, 8 data bytes, wait in ms
/// 5      trigger
/// 6      repeat
/// 7      step count          Numbers wider than a byte are big-endian.
/// ```
pub fn encode_button(button: Option<&Button>) -> Result<Vec<u8>, ButtonError> {
    let Some(button) = button else {
        return Ok(vec![0]);
    };
    let sequence = &button.sequence;
    sequence.validate()?;
    let [red, green, blue] = button.colour;
    let mut bytes = vec![
        FORMAT,
        red,
        green,
        blue,
        button.style as u8,
        sequence.trigger as u8,
        sequence.repeat,
        sequence.steps.len() as u8,
    ];
    for rule in [sequence.blocked_when, sequence.lit_when] {
        bytes.extend(rule.map_or([0; 6], encode_rule));
    }
    for step in &sequence.steps {
        bytes.extend(step.id.raw().to_be_bytes());
        bytes.push(step.data.as_slice().len() as u8);
        let mut data = [0; 8];
        data[..step.data.as_slice().len()].copy_from_slice(step.data.as_slice());
        bytes.extend(data);
        bytes.extend(step.wait_ms.to_be_bytes());
    }
    Ok(bytes)
}

pub fn decode_button(bytes: &[u8]) -> Result<Option<Button>, ButtonError> {
    if bytes == [0] {
        return Ok(None);
    }
    let (header, steps) = bytes
        .split_at_checked(HEADER_LEN)
        .ok_or(ButtonError::Format)?;
    if header[0] != FORMAT || steps.len() != usize::from(header[7]) * STEP_LEN {
        return Err(ButtonError::Format);
    }
    let button = Button {
        colour: [header[1], header[2], header[3]],
        style: match header[4] {
            0 => Style::Solid,
            1 => Style::Blink,
            2 => Style::Breathe,
            _ => return Err(ButtonError::Format),
        },
        sequence: Sequence {
            trigger: match header[5] {
                0 => Trigger::Press,
                1 => Trigger::WhileHeld,
                _ => return Err(ButtonError::Format),
            },
            repeat: header[6],
            blocked_when: decode_rule(&header[8..14])?,
            lit_when: decode_rule(&header[14..20])?,
            steps: steps
                .as_chunks::<STEP_LEN>()
                .0
                .iter()
                .map(decode_step)
                .collect::<Result<_, _>>()?,
        },
    };
    button.sequence.check_shape()?;
    Ok(Some(button))
}

fn encode_rule(rule: Rule) -> [u8; 6] {
    let [high, low] = rule.id.raw().to_be_bytes();
    let (value, differs) = match rule.test {
        Test::Equals(value) => (value, 0),
        Test::Differs(value) => (value, 1),
    };
    [high, low, rule.byte, rule.mask, value, differs]
}

fn decode_rule(bytes: &[u8]) -> Result<Option<Rule>, ButtonError> {
    let &[high, low, byte, mask, value, differs] = bytes else {
        return Err(ButtonError::Format);
    };
    let id = u16::from_be_bytes([high, low]);
    if id == 0 {
        return Ok(None);
    }
    Ok(Some(Rule {
        id: u32::from(id).try_into()?,
        byte,
        mask,
        test: match differs {
            0 => Test::Equals(value),
            1 => Test::Differs(value),
            _ => return Err(ButtonError::Format),
        },
    }))
}

fn decode_step(bytes: &[u8; STEP_LEN]) -> Result<Step, ButtonError> {
    let length = usize::from(bytes[2]);
    let data = bytes[3..11].get(..length).ok_or(ButtonError::Format)?;
    Ok(Step {
        id: u32::from(u16::from_be_bytes([bytes[0], bytes[1]])).try_into()?,
        data: Payload::new(data)?,
        wait_ms: u16::from_be_bytes([bytes[11], bytes[12]]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dsc_off() -> Button {
        let step = Step {
            id: CanId::new(0x398),
            data: "CFE7".parse().unwrap(),
            wait_ms: 20,
        };
        Button {
            colour: [255, 80, 0],
            style: Style::Solid,
            sequence: Sequence {
                trigger: Trigger::Press,
                repeat: 2,
                steps: vec![step],
                blocked_when: Some(WHILE_STABILITY_CONTROL_WORKS),
                lit_when: None,
            },
        }
    }

    /// The same bytes are checked by the pad firmware's tests.
    #[test]
    fn the_button_layout_is_fixed() {
        let bytes = encode_button(Some(&dsc_off())).unwrap();
        #[rustfmt::skip]
        assert_eq!(bytes, [
            1, 255, 80, 0, 0, 0, 2, 1,
            0x01, 0x9E, 0, 0x07, 0, 1,
            0, 0, 0, 0, 0, 0,
            0x03, 0x98, 2, 0xCF, 0xE7, 0, 0, 0, 0, 0, 0, 0, 20,
        ]);
        assert_eq!(decode_button(&bytes), Ok(Some(dsc_off())));
        assert_eq!(decode_button(&encode_button(None).unwrap()), Ok(None));
    }

    #[test]
    fn buttons_that_would_flood_the_bus_are_refused() {
        let mut button = dsc_off();
        button.sequence.steps[0].wait_ms = 0;
        assert_eq!(encode_button(Some(&button)), Err(ButtonError::TooFast));
    }

    #[test]
    fn nothing_that_may_turn_dsc_off_goes_on_a_pad_without_its_check() {
        let without_check = |id, data: &str| {
            let mut button = dsc_off();
            button.sequence.blocked_when = None;
            button.sequence.steps[0].id = CanId::new(id);
            button.sequence.steps[0].data = data.parse().unwrap();
            encode_button(Some(&button))
        };
        let refused = [
            (0x398, "CFE7"),
            (0x398, "CFF3"),
            (0x316, "FDFF"),
            (0x6F1, "2902100300000000"),
        ];
        for (id, data) in refused {
            let result = without_check(id, data);
            assert_eq!(result, Err(ButtonError::StabilityControl), "{id:#x}#{data}");
        }
        for (id, data) in [(0x398, "CFE3"), (0x6F1, "7206300307060064"), (0x2B4, "02")] {
            assert!(without_check(id, data).is_ok(), "{id:#x}#{data}");
        }
        // Another rule in its place is no better than none.
        let mut button = dsc_off();
        button.sequence.blocked_when.as_mut().unwrap().mask = 0x01;
        let result = encode_button(Some(&button));
        assert_eq!(result, Err(ButtonError::StabilityControl));
    }

    #[test]
    fn a_pad_that_already_has_something_unsafe_can_still_be_read() {
        let mut bytes = encode_button(Some(&dsc_off())).unwrap();
        bytes[8..14].fill(0);
        let button = decode_button(&bytes).unwrap().unwrap();
        assert_eq!(button.sequence.blocked_when, None);
    }
}
