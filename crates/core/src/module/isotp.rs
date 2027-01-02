//! ISO-TP (ISO 15765-2): UDS messages longer than one CAN frame.
//!
//! One end of a conversation, holding no clock and sending nothing itself. The caller passes in
//! each frame it hears and sends the frames it gets back. There are no timers here because every
//! request already has one: [`super::uds::RESPONSE_TIMEOUT_MS`].
//!
//! Covers what our modules use: 11-bit ids, unpadded frames and messages up to
//! [`MAX_MESSAGE`]. The firmware's end is the `isotp-c` library.

use thiserror::Error;

use super::uds::MAX_MESSAGE;
use crate::can::Payload;

/// Frames the sender may send before waiting to be told to go on. It bounds how much either end
/// and the hub's CAN controller must hold at once.
pub const BLOCK_SIZE: u8 = 8;

const SINGLE: u8 = 0x00;
const FIRST: u8 = 0x10;
const CONSECUTIVE: u8 = 0x20;
const FLOW_CONTROL: u8 = 0x30;

/// What the caller should do after passing in a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    Nothing,
    Send(Vec<Payload>),
    Message(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum IsoTpError {
    #[error("a message is 1 to {MAX_MESSAGE} bytes, not {0}")]
    Length(usize),
    #[error("a frame of a longer message was lost")]
    Sequence,
    #[error("the other end cannot take a message this long")]
    Overflow,
    #[error("not an ISO-TP frame")]
    Frame,
}

/// Conversations here are a question then an answer, so one end never does both at once.
#[derive(Debug, Default)]
pub enum IsoTp {
    #[default]
    Idle,
    /// Waiting to be told to go on.
    Sending { rest: Vec<u8>, sequence: u8 },
    Receiving {
        message: Vec<u8>,
        length: usize,
        sequence: u8,
        /// Frames until the sender waits for us.
        block: u8,
    },
}

impl IsoTp {
    /// Starts a message and abandons anything unfinished. Returns the frame to send now.
    pub fn send(&mut self, message: &[u8]) -> Result<Payload, IsoTpError> {
        *self = Self::Idle;
        let length = message.len();
        if length == 0 || length > MAX_MESSAGE {
            return Err(IsoTpError::Length(length));
        }
        if length <= 7 {
            return Ok(frame(&[SINGLE | length as u8], message));
        }
        let (now, rest) = message.split_at(6);
        *self = Self::Sending {
            rest: rest.into(),
            sequence: 1,
        };
        let [high, low] = (length as u16).to_be_bytes();
        Ok(frame(&[FIRST | high, low], now))
    }

    pub fn hear(&mut self, data: &[u8]) -> Result<Heard, IsoTpError> {
        let &[kind, ..] = data else {
            return Err(IsoTpError::Frame);
        };
        match (kind & 0xF0, data) {
            (SINGLE, [_, body @ ..]) => {
                *self = Self::Idle;
                let length = usize::from(kind);
                let message = body.get(..length).filter(|it| !it.is_empty());
                message
                    .map(|message| Heard::Message(message.into()))
                    .ok_or(IsoTpError::Frame)
            }
            (FIRST, &[_, low, ref body @ ..]) if body.len() == 6 => {
                let length = usize::from(u16::from_be_bytes([kind & 0x0F, low]));
                if length > MAX_MESSAGE {
                    *self = Self::Idle;
                    return Err(IsoTpError::Length(length));
                }
                *self = Self::Receiving {
                    message: body.into(),
                    length,
                    sequence: 1,
                    block: BLOCK_SIZE,
                };
                Ok(Heard::Send(vec![go_on()]))
            }
            (CONSECUTIVE, [_, body @ ..]) => self.hear_consecutive(kind & 0x0F, body),
            (FLOW_CONTROL, [_, block, ..]) => self.hear_flow_control(kind & 0x0F, *block),
            _ => Err(IsoTpError::Frame),
        }
    }

    fn hear_consecutive(&mut self, number: u8, body: &[u8]) -> Result<Heard, IsoTpError> {
        let Self::Receiving {
            message,
            length,
            sequence,
            block,
        } = self
        else {
            // The tail of a message that was given up on.
            return Ok(Heard::Nothing);
        };
        let wanted = (*length - message.len()).min(7);
        if number != *sequence || body.len() < wanted {
            *self = Self::Idle;
            return Err(IsoTpError::Sequence);
        }
        message.extend(&body[..wanted]);
        if message.len() == *length {
            let message = std::mem::take(message);
            *self = Self::Idle;
            return Ok(Heard::Message(message));
        }
        *sequence = (*sequence + 1) & 0x0F;
        *block -= 1;
        if *block > 0 {
            return Ok(Heard::Nothing);
        }
        *block = BLOCK_SIZE;
        Ok(Heard::Send(vec![go_on()]))
    }

    /// Ignores the requested gap between frames: our modules ask for none.
    fn hear_flow_control(&mut self, status: u8, block: u8) -> Result<Heard, IsoTpError> {
        let Self::Sending { rest, sequence } = self else {
            return Ok(Heard::Nothing);
        };
        match status {
            0 => {}
            1 => return Ok(Heard::Nothing),
            _ => {
                *self = Self::Idle;
                return Err(IsoTpError::Overflow);
            }
        }
        let limit = if block == 0 {
            usize::MAX
        } else {
            usize::from(block)
        };
        let mut frames = Vec::new();
        let mut sent = 0;
        for body in rest.chunks(7).take(limit) {
            frames.push(frame(&[CONSECUTIVE | *sequence], body));
            *sequence = (*sequence + 1) & 0x0F;
            sent += body.len();
        }
        rest.drain(..sent);
        if rest.is_empty() {
            *self = Self::Idle;
        }
        Ok(Heard::Send(frames))
    }
}

fn go_on() -> Payload {
    frame(&[FLOW_CONTROL, BLOCK_SIZE, 0], &[])
}

fn frame(header: &[u8], body: &[u8]) -> Payload {
    Payload::new(&[header, body].concat()).expect("ISO-TP frames are at most 8 bytes")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(frames: &[Payload]) -> Vec<String> {
        frames.iter().map(ToString::to_string).collect()
    }

    /// The same frames are checked by the firmware's tests.
    #[test]
    fn the_frames_are_fixed() {
        let mut laptop = IsoTp::default();
        let mut module = IsoTp::default();
        assert_eq!(
            laptop.send(&[0x22, 0xF1, 0x97]),
            Ok("0322F197".parse().unwrap())
        );

        // "button-pad", as the module answers.
        let answer = [&[0x62, 0xF1, 0x97], b"button-pad".as_slice()].concat();
        let first = module.send(&answer).unwrap();
        assert_eq!(first.to_string(), "100D62F197627574");
        let Ok(Heard::Send(flow)) = laptop.hear(first.as_slice()) else {
            panic!("a first frame must be answered");
        };
        assert_eq!(hex(&flow), ["300800"]);
        let Ok(Heard::Send(rest)) = module.hear(flow[0].as_slice()) else {
            panic!("the module must go on");
        };
        assert_eq!(hex(&rest), ["21746F6E2D706164"]);
        assert_eq!(laptop.hear(rest[0].as_slice()), Ok(Heard::Message(answer)));
    }

    /// Passes frames between two ends until `to` has the whole message.
    fn carry(from: &mut IsoTp, to: &mut IsoTp, message: &[u8]) -> Result<Vec<u8>, IsoTpError> {
        let mut frames = vec![from.send(message)?];
        loop {
            let mut replies = Vec::new();
            for frame in &frames {
                match to.hear(frame.as_slice())? {
                    Heard::Nothing => {}
                    Heard::Send(reply) => replies = reply,
                    Heard::Message(message) => return Ok(message),
                }
            }
            let Heard::Send(next) = from.hear(replies[0].as_slice())? else {
                panic!("the sender stopped early");
            };
            assert!(next.len() <= usize::from(BLOCK_SIZE));
            frames = next;
        }
    }

    #[test]
    fn messages_of_every_length_arrive_whole() {
        let (mut from, mut to) = (IsoTp::default(), IsoTp::default());
        for length in 1..=MAX_MESSAGE {
            let message: Vec<u8> = (0..length).map(|it| it as u8).collect();
            assert_eq!(carry(&mut from, &mut to, &message), Ok(message));
        }
        assert!(from.send(&[0; MAX_MESSAGE + 1]).is_err() && from.send(&[]).is_err());
    }

    #[test]
    fn a_lost_frame_is_noticed_and_the_next_message_still_arrives() {
        let (mut from, mut to) = (IsoTp::default(), IsoTp::default());
        to.hear(from.send(&[1; 30]).unwrap().as_slice()).unwrap();
        let Ok(Heard::Send(frames)) = from.hear(&[0x30, 0, 0]) else {
            panic!("the sender must go on");
        };
        to.hear(frames[0].as_slice()).unwrap();
        assert_eq!(to.hear(frames[2].as_slice()), Err(IsoTpError::Sequence));
        assert_eq!(to.hear(frames[3].as_slice()), Ok(Heard::Nothing));
        assert_eq!(carry(&mut from, &mut to, &[2; 30]), Ok(vec![2; 30]));
    }

    #[test]
    fn nonsense_is_refused() {
        let mut end = IsoTp::default();
        for data in [&[][..], &[0x00], &[0x05, 1], &[0x10, 20], &[0xF0, 1]] {
            assert_eq!(end.hear(data), Err(IsoTpError::Frame), "{data:?}");
        }
        assert_eq!(
            end.hear(&[0x1F, 0xFF, 0, 0, 0, 0, 0, 0]),
            Err(IsoTpError::Length(0xFFF))
        );
    }
}
