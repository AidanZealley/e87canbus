//! Shared vocabulary for the hub, the app, the command-line tool and module firmware.
//!
//! Everything here is plain data with pure functions. Nothing opens a socket, a serial port or a
//! file, so the same code is used live, in playback and in tests.

pub mod action;
pub mod can;
pub mod candump;
pub mod catalogue;
pub mod fake_car;
pub mod hub;
pub mod module;
pub mod pretend;
pub mod profile;
