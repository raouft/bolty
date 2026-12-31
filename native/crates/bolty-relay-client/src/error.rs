use reqwest::StatusCode;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RelayError {
    #[error("The push relay is unreachable. Bolty keeps syncing directly with Gmail.")]
    Unreachable,
    #[error("The push relay no longer knows this device.")]
    Unauthorized,
    #[error("{message}")]
    Http { status: u16, message: String },
    #[error("Unexpected relay response: {0}")]
    Decode(String),
    #[error("Timed out")]
    Timeout,
}

impl RelayError {
    /// Worth retrying later without user action.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Unreachable | Self::Timeout)
    }

    pub(crate) fn from_reqwest(error: &reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::Timeout
        } else if error.is_decode() {
            Self::Decode(error.to_string())
        } else {
            Self::Unreachable
        }
    }
}

fn is_gateway_status(status: StatusCode) -> bool {
    matches!(status.as_u16(), 502 | 503 | 504 | 520..=526 | 530)
}

fn looks_like_html(content_type: &str, body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    let head: String = lower.chars().take(256).collect();
    content_type.contains("text/html")
        || lower.starts_with("<!doctype html")
        || lower.starts_with("<html")
        || head.contains("<html")
        || lower.contains("cloudflare")
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
}

pub(crate) async fn from_error_response(response: reqwest::Response) -> RelayError {
    let status = response.status();
    if status == StatusCode::UNAUTHORIZED {
        return RelayError::Unauthorized;
    }
    if is_gateway_status(status) {
        return RelayError::Unreachable;
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let body = match response.text().await {
        Ok(body) => body,
        Err(error) => return RelayError::from_reqwest(&error),
    };
    classify_body(status, &content_type, &body)
}

fn classify_body(status: StatusCode, content_type: &str, body: &str) -> RelayError {
    let trimmed = body.trim();
    if looks_like_html(content_type, trimmed) {
        return RelayError::Unreachable;
    }
    let message = serde_json::from_str::<ErrorBody>(trimmed)
        .map(|b| b.error)
        .ok()
        .filter(|m| !m.trim().is_empty())
        .or_else(|| (!trimmed.is_empty()).then(|| trimmed.to_owned()))
        .unwrap_or_else(|| format!("Relay request failed with {}", status.as_u16()));
    RelayError::Http {
        status: status.as_u16(),
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_error_message_is_extracted() {
        let err = classify_body(
            StatusCode::BAD_REQUEST,
            "application/json",
            r#"{"error":"unsupported push service"}"#,
        );
        assert_eq!(
            err,
            RelayError::Http {
                status: 400,
                message: "unsupported push service".into()
            }
        );
    }

    #[test]
    fn empty_body_gets_default_message() {
        let err = classify_body(StatusCode::NOT_FOUND, "", "  ");
        assert_eq!(
            err,
            RelayError::Http {
                status: 404,
                message: "Relay request failed with 404".into()
            }
        );
    }

    #[test]
    fn html_and_cloudflare_are_unreachable() {
        for body in [
            "<!DOCTYPE HTML><html><body>Bad gateway</body></html>",
            "Cloudflare Tunnel error",
            "  <html lang=en>",
        ] {
            assert_eq!(
                classify_body(StatusCode::INTERNAL_SERVER_ERROR, "text/plain", body),
                RelayError::Unreachable
            );
        }
        assert_eq!(
            classify_body(
                StatusCode::INTERNAL_SERVER_ERROR,
                "text/html; charset=utf-8",
                "oops"
            ),
            RelayError::Unreachable
        );
    }

    #[test]
    fn gateway_statuses() {
        for code in [502, 503, 504, 520, 523, 526, 530] {
            assert!(is_gateway_status(StatusCode::from_u16(code).unwrap()));
        }
        assert!(!is_gateway_status(StatusCode::INTERNAL_SERVER_ERROR));
        assert!(!is_gateway_status(StatusCode::from_u16(527).unwrap()));
    }
}
