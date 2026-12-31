//! Local SQLite cache: the single source of truth the UI reads from.

pub mod db;
pub mod meta;
mod schema;
mod spelling;
pub mod threads;
pub mod views;

pub use db::{Db, StoreError, StoreResult};
