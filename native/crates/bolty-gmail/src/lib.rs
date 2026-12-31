//! Async Gmail REST client: retry, per-user rate limiting and batch GETs.

mod batch;
mod client;
mod error;
mod limiter;
mod token;
mod types;

pub use batch::{BatchPart, parse_batch_response};
pub use client::{Endpoints, GmailClient};
pub use error::GmailError;
pub use limiter::{RateLimiter, cost};
pub use token::TokenSource;
pub use types::*;

pub use bolty_model::gmail::{GmailLabel, GmailMessage, GmailThread};
