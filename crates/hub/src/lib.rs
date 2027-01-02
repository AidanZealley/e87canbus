//! The hub: one TCP server in front of the car's buses.
//!
//! [`server::serve`] owns every client, who may send on which bus, and the buses themselves, in
//! one task. Bus hardware sits behind [`buses::Buses`], so the simulator and the real CAN
//! controllers run the same server.

pub mod buses;
mod clock;
pub mod config;
pub mod server;
pub mod simulated;
#[cfg(target_os = "linux")]
pub mod socketcan;
