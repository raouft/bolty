pub mod config;
mod google;
mod hub;
mod routes;
mod store;
pub mod webpush;

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use axum::Router;
use hmac::{Hmac, Mac};
use sha2::Sha256;

use config::Config;
use google::PubsubVerifier;
use hub::Hub;
use store::Store;
use webpush::Vapid;

/// Devices that stop checking in for this long are forgotten.
const DEVICE_TTL: Duration = Duration::from_secs(30 * 86400);

/// Opens of older mail are no longer counted, and what was counted is deleted.
const PIXEL_TTL: Duration = Duration::from_secs(90 * 86400);

#[derive(Clone)]
struct AppState(Arc<Inner>);

struct Inner {
    store: Store,
    hub: Hub,
    http: reqwest::Client,
    pubsub: PubsubVerifier,
    vapid: Option<Vapid>,
    secret: Vec<u8>,
    google_client_ids: Vec<String>,
    gmail_topic: String,
    tokeninfo_url: String,
    push_hosts: Vec<String>,
}

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl Inner {
    fn email_hash(&self, email: &str) -> Vec<u8> {
        let mut mac =
            Hmac::<Sha256>::new_from_slice(&self.secret).expect("hmac accepts any key length");
        mac.update(email.trim().to_lowercase().as_bytes());
        mac.finalize().into_bytes().to_vec()
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub struct Relay {
    router: Router,
    store: Store,
}

impl Relay {
    pub fn new(config: Config) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let store = Store::open(&config.database)?;
        let state = AppState(Arc::new(Inner {
            store: store.clone(),
            hub: Hub::default(),
            pubsub: PubsubVerifier::new(
                http.clone(),
                config.certs_url,
                &config.pubsub_audience,
                config.pubsub_service_account,
            ),
            http,
            vapid: config.vapid,
            secret: config.secret,
            google_client_ids: config.google_client_ids,
            gmail_topic: config.gmail_topic,
            tokeninfo_url: config.tokeninfo_url,
            push_hosts: config.push_hosts,
        }));
        Ok(Self {
            router: routes::router(state),
            store,
        })
    }

    pub fn router(&self) -> Router {
        self.router.clone()
    }

    /// Hourly removal of abandoned devices and old view tracking.
    pub async fn prune_forever(store: Store) {
        let mut interval = tokio::time::interval(Duration::from_secs(3600));
        loop {
            interval.tick().await;
            match store.prune(now() - DEVICE_TTL.as_secs() as i64).await {
                Ok(0) => {}
                Ok(n) => tracing::info!(pruned = n, "pruned stale devices"),
                Err(err) => tracing::error!(%err, "prune failed"),
            }
            if let Err(err) = store.prune_pixels(now() - PIXEL_TTL.as_secs() as i64).await {
                tracing::error!(%err, "prune failed");
            }
        }
    }

    pub async fn serve(self, listener: tokio::net::TcpListener) -> Result<()> {
        tokio::spawn(Self::prune_forever(self.store.clone()));
        axum::serve(listener, self.router)
            .with_graceful_shutdown(shutdown())
            .await?;
        Ok(())
    }
}

async fn shutdown() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM handler");
        tokio::select! {
            _ = ctrl_c => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = ctrl_c.await;
}
