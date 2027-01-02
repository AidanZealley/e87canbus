use cancraft_core::can::{Access, Bus, Frame, TimedFrame};
use cancraft_core::hub::Link;
use tokio::sync::mpsc;

/// CAN hardware, or something standing in for it. Every bus starts at [`Access::Listen`].
///
/// Received frames, and frames this hub sent successfully, arrive on the channel returned
/// alongside the implementation.
pub trait Buses: Send + 'static {
    /// Must leave the controller electrically silent for [`Access::Listen`].
    fn set_access(&mut self, bus: Bus, access: Access) -> Result<(), String>;

    /// Called only for frames the current access permits.
    fn send(&mut self, frame: Frame) -> Result<(), String>;

    fn health(&mut self, bus: Bus) -> Health;
}

pub type Received = mpsc::Receiver<TimedFrame>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Health {
    pub link: Link,
    pub errors: u64,
    /// Frames the hardware or kernel lost before the server saw them.
    pub dropped: u64,
}
