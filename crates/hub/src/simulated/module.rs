//! A module that exists only in software, built from its definition file. It answers as the real
//! firmware does, so the app and the tests can rely on it.

use std::collections::BTreeMap;

use e87_core::can::{Access, CanId, Payload};
use e87_core::module::isotp::{Heard, IsoTp};
use e87_core::module::uds::{self, Refusal, Request, Response, Routine};
use e87_core::module::{Announcement, Definition, Encoding, Kind, Value, Version};

/// What the readings show. The simulated car decides it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Surroundings {
    pub kph: f64,
    pub seconds: f64,
}

/// Stored as the bytes that travel, as the firmware does.
#[derive(Debug, Clone, PartialEq)]
struct Settings {
    access: Access,
    values: BTreeMap<u16, Vec<u8>>,
}

pub struct SimulatedModule {
    definition: Definition,
    in_use: Settings,
    saved: Settings,
    conversation: IsoTp,
    counter: u8,
    started: f64,
}

impl SimulatedModule {
    /// Real modules start at `listen`. This one starts where it can be talked to through a hub,
    /// because there is no USB cable to change it with.
    pub fn new(definition: Definition) -> Self {
        let settings = Settings {
            access: Access::Modules,
            values: defaults(&definition),
        };
        Self {
            definition,
            in_use: settings.clone(),
            saved: settings,
            conversation: IsoTp::default(),
            counter: 0,
            started: 0.0,
        }
    }

    /// Once a second, like the real thing. Nothing while it may not send.
    pub fn announce(&mut self) -> Option<(CanId, Payload)> {
        let announcement = self.announcement();
        self.counter = self.counter.checked_add(1).unwrap_or(1);
        let may_send = self.in_use.access >= Access::Modules;
        may_send.then(|| {
            let id = self.definition.node.announce_id();
            (id, announcement.encode().into())
        })
    }

    /// Returns the frames it sends in reply.
    pub fn hear(&mut self, id: CanId, data: &[u8], around: Surroundings) -> Vec<(CanId, Payload)> {
        let node = self.definition.node;
        if id == node.command_id() {
            self.obey(data);
            return Vec::new();
        }
        if id != node.request_id() || self.in_use.access == Access::Listen {
            return Vec::new();
        }
        let frames = match self.conversation.hear(data) {
            Ok(Heard::Send(frames)) => frames,
            Ok(Heard::Message(message)) => {
                let answer = self.answer(&message, around);
                self.conversation.send(&answer).into_iter().collect()
            }
            Ok(Heard::Nothing) | Err(_) => Vec::new(),
        };
        let id = node.response_id();
        frames.into_iter().map(|frame| (id, frame)).collect()
    }

    /// Another module's button. Only the steering module has commands so far.
    fn obey(&mut self, data: &[u8]) {
        if let ("steering", &[1, curve]) = (self.definition.key.as_str(), data) {
            let _ = self.write(0x0100, &[curve]);
        }
    }

    /// The same messages also travel over USB.
    pub fn answer(&mut self, message: &[u8], around: Surroundings) -> Vec<u8> {
        let request = match Request::decode(message) {
            Ok(request) => request,
            Err(unrecognised) => return unrecognised.refuse(),
        };
        let answer = match &request {
            Request::Read(id) => self.read(*id, around).map(|it| Response::Value(*id, it)),
            Request::Write(id, value) => self.write(*id, value).map(|()| Response::Written(*id)),
            Request::Start(routine) => {
                match routine {
                    Routine::Save => self.saved = self.in_use.clone(),
                    Routine::Revert => self.in_use = self.saved.clone(),
                    Routine::Defaults => self.in_use.values = defaults(&self.definition),
                }
                Ok(Response::Started(*routine))
            }
            Request::Restart => {
                self.in_use = self.saved.clone();
                self.counter = 0;
                self.started = around.seconds;
                Ok(Response::Restarting)
            }
        };
        answer.unwrap_or_else(Response::Refused).encode(&request)
    }

    fn read(&self, id: u16, around: Surroundings) -> Result<Vec<u8>, Refusal> {
        if let Some(value) = self.in_use.values.get(&id) {
            return Ok(value.clone());
        }
        Ok(match id {
            uds::IDENTITY => self.announcement().encode().into(),
            uds::MODULE_KEY => self.definition.key.clone().into(),
            uds::SERIAL_NUMBER => b"SIMULATED".into(),
            uds::NODE => vec![self.definition.node.number()],
            uds::ACCESS => vec![self.in_use.access.code()],
            _ => {
                let reading = self.definition.reading(id).ok_or(Refusal::Range)?;
                let value = match reading.key.as_str() {
                    "uptime" => around.seconds - self.started,
                    "supply" => 13.8,
                    "speed" => around.kph,
                    "target" | "measured" => self.milliamps(around.kph),
                    _ => 0.0,
                };
                let value = match reading.kind {
                    Kind::Number { .. } => Value::Number(value),
                    _ => reading.kind.default_value(),
                };
                reading
                    .kind
                    .encode(&value)
                    .map_err(|_| Refusal::Conditions)?
            }
        })
    }

    fn write(&mut self, id: u16, bytes: &[u8]) -> Result<(), Refusal> {
        if id == uds::ACCESS {
            let &[code] = bytes else {
                return Err(Refusal::Length);
            };
            self.in_use.access = Access::from_code(code).ok_or(Refusal::Range)?;
            return Ok(());
        }
        let setting = self.definition.setting(id).ok_or(Refusal::Range)?;
        if fixed_length(&setting.kind).is_some_and(|length| length != bytes.len()) {
            return Err(Refusal::Length);
        }
        // Decoding checks the shape, and encoding the limits.
        let value = setting.kind.decode(bytes).map_err(|_| Refusal::Range)?;
        setting.kind.encode(&value).map_err(|_| Refusal::Range)?;
        self.in_use.values.insert(id, bytes.into());
        Ok(())
    }

