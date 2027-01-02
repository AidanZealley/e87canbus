use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use cancraft_core::can::{Access, Bus, Frame, TimedFrame};
use cancraft_core::hub::{
    BusStatus, CLIENT_TIMEOUT_MS, FASTEST_REPEAT_MS, FromHub, HubRole, Link, PROTOCOL,
    RepeatingFrame, ToHub,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::{Instant, interval, sleep_until, timeout};

use crate::buses::{Buses, Received};
use crate::clock::now_us;

/// How often frames are passed on. Below one screen refresh at 60 Hz it gains nothing.
const FLUSH: Duration = Duration::from_millis(16);
/// Messages a slow client may fall behind by before it starts losing frames.
const CLIENT_BACKLOG: usize = 256;

pub struct Identity {
    pub name: String,
    pub role: HubRole,
}

type ClientId = u64;
/// One encoded line, shared by every client it goes to.
type Outgoing = Arc<str>;

enum Event {
    Joined(ClientId, String, mpsc::Sender<Outgoing>),
    Asked(ClientId, ToHub),
    Left(ClientId),
}

/// Runs until the listener fails or the buses stop.
pub async fn serve(
    listener: TcpListener,
    identity: Identity,
    buses: impl Buses,
    mut received: Received,
) -> io::Result<()> {
    let (events, mut inbox) = mpsc::channel(256);
    let mut hub = Hub::new(identity, buses);
    let mut flush = interval(FLUSH);
    let mut status = interval(Duration::from_secs(1));
    let mut next_client = 0;
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                next_client += 1;
                tokio::spawn(client(next_client, stream, events.clone()));
            }
            Some(event) = inbox.recv() => hub.handle(event),
            frame = received.recv() => match frame {
                Some(frame) => hub.seen(frame),
                None => return Ok(()),
            },
            _ = until(hub.next_repeat()) => hub.send_repeats(),
            _ = flush.tick() => hub.flush(),
            _ = status.tick() => hub.publish_buses(),
        }
    }
}

async fn until(due: Option<Instant>) {
    match due {
        Some(due) => sleep_until(due).await,
        None => std::future::pending().await,
    }
}

struct Client {
    name: String,
    outgoing: mpsc::Sender<Outgoing>,
    /// Frames this client missed by falling behind.
    missed: BTreeMap<Bus, u64>,
}

/// Who may send on a bus, and what it repeats there. `holder` is set exactly when access is above `Listen`.
#[derive(Default)]
struct Grant {
    holder: Option<(ClientId, Access)>,
    received: u64,
    sent: u64,
    /// Sent again and again for the holder, so they end when it stops holding the bus.
    repeats: Vec<Repeat>,
}

struct Repeat {
    frame: RepeatingFrame,
    due: Instant,
}

impl Grant {
    fn access(&self) -> Access {
        self.holder.map_or(Access::Listen, |(_, access)| access)
    }
}

struct Hub<B> {
    identity: Identity,
    buses: B,
    clients: BTreeMap<ClientId, Client>,
    grants: BTreeMap<Bus, Grant>,
    pending: Vec<TimedFrame>,
}

