//! The hub's CAN code against the kernel's own virtual interfaces. Run with `scripts/test-can.sh`,
//! which gives the tests a network of their own, so they cannot touch a real bus.
#![cfg(target_os = "linux")]

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cancraft_core::can::{Access, Bus, CanId, Frame, TimedFrame};
use cancraft_core::hub::Link;
use cancraft_hub::buses::{Buses, Received};
use cancraft_hub::socketcan::SocketCan;
use socketcan::{CanFrame, CanInterface, CanSocket, EmbeddedFrame, Socket, StandardId};
use tokio::time::timeout;

/// A virtual bus with somebody else on it.
struct Wire {
    link: Option<CanInterface>,
    other: CanSocket,
}

impl Wire {
    fn new(bus: Bus) -> Self {
        let link = CanInterface::create_vcan(bus.interface(), None).unwrap();
        let other = CanSocket::open(bus.interface()).unwrap();
        other.set_read_timeout(Duration::from_secs(2)).unwrap();
        Self {
            link: Some(link),
            other,
        }
    }

    fn all() -> [Self; 3] {
        Bus::ALL.map(Self::new)
    }

    fn say(&self, id: u16, data: &[u8]) {
        let id = StandardId::new(id).unwrap();
        let frame = CanFrame::new(id, data).unwrap();
        self.forget_restarts();
        self.other.write_frame_insist(&frame).unwrap();
    }

    /// The hub takes the link down to change it, which everyone else on it is told about once.
    fn forget_restarts(&self) {
        self.other.as_raw_socket().take_error().unwrap();
    }

    fn hear(&self) -> Vec<u8> {
        self.forget_restarts();
        self.other.read_frame().unwrap().data().to_vec()
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        let _ = self.link.take().unwrap().delete();
    }
}

fn frame(bus: Bus, id: u16, data: &[u8]) -> Frame {
    Frame {
        bus,
        id: CanId::new(id),
        data: cancraft_core::can::Payload::new(data).unwrap(),
    }
}

async fn next(received: &mut Received) -> TimedFrame {
    let next = timeout(Duration::from_secs(2), received.recv()).await;
    next.expect("nothing arrived").unwrap()
}

#[tokio::test]
#[ignore = "needs a network of its own: scripts/test-can.sh"]
async fn frames_arrive_with_their_bus_and_the_time_the_kernel_saw_them() {
    let [kcan, _ptcan, fcan] = Wire::all();
    let (mut buses, mut received) = SocketCan::start();
    for bus in Bus::ALL {
        assert_eq!(buses.health(bus).link, Link::Up);
    }
    let now = || SystemTime::now().duration_since(UNIX_EPOCH).unwrap();

    kcan.say(0x1A0, &[1, 2, 3]);
    let sent_at = now();
    // Time spent waiting for the hub must not count.
    std::thread::sleep(Duration::from_millis(300));
    let first = next(&mut received).await;
    fcan.say(0x0C4, &[]);
    let second = next(&mut received).await;

    assert_eq!(first.frame, frame(Bus::Kcan, 0x1A0, &[1, 2, 3]));
    assert_eq!(second.frame, frame(Bus::Fcan, 0x0C4, &[]));
    assert!(!first.sent && !second.sent);
    let out = first.at_us.abs_diff(sent_at.as_micros() as u64);
    assert!(out < 50_000, "{out} µs out");
}

#[tokio::test]
#[ignore = "needs a network of its own: scripts/test-can.sh"]
async fn eight_frames_at_once_are_sent_in_order_and_come_back_as_sent() {
    let [kcan, ..] = Wire::all();
    let (mut buses, mut received) = SocketCan::start();
    buses.set_access(Bus::Kcan, Access::Modules).unwrap();
    for n in 0..8 {
        buses.send(frame(Bus::Kcan, 0x711, &[n])).unwrap();
    }
    for n in 0..8 {
        assert_eq!(kcan.hear(), [n]);
        let echo = next(&mut received).await;
        assert!(echo.sent);
        assert_eq!(echo.frame, frame(Bus::Kcan, 0x711, &[n]));
    }
    // Still working after going back.
    buses.set_access(Bus::Kcan, Access::Listen).unwrap();
    kcan.say(0x1A0, &[9]);
    assert!(!next(&mut received).await.sent);
}

#[tokio::test]
#[ignore = "needs a network of its own: scripts/test-can.sh"]
async fn every_frame_lost_while_the_hub_is_held_up_is_counted() {
    const SAID: u64 = 60_000;
    let [kcan, ..] = Wire::all();
    let (mut buses, mut received) = SocketCan::start();
    for _ in 0..SAID {
        kcan.say(0x1A0, &[0; 8]);
    }
    let mut arrived = 0;
    while let Ok(Some(_)) = timeout(Duration::from_millis(300), received.recv()).await {
        arrived += 1;
    }
    let lost = buses.health(Bus::Kcan).dropped;
    assert!(lost > 0, "the test did not say enough");
    assert_eq!(arrived + lost, SAID);
}

#[tokio::test]
#[ignore = "needs a network of its own: scripts/test-can.sh"]
async fn a_bus_that_disappears_is_missing_until_it_returns() {
    let [kcan, _ptcan, _fcan] = Wire::all();
    let (mut buses, mut received) = SocketCan::start();
    buses.set_access(Bus::Kcan, Access::Modules).unwrap();
    drop(kcan);
    assert_eq!(buses.health(Bus::Kcan).link, Link::Missing);
    assert!(buses.send(frame(Bus::Kcan, 0x711, &[])).is_err());
    assert!(buses.set_access(Bus::Kcan, Access::Modules).is_err());
    assert_eq!(buses.set_access(Bus::Kcan, Access::Listen), Ok(()));

    let kcan = Wire::new(Bus::Kcan);
    assert_eq!(buses.health(Bus::Kcan).link, Link::Up);
    kcan.say(0x1A0, &[7]);
    assert_eq!(next(&mut received).await.frame.data.as_slice(), [7]);
}

#[tokio::test]
#[ignore = "needs a network of its own: scripts/test-can.sh"]
async fn links_are_down_when_the_hub_is_not_running() {
    let [kcan, ..] = Wire::all();
    let is_up = || kcan.link.as_ref().unwrap().details().unwrap().is_up;
    assert!(!is_up());
    let hub = SocketCan::start();
    assert!(is_up());
    drop(hub);
    assert!(!is_up());
}
