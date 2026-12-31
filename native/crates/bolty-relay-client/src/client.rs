use std::fmt;

use reqwest::{RequestBuilder, Response};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use url::Url;

use crate::RelayError;
use crate::error::from_error_response;

/// Relay credential for one account on this device (`<id>.<secret>`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceToken(String);

impl DeviceToken {
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for DeviceToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeviceToken(<redacted>)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayConfig {
    pub gmail_topic: String,
    pub vapid_public_key: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RegisterRequest<'a> {
    access_token: &'a str,
    push_endpoint: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateRequest<'a> {
    push_endpoint: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegisterResponse {
    device_token: DeviceToken,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PixelRequest<'a> {
    token_hash: &'a str,
}

/// One load of a tracked message's pixel.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Open {
    pub token_hash: String,
    /// Epoch seconds.
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Opens {
    pub opens: Vec<Open>,
    pub cursor: i64,
}

/// Share one `reqwest::Client`; do not set a total request timeout on it, since it also
/// carries the long-lived SSE stream.
#[derive(Clone)]
pub struct RelayClient {
    http: reqwest::Client,
    base_url: Url,
}

impl RelayClient {
    pub fn new(http: reqwest::Client, base_url: Url) -> Self {
        Self { http, base_url }
    }

    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.http
    }

    pub(crate) fn endpoint(&self, path: &str) -> Url {
        let mut url = self.base_url.clone();
        url.set_path(path);
        url.set_query(None);
        url.set_fragment(None);
        url
    }

    pub async fn config(&self) -> Result<RelayConfig, RelayError> {
        decode(send(self.http.get(self.endpoint("/config"))).await?).await
    }

    /// The relay verifies the Google access token once, keeps only a keyed hash of the email
    /// and discards the token.
    pub async fn register(
        &self,
        access_token: &str,
        push_endpoint: Option<&str>,
    ) -> Result<DeviceToken, RelayError> {
        let request = self
            .http
            .post(self.endpoint("/devices"))
            .json(&RegisterRequest {
                access_token,
                push_endpoint,
            });
        let response: RegisterResponse = decode(send(request).await?).await?;
        Ok(response.device_token)
    }

    /// Also marks the device as alive; the relay forgets devices silent for 30 days.
    pub async fn update(
        &self,
        device: &DeviceToken,
        push_endpoint: Option<&str>,
    ) -> Result<(), RelayError> {
        let request = self
            .http
            .put(self.endpoint("/devices/current"))
            .bearer_auth(device.expose())
            .json(&UpdateRequest { push_endpoint });
        send(request).await.map(drop)
    }

    /// Address of the invisible picture that reports an open.
    pub fn pixel_url(&self, token: &str) -> String {
        self.endpoint(&format!("/o/bolty/{token}.gif")).to_string()
    }

    /// Starts counting opens of the message whose pixel token hashes to `token_hash`.
    pub async fn track(&self, device: &DeviceToken, token_hash: &str) -> Result<(), RelayError> {
        let request = self
            .http
            .post(self.endpoint("/pixels"))
            .bearer_auth(device.expose())
            .json(&PixelRequest { token_hash });
        send(request).await.map(drop)
    }

    /// Opens recorded after `cursor` (0 for all), oldest first, a page at a time.
    pub async fn opens(&self, device: &DeviceToken, cursor: i64) -> Result<Opens, RelayError> {
        let mut url = self.endpoint("/opens");
        url.query_pairs_mut()
            .append_pair("after", &cursor.to_string());
        decode(send(self.http.get(url).bearer_auth(device.expose())).await?).await
    }

    pub async fn unregister(&self, device: &DeviceToken) -> Result<(), RelayError> {
        let request = self
            .http
            .delete(self.endpoint("/devices/current"))
            .bearer_auth(device.expose());
        send(request).await.map(drop)
    }
}

async fn send(request: RequestBuilder) -> Result<Response, RelayError> {
    let response = request
        .send()
        .await
        .map_err(|e| RelayError::from_reqwest(&e))?;
    if response.status().is_success() {
        Ok(response)
    } else {
        Err(from_error_response(response).await)
    }
}

async fn decode<T: DeserializeOwned>(response: Response) -> Result<T, RelayError> {
    let bytes = response
        .bytes()
        .await
        .map_err(|e| RelayError::from_reqwest(&e))?;
    serde_json::from_slice(&bytes).map_err(|e| RelayError::Decode(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_token_debug_is_redacted() {
        assert!(!format!("{:?}", DeviceToken::new("id.secret")).contains("secret"));
    }
}