impl<B: Buses> Hub<B> {
    fn new(identity: Identity, buses: B) -> Self {
        Self {
            identity,
            buses,
            clients: BTreeMap::new(),
            grants: Bus::ALL.map(|bus| (bus, Grant::default())).into(),
            pending: Vec::new(),
        }
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Joined(id, name, outgoing) => {
                let client = Client {
                    name,
                    outgoing,
                    missed: BTreeMap::new(),
                };
                self.clients.insert(id, client);
                self.tell(
                    id,
                    &FromHub::Welcome {
                        protocol: PROTOCOL,
                        version: env!("CARGO_PKG_VERSION").into(),
                        name: self.identity.name.clone(),
                        role: self.identity.role,
                        now_us: now_us(),
                    },
                );
                self.publish_buses();
            }
            Event::Left(id) => {
                self.clients.remove(&id);
                for bus in Bus::ALL {
                    if self.holds(id, bus) {
                        self.release(bus);
                    }
                }
                self.publish_buses();
            }
            Event::Asked(id, request) => {
                if let Err(reason) = self.fulfil(id, request) {
                    self.tell(id, &FromHub::Refused { reason });
                }
            }
        }
    }

    fn fulfil(&mut self, id: ClientId, request: ToHub) -> Result<(), String> {
        match request {
            ToHub::Hello { .. } => Err("already connected".into()),
            ToHub::Ping => {
                self.tell(id, &FromHub::Pong);
                Ok(())
            }
            ToHub::SetAccess { bus, access } => self.set_access(id, bus, access),
            ToHub::Send { frames } => self.send(id, &frames),
            ToHub::SetRepeating { frames } => self.set_repeating(id, &frames),
            ToHub::Play { frames } => self.play(id, &frames),
        }
    }

    fn set_access(&mut self, id: ClientId, bus: Bus, access: Access) -> Result<(), String> {
        if access > bus.highest_access() {
            return Err(format!("{} is read-only", bus.label()));
        }
        // Anyone may make a bus safer, including by taking it from whoever turned sending on.
        if access == Access::Listen {
            self.release(bus);
            self.publish_buses();
            return Ok(());
        }
        if let Some((holder, _)) = self.grants[&bus].holder.filter(|(holder, _)| *holder != id) {
            return Err(format!(
                "{} is already in use by {}",
                bus.label(),
                self.clients[&holder].name
            ));
        }
        self.buses.set_access(bus, access)?;
        self.grant(bus).holder = Some((id, access));
        self.publish_buses();
        Ok(())
    }

    /// Checks every frame before sending any, so a refused request has no effect.
    fn send(&mut self, id: ClientId, frames: &[Frame]) -> Result<(), String> {
        self.check_may_send(id, frames)?;
        frames.iter().try_for_each(|frame| self.buses.send(*frame))
    }

    fn play(&mut self, id: ClientId, frames: &[Frame]) -> Result<(), String> {
        if self.identity.role == HubRole::Car {
            return Err("a hub in the car never plays recordings".into());
        }
        self.check_may_send(id, frames)?;
        // One full bus must not hold up the other, so every frame gets its chance.
        let sent: Vec<_> = frames.iter().map(|it| self.buses.send(*it)).collect();
        sent.into_iter().collect()
    }

    fn set_repeating(&mut self, id: ClientId, frames: &[RepeatingFrame]) -> Result<(), String> {
        if self.identity.role == HubRole::Car && !frames.is_empty() {
            return Err("a hub in the car never repeats frames".into());
        }
        if frames.iter().any(|it| it.every_ms < FASTEST_REPEAT_MS) {
            return Err(format!(
                "frames repeat every {FASTEST_REPEAT_MS} ms at most"
            ));
        }
        let plain: Vec<Frame> = frames.iter().map(|it| it.frame).collect();
        self.check_may_send(id, &plain)?;
        let now = Instant::now();
        for bus in Bus::ALL {
            if self.holds(id, bus) {
                let on_bus = frames.iter().filter(|it| it.frame.bus == bus);
                let mut before = std::mem::take(&mut self.grant(bus).repeats);
                self.grant(bus).repeats = on_bus
                    .map(|it| {
                        // New data keeps the old rhythm. Sent at once, it could follow the last
                        // frame too closely for whoever checks how fast a value changes.
                        let same = before
                            .iter()
                            .position(|old| old.frame.frame.id == it.frame.id);
                        let every = Duration::from_millis(it.every_ms.into());
                        let due = same.map_or(now, |at| before.remove(at).due.min(now + every));
                        Repeat { frame: *it, due }
                    })
                    .collect();
            }
        }
        Ok(())
    }

    /// When the next repeat is due, if anything is repeating.
    fn next_repeat(&self) -> Option<Instant> {
        let repeats = self.grants.values().flat_map(|grant| &grant.repeats);
        repeats.map(|it| it.due).min()
    }

    fn send_repeats(&mut self) {
        let now = Instant::now();
        for repeat in self.grants.values_mut().flat_map(|it| &mut it.repeats) {
            if repeat.due > now {
                continue;
            }
            // A full or faulty bus shows in its status. Trying again when next due is right.
            let _ = self.buses.send(repeat.frame.frame);
            let every = Duration::from_millis(repeat.frame.every_ms.into());
            // Keeps the rhythm, but does not rush to catch up after a pause.
            repeat.due = (repeat.due + every).max(now);
        }
    }

    fn check_may_send(&self, id: ClientId, frames: &[Frame]) -> Result<(), String> {
        for frame in frames {
            if !self.holds(id, frame.bus) {
                return Err(format!("sending is off for {}", frame.bus.label()));
            }
            if !self.grants[&frame.bus].access().permits(frame.id) {
                return Err(format!(
                    "{} is one of the car's ids, and only module ids are allowed on {}",
                    frame.id,
                    frame.bus.label()
                ));
            }
        }
        Ok(())
    }

    fn holds(&self, id: ClientId, bus: Bus) -> bool {
        self.grants[&bus]
            .holder
            .is_some_and(|(holder, _)| holder == id)
    }

    fn release(&mut self, bus: Bus) {
        let grant = self.grant(bus);
        grant.holder = None;
        grant.repeats.clear();
        if let Err(error) = self.buses.set_access(bus, Access::Listen) {
            eprintln!("could not return {bus} to listen-only: {error}");
        }
    }

    fn grant(&mut self, bus: Bus) -> &mut Grant {
        self.grants.entry(bus).or_default()
    }

    fn seen(&mut self, frame: TimedFrame) {
        let grant = self.grant(frame.frame.bus);
        if frame.sent {
            grant.sent += 1;
        } else {
            grant.received += 1;
        }
        self.pending.push(frame);
    }

    fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let frames = std::mem::take(&mut self.pending);
        let message = encode(&FromHub::Frames {
            frames: frames.clone(),
        });
        for client in self.clients.values_mut() {
            if client.outgoing.try_send(message.clone()).is_err() {
                for frame in &frames {
                    *client.missed.entry(frame.frame.bus).or_default() += 1;
                }
            }
        }
    }

    fn publish_buses(&mut self) {
        let health = Bus::ALL.map(|bus| (bus, self.buses.health(bus)));
        for (bus, health) in &health {
            self.release_if_broken(*bus, health.link);
        }
        let buses: Vec<BusStatus> = health
            .into_iter()
            .map(|(bus, health)| {
                let grant = &self.grants[&bus];
                BusStatus {
                    bus,
                    link: health.link,
                    access: grant.access(),
                    held_by: grant
                        .holder
                        .and_then(|(id, _)| self.clients.get(&id))
                        .map(|client| client.name.clone()),
                    received: grant.received,
                    sent: grant.sent,
                    errors: health.errors,
                    dropped: health.dropped,
                }
            })
            .collect();
        for client in self.clients.values() {
            let mut buses = buses.clone();
            for status in &mut buses {
                status.dropped += client.missed.get(&status.bus).copied().unwrap_or_default();
            }
            // A full client gets the next one, a second later.
            let _ = client.outgoing.try_send(encode(&FromHub::Buses { buses }));
        }
    }

    /// A bus that stopped working comes back listening, so nobody may go on thinking they can send.
    fn release_if_broken(&mut self, bus: Bus, link: Link) {
        let why = match link {
            Link::Up | Link::ErrorPassive => return,
            Link::BusOff => "switched itself off after too many errors",
            Link::Missing => "stopped working",
        };
        if let Some((holder, _)) = self.grants[&bus].holder {
            self.release(bus);
            let reason = format!("{} {why}, so it is only listening now", bus.label());
            self.tell(holder, &FromHub::Refused { reason });
        }
    }

    fn tell(&self, id: ClientId, message: &FromHub) {
        if let Some(client) = self.clients.get(&id) {
            let _ = client.outgoing.try_send(encode(message));
        }
    }
}

