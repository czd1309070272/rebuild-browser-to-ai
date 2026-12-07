//! Thin CDP client: one WebSocket, raw-value responses (no intermediate Value tree).

mod browser;
mod client;
mod profile;

pub use browser::*;
pub use client::*;
pub use profile::*;
