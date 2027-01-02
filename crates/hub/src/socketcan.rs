//! The car's buses through Linux's own CAN support.
//!
//! An interface is up only while this process holds it open, and it is configured while down. So a
//! bus is listening silently, doing what a client asked, or off, and never anything in between.

use std::collections::BTreeMap;
use std::io::{self, ErrorKind};
use std::sync::{Arc, Weak};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cancraft_core::can::{Access, Bus, CanId, Frame, Payload, TimedFrame};
use cancraft_core::hub::Link;
use socketcan::nl::{CanBitTiming, CanCtrlModes, CanState};
use socketcan::{
    CanCtrlMode, CanDataFrame, CanFrame, CanInterface, CanSocket, EmbeddedFrame,
    InterfaceCanParams, Socket, SocketOptions, StandardId,
};
use tokio::sync::mpsc;

use crate::buses::{Buses, Health, Received};
use crate::clock::at_us;

/// Room for about two seconds of the busiest bus while the hub is held up.
const RECEIVE_BUFFER: i32 = 4 * 1024 * 1024;

pub struct SocketCan {
    /// A bus that is not here was not found, or stopped working. It is looked for every time
    /// someone asks how it is.
    open: BTreeMap<Bus, Interface>,
    received: mpsc::Sender<TimedFrame>,
}

impl SocketCan {
    pub fn start() -> (Self, Received) {
        let (received, frames) = mpsc::channel(4096);
        let mut buses = Self {
            open: BTreeMap::new(),
            received,
        };
        for bus in Bus::ALL {
            if let Err(error) = buses.find(bus) {
                eprintln!("{} is missing: {error}", bus.label());
            }
        }
        (buses, frames)
    }

    fn find(&mut self, bus: Bus) -> Result<(), String> {
        let interface = Interface::open(bus, self.received.clone())?;
        println!("{} is listening", bus.label());
        self.open.insert(bus, interface);
        Ok(())
    }

    /// Dropping it takes the link down, which is as quiet as listening.
    fn lose(&mut self, bus: Bus, why: &str) {
        eprintln!("{} stopped: {why}", bus.label());
        self.open.remove(&bus);
    }
}

impl Buses for SocketCan {
    fn set_access(&mut self, bus: Bus, access: Access) -> Result<(), String> {
        let wanted = Mode::for_access(access);
        let Some(interface) = self.open.get_mut(&bus) else {
            return match wanted {
                // It is off now, and silent whenever it is found.
                Mode::Silent => Ok(()),
                Mode::Active => Err(format!("{} was not found", bus.label())),
            };
        };
        if interface.mode == wanted {
            return Ok(());
        }
        interface.switch_to(wanted).map_err(|error| {
            self.lose(bus, &error);
            format!("{} could not be changed: {error}", bus.label())
        })
    }

    /// The kernel keeps the frames in order until the bus has room, and forgets them when the link
    /// goes down. They are reported as sent once they have been.
    fn send(&mut self, frame: Frame) -> Result<(), String> {
        let label = frame.bus.label();
        let interface = self.open.get(&frame.bus);
        let interface = interface.ok_or_else(|| format!("{label} was not found"))?;
        let id = StandardId::new(frame.id.raw()).expect("our ids are 11 bits too");
        let outgoing =
            CanDataFrame::new(id, frame.data.as_slice()).expect("our frames are 8 bytes at most");
        let sent = interface.socket.write_frame(&outgoing);
        sent.map_err(|error| match error.raw_os_error() {
            Some(libc::ENOBUFS | libc::EAGAIN) => {
                format!("{label} has too many frames waiting to be sent")
            }
            _ => format!("{label} could not send: {error}"),
        })
    }

