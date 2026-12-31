use bolty_rt::BoxFuture;

use crate::GmailError;

/// Per-account access token provider. `force_refresh` is set after a 401.
pub trait TokenSource: Send + Sync + 'static {
    fn token(&self, force_refresh: bool) -> BoxFuture<'_, Result<String, GmailError>>;
}
