use super::{Dsc, Looks};
use crate::can::Frame;

const DSC_MODE: u16 = 0x398;
const ALARM_LIGHTS: u16 = 0x2B4;
const DIAGNOSTICS: u16 = 0x6F1;
/// The lighting unit, as diagnostic messages address it.
const LIGHTING: u8 = 0x72;
/// A diagnostic tool has to keep talking, or the unit takes its lights back. A guess.
const TOOL_GONE: f32 = 5.0;

/// What other things on the bus ask of the car, such as the button pad. As published for related
/// cars.
#[derive(Debug, Default)]
pub struct Requests {
    /// Since the lights were last held by a diagnostic tool.
    since_tool: f32,
}

impl Requests {
    pub fn hear(&mut self, frame: &Frame, looks: &mut Looks) {
        match (frame.id.raw(), frame.data.as_slice()) {
            (DSC_MODE, [0xCF, mode]) => match mode {
                0xE3 => looks.chosen = Dsc::On,
                0xF3 => looks.chosen = Dsc::Dtc,
                0xE7 => looks.chosen = Dsc::Off,
                _ => {}
            },
            (ALARM_LIGHTS, [which, _]) => looks.flashing = which & 0x07,
            // Hold one output, by number, at a percentage.
            (DIAGNOSTICS, &[LIGHTING, 6, 0x30, _, 7, lamp @ (6 | 7), _, level]) => {
                looks.forced_fogs[usize::from(lamp - 6)] = level > 0;
                self.since_tool = 0.0;
            }
            _ => {}
        }
    }

    pub fn pass(&mut self, seconds: f32, looks: &mut Looks) {
        self.since_tool += seconds;
        if self.since_tool > TOOL_GONE {
            looks.forced_fogs = [false; 2];
        }
    }
}
