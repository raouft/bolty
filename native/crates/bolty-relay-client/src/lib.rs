//! Client for bolty-relay: device registration and the content-free `/events` stream.

mod client;
mod error;
pub mod sse;

pub use client::{DeviceToken, Open, Opens, RelayClient, RelayConfig};
pub use error::RelayError;
