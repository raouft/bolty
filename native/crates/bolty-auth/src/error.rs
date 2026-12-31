#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("Google sign-in failed: {0}")]
    OAuth(String),
    #[error("Sign in to Google again.")]
    SignInRequired,
    #[error("Sign-in cancelled")]
    Cancelled,
    #[error("Timed out")]
    Timeout,
    #[error("Google is unreachable: {0}")]
    Network(String),
}

impl AuthError {
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Network(_) | Self::Timeout)
    }
}
