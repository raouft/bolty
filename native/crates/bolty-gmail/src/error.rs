use serde::Deserialize;

#[derive(Debug, Clone, thiserror::Error)]
pub enum GmailError {
    #[error("gmail http {status}{}: {message}", reason.as_deref().map(|r| format!(" ({r})")).unwrap_or_default())]
    Http {
        status: u16,
        reason: Option<String>,
        message: String,
    },
    #[error("gmail resource not found")]
    NotFound,
    #[error("gmail request unauthorized")]
    Unauthorized,
    #[error("gmail rate limited")]
    RateLimited { retry_after_ms: Option<u64> },
    /// The connection dropped or timed out partway: Gmail may have acted on the request.
    #[error("network error: {0}")]
    Network(String),
    /// Never connected, so Gmail saw nothing.
    #[error("offline: {0}")]
    Unreachable(String),
    #[error("decode error: {0}")]
    Decode(String),
    #[error("token error: {0}")]
    Token(String),
}

#[derive(Deserialize)]
struct ErrorEnvelope {
    error: Option<ErrorBody>,
}

#[derive(Deserialize)]
struct ErrorBody {
    message: Option<String>,
    status: Option<String>,
    #[serde(default)]
    errors: Vec<ErrorItem>,
}

#[derive(Deserialize)]
struct ErrorItem {
    reason: Option<String>,
}

const RATE_LIMIT_REASONS: &[&str] = &["rateLimitExceeded", "userRateLimitExceeded"];
const QUOTA_REASONS: &[&str] = &[
    "rateLimitExceeded",
    "userRateLimitExceeded",
    "quotaExceeded",
    "dailyLimitExceeded",
    "RESOURCE_EXHAUSTED",
];

impl GmailError {
    pub(crate) fn from_response(status: u16, retry_after_ms: Option<u64>, body: &[u8]) -> Self {
        match status {
            401 => return Self::Unauthorized,
            404 => return Self::NotFound,
            429 => return Self::RateLimited { retry_after_ms },
            _ => {}
        }
        let parsed = serde_json::from_slice::<ErrorEnvelope>(body)
            .ok()
            .and_then(|e| e.error);
        let (reason, message) = match parsed {
            Some(b) => {
                let reason = b.errors.into_iter().find_map(|e| e.reason).or(b.status);
                (reason, b.message)
            }
            None => (None, None),
        };
        let message = message.unwrap_or_else(|| {
            let text = String::from_utf8_lossy(body);
            text.chars().take(240).collect()
        });
        Self::Http {
            status,
            reason,
            message,
        }
    }

    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::NotFound)
    }

    pub fn is_quota(&self) -> bool {
        match self {
            Self::RateLimited { .. } => true,
            Self::Http {
                reason: Some(r), ..
            } => QUOTA_REASONS.contains(&r.as_str()),
            _ => false,
        }
    }

    /// Gmail may have carried the request out, though no usable answer came back.
    pub fn is_ambiguous(&self) -> bool {
        match self {
            Self::Network(_) | Self::Decode(_) => true,
            Self::Http { status, .. } => *status >= 500,
            _ => false,
        }
    }

    pub(crate) fn is_retryable(&self) -> bool {
        match self {
            Self::RateLimited { .. } => true,
            Self::Http { status, reason, .. } => {
                *status >= 500
                    || reason
                        .as_deref()
                        .is_some_and(|r| RATE_LIMIT_REASONS.contains(&r))
            }
            _ => false,
        }
    }
}
