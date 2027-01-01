//! The connection to a hub, kept open until dropped.

use std::io;
use std::time::Duration;

use e87_core::hub::{CLIENT_TIMEOUT_MS, FromHub, PING_INTERVAL_MS, PROTOCOL, ToHub};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{interval, sleep, timeout};

const RETRY: Duration = Duration::from_secs(1);

pub enum LinkEvent {
    Heard(FromHub),
    /// Trying again shortly.
    Lost(String),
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
        let ended = converse(&address, &client, &mut requests, &events).await;
        let reason = match ended {
            Ok(()) => "the hub closed the connection".into(),
            Err(error) => error.to_string(),
        };
        if events.send(LinkEvent::Lost(reason)).await.is_err() {
            return;
        }
        sleep(RETRY).await;
    }
}

async fn converse(
    address: &str,
    client: &str,
    requests: &mut mpsc::Receiver<ToHub>,
    events: &mpsc::Sender<LinkEvent>,
) -> io::Result<()> {
    let quiet = Duration::from_millis(CLIENT_TIMEOUT_MS);
    let stream = timeout(quiet, TcpStream::connect(address)).await??;
    stream.set_nodelay(true)?;
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    let hello = ToHub::Hello {
        protocol: PROTOCOL,
        client: client.into(),
    };
    writer.write_all(encode(&hello).as_bytes()).await?;
    let mut ping = interval(Duration::from_millis(PING_INTERVAL_MS));
    let mut last_heard = tokio::time::Instant::now();
    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Some(line) = line? else { return Ok(()) };
                last_heard = tokio::time::Instant::now();
                let message = serde_json::from_str(&line)?;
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

fn encode(message: &ToHub) -> String {
    let mut line = serde_json::to_string(message).expect("hub messages always serialise");
    line.push('\n');
    line
}
