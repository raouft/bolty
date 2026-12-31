use bolty_auth::AuthError;
use bolty_gmail::GmailError;
use bolty_relay_client::RelayError;

use crate::mime::MimeError;
use crate::store::StoreError;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Gmail(#[from] GmailError),
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error(transparent)]
    Relay(#[from] RelayError),
    #[error(transparent)]
    Mime(#[from] MimeError),
    #[error("account {0} is not connected")]
    UnknownAccount(String),
    #[error("{0} not found")]
    NotFound(String),
    #[error("secret storage: {0}")]
    Secrets(String),
    #[error("{0}")]
    Invalid(String),
}

/// How hosts should present a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Offline,
    AuthExpired,
    NotFound,
    Invalid,
    Cancelled,
    Internal,
}

impl CoreError {
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Auth(AuthError::SignInRequired) => ErrorKind::AuthExpired,
            Self::Auth(AuthError::Cancelled) => ErrorKind::Cancelled,
            Self::NotFound(_) | Self::UnknownAccount(_) => ErrorKind::NotFound,
            Self::Invalid(_) | Self::Mime(_) => ErrorKind::Invalid,
            _ if self.is_transient() => ErrorKind::Offline,
            _ => ErrorKind::Internal,
        }
    }

    /// No answer from Google at all, as when offline: retrying costs nothing and says nothing
    /// about whether the request is any good.
    pub fn is_unanswered(&self) -> bool {
        match self {
            Self::Gmail(e) => matches!(
                e,
                GmailError::Network(_) | GmailError::Unreachable(_) | GmailError::Token(_)
            ),
            Self::Auth(e) => e.is_transient(),
            _ => false,
        }
    }

    /// Worth retrying later (offline, rate limited, server hiccup).
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Gmail(e) => {
                matches!(
                    e,
                    GmailError::Network(_)
                        | GmailError::Unreachable(_)
                        | GmailError::RateLimited { .. }
                        | GmailError::Token(_)
                ) || matches!(e, GmailError::Http { status, .. } if *status >= 500)
                    || e.is_quota()
            }
            Self::Auth(e) => e.is_transient(),
            Self::Relay(e) => e.is_transient(),
            _ => false,
        }
    }
}

pub type CoreResult<T> = Result<T, CoreError>;
