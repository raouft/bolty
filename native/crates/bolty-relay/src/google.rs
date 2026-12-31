use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::Deserialize;
use tokio::sync::{Mutex, RwLock};

#[derive(Deserialize)]
struct TokenInfo {
    aud: Option<String>,
    azp: Option<String>,
    email: Option<String>,
    email_verified: Option<String>,
}

/// Returns the verified email of a Google access token issued to one of our clients.
pub async fn verify_access_token(
    http: &reqwest::Client,
    tokeninfo_url: &str,
    client_ids: &[String],
    token: &str,
) -> Result<Option<String>> {
    // reqwest errors embed the URL, which carries the token.
    let response = http
        .get(tokeninfo_url)
        .query(&[("access_token", token)])
        .send()
        .await
        .map_err(reqwest::Error::without_url)?;
    if matches!(response.status().as_u16(), 400 | 401) {
        return Ok(None);
    }
    let info: TokenInfo = response
        .error_for_status()
        .map_err(reqwest::Error::without_url)?
        .json()
        .await
        .map_err(reqwest::Error::without_url)?;
    let ours = [&info.aud, &info.azp]
        .into_iter()
        .flatten()
        .any(|id| client_ids.iter().any(|ours| ours == id));
    if !ours || info.email_verified.as_deref() != Some("true") {
        return Ok(None);
    }
    Ok(info.email)
}

#[derive(Deserialize)]
struct PushClaims {
    email: String,
    email_verified: bool,
}

/// Verifies the OIDC token Pub/Sub attaches to push requests.
pub struct PubsubVerifier {
    http: reqwest::Client,
    certs_url: String,
    validation: Validation,
    service_account: String,
    keys: RwLock<Option<(Instant, JwkSet)>>,
    /// Serializes certificate fetches; holds the time of the last attempt.
    refresh: Mutex<Option<Instant>>,
}

const KEYS_MAX_AGE: Duration = Duration::from_secs(3600);
const KEYS_MIN_REFRESH: Duration = Duration::from_secs(60);

impl PubsubVerifier {
    pub fn new(
        http: reqwest::Client,
        certs_url: String,
        audience: &str,
        service_account: String,
    ) -> Self {
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&[audience]);
        validation.set_issuer(&["https://accounts.google.com", "accounts.google.com"]);
        Self {
            http,
            certs_url,
            validation,
            service_account,
            keys: RwLock::new(None),
            refresh: Mutex::new(None),
        }
    }

    pub async fn verify(&self, token: &str) -> Result<bool> {
        let Ok(header) = decode_header(token) else {
            return Ok(false);
        };
        let Some(kid) = header.kid else {
            return Ok(false);
        };
        let Some(key) = self.key(&kid).await? else {
            return Ok(false);
        };
        let Ok(data) = decode::<PushClaims>(token, &key, &self.validation) else {
            return Ok(false);
        };
        Ok(data.claims.email_verified && data.claims.email == self.service_account)
    }

    async fn cached(&self, kid: &str) -> Result<Option<DecodingKey>> {
        match &*self.keys.read().await {
            Some((fetched, set)) if fetched.elapsed() < KEYS_MAX_AGE => set
                .find(kid)
                .map(DecodingKey::from_jwk)
                .transpose()
                .map_err(Into::into),
            _ => Ok(None),
        }
    }

    async fn key(&self, kid: &str) -> Result<Option<DecodingKey>> {
        if let Some(key) = self.cached(kid).await? {
            return Ok(Some(key));
        }
        let mut last_attempt = self.refresh.lock().await;
        if let Some(key) = self.cached(kid).await? {
            return Ok(Some(key));
        }
        if last_attempt.is_some_and(|at| at.elapsed() < KEYS_MIN_REFRESH) {
            return Ok(None);
        }
        *last_attempt = Some(Instant::now());
        let set: JwkSet = self
            .http
            .get(&self.certs_url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await
            .context("google certs")?;
        let key = set.find(kid).map(DecodingKey::from_jwk).transpose()?;
        *self.keys.write().await = Some((Instant::now(), set));
        Ok(key)
    }
}
