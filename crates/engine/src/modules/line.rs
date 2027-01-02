//! The two ways to reach a module. Either carries the same UDS messages.

use std::sync::Arc;

use e87_core::can::{Access, Bus, CanId, Frame, Payload};
use e87_core::hub::ToHub;
use e87_core::module::isotp::{Heard, IsoTp};
use e87_core::module::usb::{self, Line as UsbText};
use e87_core::module::{Announcement, Node};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, watch};

use crate::state::State;

/// Something a module said.
#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// A UDS message.
    Message(Vec<u8>),
    Announcement(Announcement),
    /// A line of its debug log, or damage worth showing beside it.
    Log(String),
}

/// Why nothing more can be said or heard.
#[derive(Debug)]
pub enum Gone {
    /// The engine dropped its end.
    Closed,
    Broken(String),
}

pub enum Line {
    Can(CanLine),
    Usb(UsbLine),
}

impl Line {
    pub async fn send(&mut self, message: &[u8]) -> Result<(), Gone> {
        match self {
            Line::Can(line) => line.send(message),
            Line::Usb(line) => line.send(message).await,
        }
    }

    /// Whether anything sent now would reach the module. Ask before sending anything that nobody
    /// asked for, as the hub's refusal would be shown to the person.
    pub fn may_send(&self) -> bool {
        match self {
            Line::Can(line) => line.may_send.now(),
            Line::Usb(_) => true,
        }
    }

    /// Losing interest part way through loses nothing, so this can be one branch of a `select!`.
    pub async fn hear(&mut self) -> Result<Said, Gone> {
        match self {
            Line::Can(line) => line.hear().await,
            Line::Usb(line) => line.hear().await,
        }
    }
}

/// Whether this engine is the one that may send to modules on K-CAN, as the hub last said.
#[derive(Clone)]
pub struct MaySend {
    pub state: watch::Receiver<Arc<State>>,
    /// What this engine calls itself to the hub.
    pub client: Arc<str>,
}

impl MaySend {
    fn now(&self) -> bool {
        let state = self.state.borrow();
        state.bus(Bus::Kcan).is_some_and(|bus| {
            bus.access >= Access::Modules && bus.held_by.as_deref() == Some(&*self.client)
        })
    }
}

/// ISO-TP over K-CAN, through the hub.
pub struct CanLine {
    node: Node,
    hub: mpsc::Sender<ToHub>,
    may_send: MaySend,
    /// Only this module's own ids.
    frames: mpsc::Receiver<(CanId, Payload)>,
    /// From a question until its answer. Anything heard outside that belongs to someone else's
    /// conversation with the module, and joining in would disturb it.
    conversation: Option<IsoTp>,
}

impl CanLine {
    pub fn new(
        node: Node,
        hub: mpsc::Sender<ToHub>,
        may_send: MaySend,
        frames: mpsc::Receiver<(CanId, Payload)>,
    ) -> Self {
        Self {
            node,
            hub,
            may_send,
            frames,
            conversation: None,
        }
    }

    fn send(&mut self, message: &[u8]) -> Result<(), Gone> {
        let mut conversation = IsoTp::default();
        let first = conversation
            .send(message)
            .map_err(|error| Gone::Broken(error.to_string()))?;
        self.conversation = Some(conversation);
        self.transmit(vec![first])
    }

    fn transmit(&self, frames: Vec<Payload>) -> Result<(), Gone> {
        let frames = frames
            .into_iter()
            .map(|data| Frame {
                bus: Bus::Kcan,
                id: self.node.request_id(),
                data,
            })
            .collect();
        // A full queue means the hub is not reading. The request then times out, as it would if
        // the hub had taken the frames and never sent them.
        match self.hub.try_send(ToHub::Send { frames }) {
            Err(mpsc::error::TrySendError::Closed(_)) => Err(Gone::Closed),
            _ => Ok(()),
        }
    }

    async fn hear(&mut self) -> Result<Said, Gone> {
        loop {
            let (id, data) = self.frames.recv().await.ok_or(Gone::Closed)?;
            if id == self.node.announce_id() {
                if let Some(announcement) = Announcement::decode(data.as_slice()) {
                    return Ok(Said::Announcement(announcement));
                }
                continue;
            }
            let Some(conversation) = &mut self.conversation else {
                continue;
            };
            match conversation.hear(data.as_slice()) {
                Ok(Heard::Nothing) => {}
                Ok(Heard::Send(frames)) => self.transmit(frames)?,
                Ok(Heard::Message(message)) => {
                    self.conversation = None;
                    return Ok(Said::Message(message));
                }
                Err(error) => return Ok(Said::Log(format!("[damaged] {error}"))),
            }
        }
    }
}

/// Any two-way stream of bytes: a serial port, or one end of a test's pipe.
pub trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

/// A device sending this much without a new line is not one of ours.
const LONGEST_LINE: usize = 1_024;

/// Text lines over a serial port.
pub struct UsbLine {
    port: Box<dyn Stream>,
    unread: Vec<u8>,
}

impl UsbLine {
    pub fn new(port: impl Stream + 'static) -> Self {
        Self {
            port: Box::new(port),
            unread: Vec::new(),
        }
    }

    async fn send(&mut self, message: &[u8]) -> Result<(), Gone> {
        let line = usb::encode_request(message);
        self.port
            .write_all(line.as_bytes())
            .await
            .map_err(|error| Gone::Broken(error.to_string()))
    }

    async fn hear(&mut self) -> Result<Said, Gone> {
        loop {
            while let Some(line) = self.next_line() {
                match usb::decode(&line) {
                    UsbText::Response(message) => return Ok(Said::Message(message)),
                    UsbText::Log(text) if text.is_empty() => {}
                    UsbText::Log(text) => return Ok(Said::Log(text)),
                    UsbText::Damaged(text) => return Ok(Said::Log(format!("[damaged] {text}"))),
                    // Our own request, echoed by something that is not a module.
                    UsbText::Request(_) => {}
                }
            }
            match self.port.read_buf(&mut self.unread).await {
                Ok(0) => return Err(Gone::Broken("the port closed".into())),
                Ok(_) => {}
                Err(error) => return Err(Gone::Broken(error.to_string())),
            }
        }
    }

    fn next_line(&mut self) -> Option<String> {
        let end = self.unread.iter().position(|byte| *byte == b'\n');
        let end = end.map(|at| at + 1).or_else(|| {
            let overdue = self.unread.len() >= LONGEST_LINE;
            overdue.then_some(self.unread.len())
        })?;
        let line: Vec<u8> = self.unread.drain(..end).collect();
        Some(String::from_utf8_lossy(&line).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn someone_elses_conversation_is_left_alone() {
        let node = Node::new(1);
        let (hub, mut sent) = mpsc::channel(4);
        let (frames, heard) = mpsc::channel(4);
        let may_send = MaySend {
            state: watch::channel(Arc::default()).1,
            client: "e87".into(),
        };
        let mut line = CanLine::new(node, hub, may_send, heard);
        let first: Payload = "100D62F197627574".parse().unwrap();
        frames.send((node.response_id(), first)).await.unwrap();
        drop(frames);
        assert!(matches!(line.hear().await, Err(Gone::Closed)));
        assert!(sent.try_recv().is_err());
    }
}