fn encode(message: &FromHub) -> Outgoing {
    let mut line = serde_json::to_string(message).expect("hub messages always serialise");
    line.push('\n');
    line.into()
}

async fn client(id: ClientId, stream: TcpStream, events: mpsc::Sender<Event>) {
    // Small messages matter more than throughput here.
    let _ = stream.set_nodelay(true);
    let (reader, writer) = stream.into_split();
    let (outgoing, queue) = mpsc::channel(CLIENT_BACKLOG);
    let writing = tokio::spawn(write(writer, queue));
    if let Err(error) = read(id, reader, outgoing, &events).await {
        eprintln!("client {id}: {error}");
    }
    let _ = events.send(Event::Left(id)).await;
    writing.abort();
}

async fn write(mut writer: OwnedWriteHalf, mut queue: mpsc::Receiver<Outgoing>) {
    while let Some(line) = queue.recv().await {
        if writer.write_all(line.as_bytes()).await.is_err() {
            return;
        }
    }
}

/// Returns when the client hangs up, goes quiet or breaks the protocol.
async fn read(
    id: ClientId,
    reader: OwnedReadHalf,
    outgoing: mpsc::Sender<Outgoing>,
    events: &mpsc::Sender<Event>,
) -> io::Result<()> {
    let mut lines = BufReader::new(reader).lines();
    let quiet = Duration::from_millis(CLIENT_TIMEOUT_MS);
    let mut greeting = Some(outgoing);
    while let Some(line) = timeout(quiet, lines.next_line()).await?? {
        let message = serde_json::from_str(&line)?;
        let event = match (greeting.take(), message) {
            (Some(outgoing), ToHub::Hello { protocol, client }) => {
                if protocol != PROTOCOL {
                    let reason = format!("this hub speaks protocol {PROTOCOL}, not {protocol}");
                    let _ = outgoing.send(encode(&FromHub::Refused { reason })).await;
                    // Let the writer deliver the reason before the connection closes.
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    return Ok(());
                }
                Event::Joined(id, client, outgoing)
            }
            (Some(_), _) => return Err(io::Error::other("the first message must be hello")),
            (None, message) => Event::Asked(id, message),
        };
        if events.send(event).await.is_err() {
            return Ok(());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use cancraft_core::can::CanId;

    use super::*;
    use crate::buses::Health;

    /// Remembers what it was asked for, and has whatever fault it is given.
    struct Faulty {
        link: Link,
        access: BTreeMap<Bus, Access>,
    }

    impl Buses for Faulty {
        fn set_access(&mut self, bus: Bus, access: Access) -> Result<(), String> {
            self.access.insert(bus, access);
            Ok(())
        }

        fn send(&mut self, _: Frame) -> Result<(), String> {
            Ok(())
        }

        fn health(&mut self, _: Bus) -> Health {
            Health {
                link: self.link,
                errors: 0,
                dropped: 0,
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_repeat_keeps_its_rhythm_when_its_data_changes() {
        let identity = Identity {
            name: "Hub".into(),
            role: HubRole::Bench,
        };
        let access = BTreeMap::new();
        let mut hub = Hub::new(
            identity,
            Faulty {
                link: Link::Up,
                access,
            },
        );
        hub.handle(Event::Joined(1, "Laptop".into(), mpsc::channel(16).0));
        hub.set_access(1, Bus::Kcan, Access::Car).unwrap();
        let repeat = |id, data: &str, every_ms| RepeatingFrame {
            frame: Frame {
                bus: Bus::Kcan,
                id: CanId::new(id),
                data: data.parse().unwrap(),
            },
            every_ms,
        };
        let ms = Duration::from_millis;
        let started = Instant::now();
        let due = |hub: &Hub<Faulty>| {
            let repeats = &hub.grants[&Bus::Kcan].repeats;
            let due = repeats.iter().map(|it| it.due - started);
            due.collect::<Vec<_>>()
        };
        hub.set_repeating(1, &[repeat(0x1A0, "01", 20), repeat(0x19E, "01", 200)])
            .unwrap();
        hub.send_repeats();
        tokio::time::advance(ms(5)).await;
        hub.set_repeating(1, &[repeat(0x1A0, "02", 20), repeat(0x19E, "01", 200)])
            .unwrap();
        assert_eq!(due(&hub), [ms(20), ms(200)]);
        // A quicker rhythm starts now. So does something new.
        hub.set_repeating(1, &[repeat(0x19E, "01", 10), repeat(0x0AA, "01", 100)])
            .unwrap();
        assert_eq!(due(&hub), [ms(15), ms(5)]);
    }

    #[test]
    fn a_hub_in_the_car_never_stands_in_for_it() {
        let frame = Frame {
            bus: Bus::Kcan,
            id: cancraft_core::can::CanId::new(0x1A0),
            data: Default::default(),
        };
        let play = || ToHub::Play {
            frames: vec![frame],
        };
        let repeat = || ToHub::SetRepeating {
            frames: vec![RepeatingFrame {
                frame,
                every_ms: 20,
            }],
        };
        for (role, allowed) in [(HubRole::Car, false), (HubRole::Bench, true)] {
            let identity = Identity {
                name: "Hub".into(),
                role,
            };
            let access = BTreeMap::new();
            let link = Link::Up;
            let mut hub = Hub::new(identity, Faulty { link, access });
            hub.handle(Event::Joined(1, "Laptop".into(), mpsc::channel(16).0));
            hub.set_access(1, Bus::Kcan, Access::Car).unwrap();
            assert_eq!(hub.fulfil(1, play()).is_ok(), allowed);
            assert_eq!(hub.fulfil(1, repeat()).is_ok(), allowed);
        }
    }

    #[test]
    fn a_bus_that_fails_goes_back_to_listening_and_its_holder_is_told() {
        for fault in [Link::BusOff, Link::Missing] {
            let identity = Identity {
                name: "Hub".into(),
                role: HubRole::Car,
            };
            let access = BTreeMap::new();
            let link = Link::Up;
            let mut hub = Hub::new(identity, Faulty { link, access });
            let (outgoing, mut told) = mpsc::channel(16);
            hub.handle(Event::Joined(1, "Laptop".into(), outgoing));
            hub.set_access(1, Bus::Kcan, Access::Modules).unwrap();
            hub.publish_buses();
            assert!(hub.holds(1, Bus::Kcan));

            hub.buses.link = fault;
            hub.publish_buses();
            assert_eq!(hub.buses.access[&Bus::Kcan], Access::Listen);
            assert!(!hub.holds(1, Bus::Kcan));
            let told: Vec<_> = std::iter::from_fn(|| told.try_recv().ok()).collect();
            assert!(told.iter().any(|line| line.contains("refused")));
        }
    }
}
