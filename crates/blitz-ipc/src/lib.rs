//! The local boundary between Blitz frontends and the session server (ADR 0001).
//!
//! The server owns every PTY and terminal. A frontend connects through a per-user endpoint, a
//! named pipe on Windows and a Unix socket elsewhere, proves it runs as the same user with a
//! token only that user can read, and then starts, attaches to, drives and closes sessions by
//! [`SessionId`](blitz_core::SessionId). Messages are length-prefixed JSON. A frontend receives
//! a full frame when it attaches and changed rows after that.

mod client;
pub mod elevate;
mod endpoint;
pub mod protocol;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod win;

pub use client::{Client, Frames, History, Options, Ready, Session, SessionEvent};
pub use elevate::ElevateError;
pub use endpoint::{Duplex, Endpoint, Gate, Listener, Stream};
pub use protocol::SessionInfo;
