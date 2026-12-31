//! Native Bolty runtime: storage, Gmail + backend IO, sync engine.

pub mod engine;
pub mod error;
pub mod logos;
pub mod mime;
pub mod secrets;
pub mod store;

pub use bolty_model::CORE_VERSION;
pub use engine::{Engine, EngineConfig, EventSink, ThreadListRequest};
pub use error::{CoreError, CoreResult, ErrorKind};
