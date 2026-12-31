use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use p256::SecretKey;
use p256::pkcs8::EncodePrivateKey;
use serde::Serialize;
use url::Url;

/// VAPID identity for payload-free Web Push; without a payload no message encryption is needed.
pub struct Vapid {
    key: EncodingKey,
    pub public_key: String,
    subject: String,
    /// Signed header per audience origin with its expiry.
    tokens: Mutex<HashMap<String, (u64, String)>>,
}

/// Tokens live 12h; reuse them until this long before expiry.
const TOKEN_TTL: u64 = 12 * 3600;
const TOKEN_REFRESH_MARGIN: u64 = 3600;

#[derive(Serialize)]
struct Claims<'a> {
    aud: &'a str,
    exp: u64,
    sub: &'a str,
}

pub enum Outcome {
    Delivered,
    Gone,
}

impl Vapid {
    /// Takes the raw P-256 scalar, base64url-encoded (the format `web-push generate-vapid-keys` prints).
    pub fn from_private_key(private_key: &str, subject: String) -> Result<Self> {
        let raw = URL_SAFE_NO_PAD
            .decode(private_key.trim().trim_end_matches('='))
            .context("VAPID private key")?;
        let secret = SecretKey::from_slice(&raw).context("VAPID private key")?;
        let der = secret.to_pkcs8_der().context("VAPID private key")?;
        Ok(Self {
            key: EncodingKey::from_ec_der(der.as_bytes()),
            public_key: URL_SAFE_NO_PAD.encode(secret.public_key().to_sec1_bytes()),
            subject,
            tokens: Mutex::default(),
        })
    }

    /// Returns `(private_key, public_key)`.
    pub fn generate() -> (String, String) {
        let secret = loop {
            if let Ok(key) = SecretKey::from_slice(&rand::random::<[u8; 32]>()) {
                break key;
            }
        };
        (
            URL_SAFE_NO_PAD.encode(secret.to_bytes()),
            URL_SAFE_NO_PAD.encode(secret.public_key().to_sec1_bytes()),
        )
    }

    fn authorization(&self, endpoint: &Url) -> Result<String> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let aud = endpoint.origin().ascii_serialization();
        let mut tokens = self.tokens.lock().unwrap();
        if let Some((exp, header)) = tokens.get(&aud)
            && *exp > now + TOKEN_REFRESH_MARGIN
        {
            return Ok(header.clone());
        }
        let exp = now + TOKEN_TTL;
        let jwt = encode(
            &Header::new(Algorithm::ES256),
            &Claims {
                aud: &aud,
                exp,
                sub: &self.subject,
            },
            &self.key,
        )?;
        let header = format!("vapid t={jwt}, k={}", self.public_key);
        tokens.retain(|_, (exp, _)| *exp > now);
        tokens.insert(aud, (exp, header.clone()));
        Ok(header)
    }

    pub async fn send(&self, http: &reqwest::Client, endpoint: &str) -> Result<Outcome> {
        let url = Url::parse(endpoint)?;
        let response = http
            .post(url.clone())
            .header("Authorization", self.authorization(&url)?)
            .header("TTL", "600")
            .header("Urgency", "high")
            // Replaces an undelivered ping instead of queueing another.
            .header("Topic", "check")
            .header("Content-Length", "0")
            .send()
            .await?;
        match response.status().as_u16() {
            404 | 410 => Ok(Outcome::Gone),
            _ => {
                response.error_for_status()?;
                Ok(Outcome::Delivered)
            }
        }
    }
}
