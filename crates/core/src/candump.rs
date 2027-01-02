//! The text format of `candump -L`, which most CAN tools can open.
//!
//! ```text
//! (1798840000.123456) kcan 1A0#CFE7
//! (1798840000.143456) kcan 711#0322F197 T
//! ```
//!
//! As with `candump -x`, a trailing `T` marks a frame the hub sent.

use crate::can::{Frame, TimedFrame};

pub fn write_line(frame: &TimedFrame, out: &mut String) {
    use std::fmt::Write as _;
    let Frame { bus, id, data } = frame.frame;
    let sent = if frame.sent { " T" } else { "" };
    let (seconds, micros) = (frame.at_us / 1_000_000, frame.at_us % 1_000_000);
    let written = writeln!(
        out,
        "({seconds}.{micros:06}) {bus} {:03X}#{data}{sent}",
        id.raw()
    );
    written.expect("writing to a string always succeeds");
}

/// `None` for anything else, such as the half-written last line of a recording cut short.
pub fn parse_line(line: &str) -> Option<TimedFrame> {
    let mut words = line.split_ascii_whitespace();
    let time = words.next()?.strip_prefix('(')?.strip_suffix(')')?;
    let (seconds, micros) = time.split_once('.')?;
    if micros.len() != 6 {
        return None;
    }
    let bus = words.next()?.parse().ok()?;
    let (id, data) = words.next()?.split_once('#')?;
    Some(TimedFrame {
        at_us: seconds.parse::<u64>().ok()? * 1_000_000 + micros.parse::<u64>().ok()?,
        frame: Frame {
            bus,
            id: id.parse().ok()?,
            data: data.parse().ok()?,
        },
        sent: words.next() == Some("T"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::can::{Bus, CanId};

    #[test]
    fn lines_match_candump() {
        let frame = TimedFrame {
            at_us: 1_798_840_000_003_456,
            frame: Frame {
                bus: Bus::Kcan,
                id: CanId::new(0x0AA),
                data: "CFE7".parse().unwrap(),
            },
            sent: false,
        };
        let sent = TimedFrame {
            sent: true,
            ..frame
        };
        let mut text = String::new();
        write_line(&frame, &mut text);
        write_line(&sent, &mut text);
        assert_eq!(
            text,
            "(1798840000.003456) kcan 0AA#CFE7\n(1798840000.003456) kcan 0AA#CFE7 T\n"
        );
        let read: Vec<_> = text.lines().filter_map(parse_line).collect();
        assert_eq!(read, [frame, sent]);
        assert_eq!(parse_line("(1798840000.0034"), None);
        assert_eq!(parse_line("(1798840000.003456) kcan 0AA#CFE"), None);
    }
}
