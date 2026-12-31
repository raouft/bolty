use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use crate::webpush::Vapid;

pub const GOOGLE_TOKENINFO_URL: &str = "https://oauth2.googleapis.com/tokeninfo";
pub const GOOGLE_CERTS_URL: &str = "https://www.googleapis.com/oauth2/v3/certs";
/// Entries starting with `.` match subdomains.
pub const PUSH_HOSTS: &[&str] = &[
    "fcm.googleapis.com",
    "updates.push.services.mozilla.com",
    "web.push.apple.com",
    ".notify.windows.com",
];

pub struct Config {
    pub addr: SocketAddr,
    pub database: PathBuf,
    /// Keys the HMAC that replaces stored email addresses.
    pub secret: Vec<u8>,
    pub google_client_ids: Vec<String>,
    /// `projects/<project>/topics/<topic>`; clients pass it to `users.watch`.
    pub gmail_topic: String,
    pub pubsub_audience: String,
    pub pubsub_service_account: String,
    pub vapid: Option<Vapid>,
    pub tokeninfo_url: String,
    pub certs_url: String,
    pub push_hosts: Vec<String>,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let secret = required("BOLTY_RELAY_SECRET")?;
        if secret.len() < 32 {
            bail!("BOLTY_RELAY_SECRET must be at least 32 characters");
        }
        let vapid = match optional("BOLTY_RELAY_VAPID_PRIVATE_KEY") {
            Some(key) => Some(Vapid::from_private_key(
                &key,
                required("BOLTY_RELAY_VAPID_SUBJECT")?,
            )?),
            None => None,
        };
        Ok(Self {
            addr: optional("BOLTY_RELAY_ADDR")
                .unwrap_or_else(|| "0.0.0.0:8790".into())
                .parse()
                .context("BOLTY_RELAY_ADDR")?,
            database: optional("BOLTY_RELAY_DATABASE")
                .unwrap_or_else(|| "bolty-relay.db".into())
                .into(),
            secret: secret.into_bytes(),
            google_client_ids: required("BOLTY_RELAY_GOOGLE_CLIENT_IDS")?
                .split(',')
                .map(|id| id.trim().to_owned())
                .filter(|id| !id.is_empty())
                .collect(),
            gmail_topic: required("BOLTY_RELAY_GMAIL_TOPIC")?,
            pubsub_audience: required("BOLTY_RELAY_PUBSUB_AUDIENCE")?,
            pubsub_service_account: required("BOLTY_RELAY_PUBSUB_SERVICE_ACCOUNT")?,
            vapid,
            tokeninfo_url: GOOGLE_TOKENINFO_URL.into(),
            certs_url: GOOGLE_CERTS_URL.into(),
            push_hosts: PUSH_HOSTS.iter().map(|h| (*h).to_owned()).collect(),
        })
    }
}

fn optional(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

fn required(name: &str) -> Result<String> {
    optional(name).with_context(|| format!("{name} is required"))
}