    fn milliamps(&self, kph: f64) -> f64 {
        let value = |id| {
            let bytes = self.in_use.values.get(&id)?;
            self.definition.setting(id)?.kind.decode(bytes).ok()
        };
        match value(0x0100) {
            Some(Value::Choice(curve @ 1..)) => match value(0x010F + u16::from(curve)) {
                Some(Value::SteeringCurve(curve)) => f64::from(curve.milliamps_at(kph as f32)),
                _ => 0.0,
            },
            _ => 0.0,
        }
    }

    fn announcement(&self) -> Announcement {
        Announcement {
            module_type: self.definition.module_type,
            version: Version(0, 1, 0),
            access: self.in_use.access,
            unsaved: self.in_use != self.saved,
            faults: 0,
            counter: self.counter,
        }
    }
}

fn defaults(definition: &Definition) -> BTreeMap<u16, Vec<u8>> {
    let settings = definition.settings.iter();
    settings
        .flat_map(|setting| {
            let value = setting.kind.encode(&setting.kind.default_value());
            let value = value.expect("definition files are checked when they load");
            setting.ids().map(move |id| (id, value.clone()))
        })
        .collect()
}

fn fixed_length(kind: &Kind) -> Option<usize> {
    Some(match kind {
        Kind::Toggle { .. } | Kind::Choice { .. } => 1,
        Kind::Number { encoding, .. } => match encoding {
            Encoding::U8 => 1,
            Encoding::U16 | Encoding::I16 => 2,
            Encoding::U32 => 4,
        },
        Kind::SteeringCurve { .. } => e87_core::module::curve::ENCODED_LEN,
        Kind::Button => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steering() -> SimulatedModule {
        let text = include_str!("../../../../modules/steering.toml");
        SimulatedModule::new(Definition::parse(text).unwrap())
    }

    fn ask(module: &mut SimulatedModule, message: &[u8]) -> Vec<u8> {
        module.answer(message, Surroundings::default())
    }

    /// The firmware's tests ask the same questions and expect the same answers.
    #[test]
    fn answers_are_fixed() {
        let mut module = steering();
        let conversation: [(&[u8], &[u8]); 16] = [
            (&[0x22, 0xF1, 0x01], &[0x62, 0xF1, 0x01, 2]),
            (&[0x22, 0x01, 0x00], &[0x62, 0x01, 0x00, 0]),
            (&[0x2E, 0x01, 0x00, 2], &[0x6E, 0x01, 0x00]),
            (&[0x22, 0x01, 0x00], &[0x62, 0x01, 0x00, 2]),
            (&[0x31, 0x01, 0x02, 0x02], &[0x71, 0x01, 0x02, 0x02]),
            (&[0x22, 0x01, 0x00], &[0x62, 0x01, 0x00, 0]),
            // Not an option, the wrong length, no such setting, and a reading.
            (&[0x2E, 0x01, 0x00, 4], &[0x7F, 0x2E, 0x31]),
            (&[0x2E, 0x01, 0x00, 1, 1], &[0x7F, 0x2E, 0x13]),
            (&[0x2E, 0x09, 0x00, 1], &[0x7F, 0x2E, 0x31]),
            (&[0x2E, 0x03, 0x00, 0, 0], &[0x7F, 0x2E, 0x31]),
            // An access level that does not exist.
            (&[0x2E, 0x00, 0x01, 3], &[0x7F, 0x2E, 0x31]),
            // Messages that are cut short, unknown routines and other services.
            (&[0x22, 0x01], &[0x7F, 0x22, 0x13]),
            (&[0x31, 0x01, 0x09, 0x09], &[0x7F, 0x31, 0x31]),
            (&[0x31, 0x02, 0x02, 0x01], &[0x7F, 0x31, 0x31]),
            (&[0x10, 0x03], &[0x7F, 0x10, 0x11]),
            (&[0x11, 0x01], &[0x51, 0x01]),
        ];
        for (question, answer) in conversation {
            assert_eq!(ask(&mut module, question), answer, "{question:02X?}");
        }
    }

    #[test]
    fn only_saved_settings_survive_a_restart() {
        let mut module = steering();
        let active = [0x22, 0x01, 0x00];
        ask(&mut module, &[0x2E, 0x01, 0x00, 1]);
        ask(&mut module, &[0x31, 0x01, 0x02, 0x01]);
        ask(&mut module, &[0x2E, 0x01, 0x00, 3]);
        assert!(module.announcement().unsaved);
        ask(&mut module, &[0x11, 0x01]);
        assert_eq!(ask(&mut module, &active), [0x62, 0x01, 0x00, 1]);
        assert!(!module.announcement().unsaved);
    }

    #[test]
    fn a_silent_module_says_nothing() {
        let mut module = steering();
        assert!(module.announce().is_some());
        ask(&mut module, &[0x2E, 0x00, 0x01, 0]);
        assert!(module.announce().is_none());
        let request = CanId::new(0x712);
        let heard = module.hear(request, &[3, 0x22, 0xF1, 0x01], Surroundings::default());
        assert!(heard.is_empty());
    }

    #[test]
    fn a_button_can_choose_the_curve() {
        let mut module = steering();
        module.hear(CanId::new(0x732), &[1, 1], Surroundings::default());
        assert_eq!(ask(&mut module, &[0x22, 0x01, 0x00]), [0x62, 0x01, 0x00, 1]);
        assert_eq!(
            ask(&mut module, &[0x22, 0x03, 0x01]),
            [0x62, 0x03, 0x01, 0x03, 0x1F]
        );
    }
}
