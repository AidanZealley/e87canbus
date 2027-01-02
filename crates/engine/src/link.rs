//! The connection to a hub, kept open until dropped.

use std::io::{self, ErrorKind};
use std::time::Duration;

use cancraft_core::hub::{
    CLIENT_TIMEOUT_MS, FromHub, ON_THE_CABLE, PING_INTERVAL_MS, PROTOCOL, ToHub,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{interval, sleep, timeout};

use crate::clock::now_us;

const RETRY: Duration = Duration::from_secs(1);

pub enum LinkEvent {
    Heard(FromHub),
    /// Trying again shortly. `None` when nothing is plugged in, which is not a problem.
    Lost(Option<String>),
}

pub struct Link {
    requests: mpsc::Sender<ToHub>,
    task: JoinHandle<()>,
}

impl Link {
    pub fn open(address: String, client: String) -> (Self, mpsc::Receiver<LinkEvent>) {
        let (requests, queue) = mpsc::channel(64);
        let (events, heard) = mpsc::channel(256);
        let task = tokio::spawn(keep_connected(address, client, queue, events));
        (Self { requests, task }, heard)
    }

    /// For a module's own task, which sends through the hub for as long as this link is open.
    pub fn requests(&self) -> mpsc::Sender<ToHub> {
        self.requests.clone()
    }

    /// Queues a request. It is lost if the connection drops, never sent late after a reconnect.
    pub fn send(&self, request: ToHub) -> Result<(), String> {
        self.requests
            .try_send(request)
            .map_err(|_| "the hub is not keeping up".into())
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn keep_connected(
    address: String,
    client: String,
    mut requests: mpsc::Receiver<ToHub>,
    events: mpsc::Sender<LinkEvent>,
) {
    loop {
        // Anything asked for while disconnected is stale by now.
        while requests.try_recv().is_ok() {}
        let reason = match reach(&address).await {
            Err(error) => unreached(&address, &error),
            Ok(stream) => Some(
                match converse(stream, &client, &mut requests, &events).await {
                    Ok(()) => "the hub closed the connection".into(),
                    Err(error) => error.to_string(),
                },
            ),
        };
        if events.send(LinkEvent::Lost(reason)).await.is_err() {
            return;
        }
        sleep(RETRY).await;
    }
}

/// Why there is no hub, unless it is only that none is plugged in.
fn unreached(address: &str, error: &io::Error) -> Option<String> {
    // A refusal comes from a Pi that is there and whose hub is not running.
    let is_there = error.kind() == ErrorKind::ConnectionRefused;
    (is_there || address != ON_THE_CABLE).then(|| error.to_string())
}

async fn reach(address: &str) -> io::Result<TcpStream> {
    let patience = Duration::from_millis(CLIENT_TIMEOUT_MS);
    timeout(patience, TcpStream::connect(address)).await?
}

async fn converse(
    stream: TcpStream,
    client: &str,
    requests: &mut mpsc::Receiver<ToHub>,
    events: &mpsc::Sender<LinkEvent>,
) -> io::Result<()> {
    let quiet = Duration::from_millis(CLIENT_TIMEOUT_MS);
    stream.set_nodelay(true)?;
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    let hello = ToHub::Hello {
        protocol: PROTOCOL,
        client: client.into(),
    };
    writer.write_all(encode(&hello).as_bytes()).await?;
    let mut ping = interval(Duration::from_millis(PING_INTERVAL_MS));
    let mut hub_clock = HubClock::default();
    let mut last_heard = tokio::time::Instant::now();
    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Some(line) = line? else { return Ok(()) };
                last_heard = tokio::time::Instant::now();
                let mut message = serde_json::from_str(&line)?;
                hub_clock.correct(&mut message);
                if events.send(LinkEvent::Heard(message)).await.is_err() {
                    return Ok(());
                }
            }
            Some(request) = requests.recv() => {
                writer.write_all(encode(&request).as_bytes()).await?;
            }
            _ = ping.tick() => {
                if last_heard.elapsed() > quiet {
                    return Err(io::Error::other("the hub stopped responding"));
                }
                writer.write_all(encode(&ToHub::Ping).as_bytes()).await?;
            }
        }
    }
}

/// How far the hub's clock is behind this computer's, measured once per connection so the gaps
/// between frames stay exactly as the hub timed them.
#[derive(Default)]
struct HubClock {
    behind_us: i64,
}

impl HubClock {
    fn correct(&mut self, message: &mut FromHub) {
        match message {
            FromHub::Welcome { now_us: hub, .. } => {
                self.behind_us = now_us().wrapping_sub(*hub) as i64;
            }
            FromHub::Frames { frames } => {
                for frame in frames {
                    frame.at_us = frame.at_us.saturating_add_signed(self.behind_us);
                }
            }
            _ => {}
        }
    }
}

fn encode(message: &ToHub) -> String {
    let mut line = serde_json::to_string(message).expect("hub messages always serialise");
    line.push('\n');
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use cancraft_core::can::{Bus, CanId, Frame, Payload, TimedFrame};
    use cancraft_core::hub::HubRole;

    #[test]
    fn no_hub_on_the_cable_is_no_problem_but_a_broken_one_is() {
        let failed = |address, kind: ErrorKind| unreached(address, &kind.into()).is_some();
        assert!(!failed(ON_THE_CABLE, ErrorKind::TimedOut));
        assert!(!failed(ON_THE_CABLE, ErrorKind::HostUnreachable));
        assert!(failed(ON_THE_CABLE, ErrorKind::ConnectionRefused));
        assert!(failed("car-hub.local:8735", ErrorKind::TimedOut));
    }

    #[test]
    fn frames_from_a_hub_with_a_wrong_clock_get_this_computers_time() {
        let slow_by_us = 86_400_000_000;
        let hub_now = now_us() - slow_by_us;
        let mut clock = HubClock::default();
        clock.correct(&mut FromHub::Welcome {
            protocol: PROTOCOL,
            version: String::new(),
            name: String::new(),
            role: HubRole::Car,
            now_us: hub_now,
        });
        let at = |at_us| TimedFrame {
            at_us,
            frame: Frame {
                bus: Bus::Kcan,
                id: CanId::new(0x1A0),
                data: Payload::default(),
            },
            sent: false,
        };
        let mut message = FromHub::Frames {
            frames: vec![at(hub_now), at(hub_now + 20_000)],
        };
        clock.correct(&mut message);
        let FromHub::Frames { frames } = message else {
            unreachable!()
        };
        assert!(now_us() - frames[0].at_us < 1_000_000);
        assert_eq!(frames[1].at_us - frames[0].at_us, 20_000);
    }
}
