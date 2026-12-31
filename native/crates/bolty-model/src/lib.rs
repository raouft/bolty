//! Platform-agnostic Bolty domain logic. No IO, no async runtime, no platform APIs.

#[cfg(feature = "ffi")]
uniffi::setup_scaffolding!();

pub mod actions;
pub mod autocomplete;
pub mod bimi;
pub mod compose;
pub mod email_render;
pub mod events;
pub mod gmail;
pub mod label_colors;
pub mod models;
pub mod search;
pub mod settings;
pub mod snippets;
pub mod snooze;
pub mod trackers;
pub mod ui;
pub mod when;

pub use models::*;

pub const CORE_VERSION: &str = env!("CARGO_PKG_VERSION");
