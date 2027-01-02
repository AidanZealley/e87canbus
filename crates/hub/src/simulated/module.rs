//! A module that exists only in software, built from its definition file. It answers as the real
//! firmware does, so the app and the tests can rely on it.

use std::collections::BTreeMap;

use cancraft_core::can::{Access, CanId, Payload};
use cancraft_core::module::isotp::{Heard, IsoTp};
use cancraft_core::module::uds::{self, Refusal, Request, Response, Routine};
use cancraft_core::module::{Announcement, Definition, Encoding, Kind, REVISIONS, Value, Version};

const SAVED_ACCESS: u16 = uds::SAVED + uds::ACCESS;

/// What the readings show. The simulated car decides it.
#[derive(Debug, Clone, Copy)]
pub struct Surroundings {
    /// None when nothing on K-CAN says.
    pub kph: Option<f64>,
    pub seconds: f64,
}

/// Standing still.
impl Default for Surroundings {
    fn default() -> Self {
        Self {
            kph: Some(0.0),
            seconds: 0.0,
        }
    }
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
    /// See [`Announcement::revision`]. Only [`Self::change`] and a restart write it.
    revision: u8,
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
            revision: 0,
            conversation: IsoTp::default(),
            counter: 0,
            started: 0.0,
        }
    }

    /// Once a second, like the real thing. Nothing while it may not send.
    pub fn announce(&mut self, around: Surroundings) -> Option<(CanId, Payload)> {
        let announcement = self.announcement(around);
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
                self.change(|it| match routine {
                    Routine::Save => it.saved = it.in_use.clone(),
                    Routine::Revert => it.in_use = it.saved.clone(),
                    Routine::Defaults => it.in_use.values = defaults(&it.definition),
                });
                Ok(Response::Started(*routine))
            }
            Request::Restart => {
                self.in_use = self.saved.clone();
                self.revision = 0;
                self.counter = 0;
                self.started = around.seconds;
                Ok(Response::Restarting)
            }
        };
        answer.unwrap_or_else(Response::Refused).encode(&request)
    }

    fn change(&mut self, edit: impl FnOnce(&mut Self)) {
        let settings = |it: &Self| (it.in_use.clone(), it.saved.clone());
        let before = settings(self);
        edit(self);
        if settings(self) != before {
            self.revision = (self.revision + 1) % REVISIONS;
        }
    }

    fn read(&self, id: u16, around: Surroundings) -> Result<Vec<u8>, Refusal> {
        if let Some(value) = self.in_use.values.get(&id) {
            return Ok(value.clone());
        }
        let saved = id.checked_sub(uds::SAVED);
        if let Some(value) = saved.and_then(|id| self.saved.values.get(&id)) {
            return Ok(value.clone());
        }
        Ok(match id {
            uds::IDENTITY => self.announcement(around).encode().into(),
            uds::MODULE_KEY => self.definition.key.clone().into(),
            uds::SERIAL_NUMBER => b"SIMULATED".into(),
            uds::NODE => vec![self.definition.node.number()],
            uds::ACCESS => vec![self.in_use.access.code()],
            SAVED_ACCESS => vec![self.saved.access.code()],
            _ => {
                let reading = self.definition.reading(id).ok_or(Refusal::Range)?;
                let value = match reading.key.as_str() {
                    "uptime" => around.seconds - self.started,
                    "supply" => 13.8,
                    "speed" => around.kph.unwrap_or_default(),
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
            let access = Access::from_code(code).ok_or(Refusal::Range)?;
            self.change(|it| it.in_use.access = access);
            return Ok(());
        }
        let setting = self.definition.setting(id).ok_or(Refusal::Range)?;
        if fixed_length(&setting.kind).is_some_and(|length| length != bytes.len()) {
            return Err(Refusal::Length);
        }
        // Decoding checks the shape, and encoding the limits.
        let value = setting.kind.decode(bytes).map_err(|_| Refusal::Range)?;
        setting.kind.encode(&value).map_err(|_| Refusal::Range)?;
        self.change(|it| {
            it.in_use.values.insert(id, bytes.into());
        });
        Ok(())
    }

    /// None at all without a road speed, as in the firmware.
    fn milliamps(&self, kph: Option<f64>) -> f64 {
        let Some(kph) = kph else { return 0.0 };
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

    fn announcement(&self, around: Surroundings) -> Announcement {
        let mut faults = self.definition.faults.iter();
        let no_speed = faults.find(|it| it.key == "speed" && around.kph.is_none());
        Announcement {
            module_type: self.definition.module_type,
            version: Version(0, 1, 0),
            access: self.in_use.access,
            unsaved: self.in_use != self.saved,
            revision: self.revision,
            faults: no_speed.map_or(0, |it| 1 << it.bit),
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
        Kind::SteeringCurve { .. } => cancraft_core::module::curve::ENCODED_LEN,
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
        let conversation: [(&[u8], &[u8]); 20] = [
            (&[0x22, 0xF1, 0x01], &[0x62, 0xF1, 0x01, 2]),
            (&[0x22, 0x01, 0x00], &[0x62, 0x01, 0x00, 0]),
            (&[0x2E, 0x01, 0x00, 2], &[0x6E, 0x01, 0x00]),
            (&[0x22, 0x01, 0x00], &[0x62, 0x01, 0x00, 2]),
            // Saved values can be read but not written.
            (&[0x22, 0x81, 0x00], &[0x62, 0x81, 0x00, 0]),
            (&[0x2E, 0x81, 0x00, 2], &[0x7F, 0x2E, 0x31]),
            (&[0x2E, 0x80, 0x01, 2], &[0x7F, 0x2E, 0x31]),
            (&[0x22, 0x89, 0x00], &[0x7F, 0x22, 0x31]),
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

    /// The firmware's tests do the same and expect the same announcements. The state byte is five
    /// bits of revision, one for unsaved and two of access.
    #[test]
    fn every_real_change_moves_the_revision() {
        let mut module = steering();
        let mut expect = |request: &[u8], state: u8| {
            ask(&mut module, request);
            let announced = [0x62, 0xF1, 0x00, 1, 2, 0, 1, 0, state, 0, 0];
            let answer = ask(&mut module, &[0x22, 0xF1, 0x00]);
            assert_eq!(answer, announced, "after {request:02X?}");
        };
        let (save, revert, defaults) = (
            [0x31, 1, 0x02, 0x01],
            [0x31, 1, 0x02, 0x02],
            [0x31, 1, 0x02, 0x03],
        );
        expect(&[0x2E, 0x01, 0x00, 0], 0b0000_0001);
        expect(&[0x2E, 0x01, 0x00, 2], 0b0000_1101);
        expect(&[0x2E, 0x01, 0x00, 2], 0b0000_1101);
        expect(&[0x2E, 0x01, 0x00, 4], 0b0000_1101);
        expect(&save, 0b0001_0001);
        expect(&save, 0b0001_0001);
        expect(&defaults, 0b0001_1101);
        expect(&revert, 0b0010_0001);
        expect(&revert, 0b0010_0001);
        // Access counts like any other setting.
        expect(&[0x2E, 0x00, 0x01, 2], 0b0010_1110);
        expect(&[0x2E, 0x00, 0x01, 2], 0b0010_1110);
        expect(&save, 0b0011_0010);
        for count in 7..32 {
            expect(&[0x2E, 0x01, 0x00, count % 2], (count << 3) | 0b110);
        }
        expect(&[0x2E, 0x01, 0x00, 0], 0b0000_0110);
        expect(&[0x11, 0x01], 0b0000_0010);
    }

    #[test]
    fn only_saved_settings_survive_a_restart() {
        let mut module = steering();
        let active = [0x22, 0x01, 0x00];
        ask(&mut module, &[0x2E, 0x01, 0x00, 1]);
        ask(&mut module, &[0x31, 0x01, 0x02, 0x01]);
        ask(&mut module, &[0x2E, 0x01, 0x00, 3]);
        assert!(module.announcement(Surroundings::default()).unsaved);
        ask(&mut module, &[0x11, 0x01]);
        assert_eq!(ask(&mut module, &active), [0x62, 0x01, 0x00, 1]);
        assert!(!module.announcement(Surroundings::default()).unsaved);
    }

    #[test]
    fn saved_access_is_read_beside_the_one_in_use() {
        let mut module = steering();
        let saved = [0x22, 0x80, 0x01];
        ask(&mut module, &[0x2E, 0x00, 0x01, 2]);
        assert_eq!(ask(&mut module, &[0x22, 0x00, 0x01]), [0x62, 0x00, 0x01, 2]);
        assert_eq!(ask(&mut module, &saved), [0x62, 0x80, 0x01, 1]);
        ask(&mut module, &[0x31, 0x01, 0x02, 0x01]);
        assert_eq!(ask(&mut module, &saved), [0x62, 0x80, 0x01, 2]);
    }

    #[test]
    fn a_silent_module_says_nothing() {
        let mut module = steering();
        assert!(module.announce(Surroundings::default()).is_some());
        ask(&mut module, &[0x2E, 0x00, 0x01, 0]);
        assert!(module.announce(Surroundings::default()).is_none());
        let request = CanId::new(0x712);
        let heard = module.hear(request, &[3, 0x22, 0xF1, 0x01], Surroundings::default());
        assert!(heard.is_empty());
    }

    #[test]
    fn a_button_can_choose_the_curve() {
        let mut module = steering();
        module.hear(CanId::new(0x732), &[1, 1], Surroundings::default());
        assert_eq!(module.announcement(Surroundings::default()).revision, 1);
        assert_eq!(ask(&mut module, &[0x22, 0x01, 0x00]), [0x62, 0x01, 0x00, 1]);
        assert_eq!(
            ask(&mut module, &[0x22, 0x03, 0x01]),
            [0x62, 0x03, 0x01, 0x03, 0x1F]
        );
    }
}
