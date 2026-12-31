use std::sync::{Arc, Mutex};

use bolty_auth::{AccessToken, AuthError, Authorizer, GoogleAuth};
use bolty_gmail::{GmailClient, GmailError, RateLimiter, TokenSource};
use bolty_model::{BootstrapProgress, SyncStatus};
use bolty_relay_client::DeviceToken;
use bolty_rt::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use super::now_ms;

const TOKEN_SKEW_MS: i64 = 60_000;

/// What the account needs to mint Gmail access tokens. Browser accounts have no refresh token
/// and renew silently through the host's `Authorizer`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredCredential {
    pub refresh_token: Option<String>,
}

pub fn credential_key(account_id: &str) -> String {
    format!("google:{account_id}")
}

pub fn device_key(account_id: &str) -> String {
    format!("relay:{account_id}")
}

pub struct GoogleTokenSource {
    auth: Arc<GoogleAuth>,
    authorizer: Option<Arc<dyn Authorizer>>,
    credential: StoredCredential,
    email: String,
    cache: tokio::sync::Mutex<Option<AccessToken>>,
    on_unauthorized: Box<dyn Fn() + Send + Sync>,
}

impl TokenSource for GoogleTokenSource {
    fn token(&self, force_refresh: bool) -> BoxFuture<'_, Result<String, GmailError>> {
        Box::pin(async move {
            let mut cache = self.cache.lock().await;
            if !force_refresh
                && let Some(token) = cache.as_ref()
                && token.expires_at_ms - TOKEN_SKEW_MS > now_ms()
            {
                return Ok(token.token.clone());
            }
            let fresh = match (&self.credential.refresh_token, &self.authorizer) {
                (Some(refresh_token), _) => self.auth.refresh(refresh_token).await,
                (None, Some(authorizer)) => {
                    self.auth
                        .renew_in_browser(authorizer.as_ref(), &self.email)
                        .await
                }
                (None, None) => Err(AuthError::SignInRequired),
            };
            match fresh {
                Ok(token) => {
                    *cache = Some(token.clone());
                    Ok(token.token)
                }
                Err(AuthError::SignInRequired) => {
                    (self.on_unauthorized)();
                    Err(GmailError::Token("sign-in required".into()))
                }
                Err(e) => Err(GmailError::Token(e.to_string())),
            }
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct LiveState {
    pub status: Option<SyncStatus>,
    pub live: bool,
    pub bootstrap: Option<BootstrapProgress>,
    pub last_error: Option<String>,
}

pub struct AccountCtx {
    pub id: String,
    pub email: String,
    pub tokens: Arc<GoogleTokenSource>,
    pub gmail: GmailClient,
    pub device: Mutex<Option<DeviceToken>>,
    /// Serializes history catch-up, freshen and backfill writes for this account.
    pub sync_lock: tokio::sync::Mutex<()>,
    /// Runs the pending-op queue one pass at a time so per-thread order holds.
    pub queue_lock: tokio::sync::Mutex<()>,
    pub kick: Notify,
    pub live: Mutex<LiveState>,
    pub tasks: Mutex<Vec<bolty_rt::Task>>,
    /// Mailbox -> (threads covered, when), so short views don't re-list Gmail on every read.
    pub counts_at: Mutex<Option<bolty_rt::Instant>>,
    pub ensuring: Mutex<std::collections::HashMap<String, (u32, bolty_rt::Instant)>>,
}

pub struct AccountInit {
    pub id: String,
    pub email: String,
    pub credential: StoredCredential,
    pub access: Option<AccessToken>,
    pub device: Option<DeviceToken>,
}

impl AccountCtx {
    pub fn new(
        init: AccountInit,
        http: reqwest::Client,
        auth: Arc<GoogleAuth>,
        authorizer: Option<Arc<dyn Authorizer>>,
        endpoints: Option<bolty_gmail::Endpoints>,
        on_unauthorized: Box<dyn Fn() + Send + Sync>,
    ) -> Arc<Self> {
        let tokens = Arc::new(GoogleTokenSource {
            auth,
            authorizer,
            credential: init.credential,
            email: init.email.clone(),
            cache: tokio::sync::Mutex::new(init.access),
            on_unauthorized,
        });
        // Gmail allows 15,000 units per user per minute; a deep bucket lets a new account's first
        // page (~1,000 units) go out at once while staying under the sustained rate.
        let mut gmail =
            GmailClient::new(http, tokens.clone(), Arc::new(RateLimiter::new(200, 500)));
        if let Some(endpoints) = endpoints {
            gmail = gmail.with_endpoints(endpoints);
        }
        Arc::new(Self {
            id: init.id,
            email: init.email,
            tokens,
            gmail,
            device: Mutex::new(init.device),
            sync_lock: tokio::sync::Mutex::new(()),
            queue_lock: tokio::sync::Mutex::new(()),
            kick: Notify::new(),
            live: Mutex::new(LiveState::default()),
            tasks: Mutex::new(Vec::new()),
            counts_at: Mutex::new(None),
            ensuring: Mutex::new(Default::default()),
        })
    }

    pub fn device(&self) -> Option<DeviceToken> {
        self.device.lock().unwrap().clone()
    }

    pub fn stop(&self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
    }
}

impl Drop for AccountCtx {
    fn drop(&mut self) {
        self.stop();
    }
}