    fn health(&mut self, bus: Bus) -> Health {
        let missing = Health {
            link: Link::Missing,
            errors: 0,
            dropped: 0,
        };
        if !self.open.contains_key(&bus) {
            // Says nothing until it works, because this happens every second.
            let _ = self.find(bus);
        }
        let Some(interface) = self.open.get(&bus) else {
            return missing;
        };
        match interface.health() {
            Ok(health) => health,
            Err(error) => {
                self.lose(bus, &error.to_string());
                missing
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Listen-only. The controller does not even acknowledge frames.
    Silent,
    Active,
}

impl Mode {
    fn for_access(access: Access) -> Self {
        match access {
            Access::Listen => Mode::Silent,
            Access::Modules | Access::Car => Mode::Active,
        }
    }
}

struct Interface {
    bus: Bus,
    mode: Mode,
    reader: JoinHandle<()>,
    /// The only lasting hold on the socket, so the reader stops without it. Dropped before `link`,
    /// whose going down wakes the reader to find that out.
    socket: Arc<CanSocket>,
    link: Up,
}

/// A link that goes down when dropped.
struct Up(CanInterface);

impl Drop for Up {
    fn drop(&mut self) {
        // It may be gone already.
        let _ = self.0.bring_down();
    }
}

impl Interface {
    fn open(bus: Bus, received: mpsc::Sender<TimedFrame>) -> Result<Self, String> {
        let link = CanInterface::open(bus.interface()).map_err(|error| error.to_string())?;
        let socket = open_socket(bus).map_err(|error| error.to_string())?;
        let socket = Arc::new(socket);
        let listening = Arc::downgrade(&socket);
        let mut interface = Self {
            bus,
            mode: Mode::Silent,
            reader: thread::spawn(move || read(bus, &listening, &received)),
            socket,
            link: Up(link),
        };
        interface.switch_to(Mode::Silent)?;
        Ok(interface)
    }

    fn switch_to(&mut self, mode: Mode) -> Result<(), String> {
        let switch = || {
            self.link.0.bring_down()?;
            // A virtual interface, as used in tests, has no controller to configure.
            if self.link.0.can_params()?.state.is_some() {
                let silent = mode == Mode::Silent;
                self.link.0.set_can_params(&InterfaceCanParams {
                    bit_timing: Some(CanBitTiming {
                        bitrate: self.bus.bitrate(),
                        ..CanBitTiming::default()
                    }),
                    ctrl_mode: Some(CanCtrlModes::from_mode(CanCtrlMode::ListenOnly, silent)),
                    // After a fault, a person decides whether to send again.
                    restart_ms: Some(0),
                    ..InterfaceCanParams::default()
                })?;
            }
            self.link.0.bring_up()?;
            // Otherwise the next frame sent could be told about the link going down just now.
            self.socket.as_raw_socket().take_error()?;
            Ok(())
        };
        switch().map_err(|error: socketcan::Error| error.to_string())?;
        self.mode = mode;
        Ok(())
    }

    fn health(&self) -> Result<Health, socketcan::Error> {
        if self.reader.is_finished() {
            return Err(io::Error::from(ErrorKind::NotConnected).into());
        }
        let details = self.link.0.details()?;
        if !details.is_up {
            return Err(io::Error::from(ErrorKind::NetworkDown).into());
        }
        let link = match details.can.state {
            Some(CanState::BusOff) => Link::BusOff,
            Some(CanState::ErrorPassive) => Link::ErrorPassive,
            _ => Link::Up,
        };
        let count = |name| self.count(name);
        Ok(Health {
            link,
            errors: count("rx_errors")? + count("tx_errors")?,
            dropped: count("rx_over_errors")?
                + count("rx_dropped")?
                + dropped_by_socket(&self.socket)?,
        })
    }

    /// One of the kernel's counters for this interface.
    fn count(&self, name: &str) -> io::Result<u64> {
        let interface = self.bus.interface();
        let text =
            std::fs::read_to_string(format!("/sys/class/net/{interface}/statistics/{name}"))?;
        text.trim().parse().map_err(io::Error::other)
    }
}

fn open_socket(bus: Bus) -> io::Result<CanSocket> {
    let socket = CanSocket::open(bus.interface())?;
    // The hub must never wait for a bus that cannot take a frame.
    socket.set_write_timeout(Duration::from_millis(1))?;
    socket.set_read_timeout(Duration::from_secs(1))?;
    socket.set_recv_timestamp(true)?;
    // The hub's own frames come back once they have really been sent.
    socket.set_recv_own_msgs(true)?;
    socket.set_socket_option_int(libc::SOL_SOCKET, libc::SO_RCVBUFFORCE, RECEIVE_BUFFER)?;
    Ok(socket)
}

/// Passes frames on, in a thread of its own, until the interface is closed or goes away.
fn read(bus: Bus, socket: &Weak<CanSocket>, received: &mpsc::Sender<TimedFrame>) {
    while let Some(socket) = socket.upgrade() {
        match read_one(bus, &socket) {
            // While the hub is busy frames wait in the kernel, which counts any it loses.
            Ok(Some(frame)) => {
                if received.blocking_send(frame).is_err() {
                    return;
                }
            }
            Ok(None) => {}
            Err(error) => match error.kind() {
                // A quiet bus, or a link that is down for a moment while access changes.
                ErrorKind::WouldBlock | ErrorKind::NetworkDown | ErrorKind::Interrupted => {}
                _ => {
                    eprintln!("{} cannot be read: {error}", bus.label());
                    return;
                }
            },
        }
    }
}

/// `None` for the kinds of frame the car does not use.
fn read_one(bus: Bus, socket: &CanSocket) -> io::Result<Option<TimedFrame>> {
    // Only the flags say whether the hub sent a frame, and reading a frame does not return them.
    let (_, flags) = socket
        .as_raw_socket()
        .recv_vectored_with_flags(&mut [], libc::MSG_PEEK)?;
    let (frame, stamp) = socket.read_frame_with_timestamp()?;
    let CanFrame::Data(frame) = frame else {
        return Ok(None);
    };
    let socketcan::Id::Standard(id) = frame.id() else {
        return Ok(None);
    };
    Ok(Some(TimedFrame {
        at_us: at_us(stamp),
        frame: Frame {
            bus,
            id: CanId::new(id.as_raw()),
            data: Payload::new(frame.data()).map_err(io::Error::other)?,
        },
        sent: flags.is_confirm(),
    }))
}

/// Frames the kernel threw away because this socket's buffer was full.
fn dropped_by_socket(socket: &CanSocket) -> io::Result<u64> {
    /// Where `SK_MEMINFO_DROPS` is in the list of `u32`s that the kernel returns.
    const DROPS: usize = 8;
    let mut info = [0; 4 * (DROPS + 1)];
    socket.get_socket_option_bytes(libc::SOL_SOCKET, libc::SO_MEMINFO, &mut info)?;
    let [.., a, b, c, d] = info;
    Ok(u32::from_ne_bytes([a, b, c, d]).into())
}
