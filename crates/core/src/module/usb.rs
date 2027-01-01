//! UDS messages as text lines on a module's USB serial port, at 115200 baud.
//!
//! `>` starts a request and `<` a response, followed by hex and a CRC: `>22F197*F794`. Every
//! other line, including the ESP32's own boot messages, is the module's debug log.

use crate::can::parse_hex;

pub const BAUD: u32 = 115_200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Request(Vec<u8>),
    Response(Vec<u8>),
    Log(String),
    /// Looked like a message but failed its check. Show it rather than hiding a bad cable.
    Damaged(String),
}

pub fn encode_request(message: &[u8]) -> String {
    encode('>', message)
}

pub fn encode_response(message: &[u8]) -> String {
    encode('<', message)
}

fn encode(marker: char, message: &[u8]) -> String {
    let hex: String = message.iter().map(|byte| format!("{byte:02X}")).collect();
    format!("{marker}{hex}*{:04X}\n", crc16(message))
}

pub fn decode(line: &str) -> Line {
    let line = line.trim_end();
    let (wrap, body): (fn(Vec<u8>) -> Line, _) = if let Some(body) = line.strip_prefix('>') {
        (Line::Request, body)
    } else if let Some(body) = line.strip_prefix('<') {
        (Line::Response, body)
    } else {
        return Line::Log(line.into());
    };
    let message = body.split_once('*').and_then(|(hex, check)| {
        let message = parse_hex(hex).ok()?;
        let check = u16::from_str_radix(check, 16).ok()?;
        (!message.is_empty() && crc16(&message) == check).then_some(message)
    });
    message.map_or_else(|| Line::Damaged(line.into()), wrap)
}

/// CRC-16/CCITT-FALSE.
fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0xFFFF, |crc, byte| {
        (0..8).fold(crc ^ u16::from(*byte) << 8, |crc, _| {
            if crc & 0x8000 == 0 {
                crc << 1
            } else {
                crc << 1 ^ 0x1021
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crc_is_the_standard_one() {
        assert_eq!(crc16(b"123456789"), 0x29B1);
    }

    #[test]
    fn messages_share_the_port_with_the_debug_log() {
        let line = encode_request(&[0x22, 0xF1, 0x97]);
        // The firmware's tests read the same line.
        assert_eq!(line, ">22F197*F794\n");
        assert_eq!(decode(&line), Line::Request(vec![0x22, 0xF1, 0x97]));
        assert_eq!(
            decode("rst:0x1 (POWERON)\r\n"),
            Line::Log("rst:0x1 (POWERON)".into())
        );
        assert!(matches!(
            decode(&line.replace("F197", "F198")),
            Line::Damaged(_)
        ));
        assert!(matches!(decode("<62"), Line::Damaged(_)));
    }
}
