//! MCP server inside the app: lets an AI client on this machine work with the mail in the live
//! `Engine` over streamable HTTP on 127.0.0.1. Off until the user turns it on.

mod args;
mod http;
mod mail;
mod preview;
mod rich;
mod save;
mod server;
mod text;
mod tools;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bolty_core::secrets::SecretStore;
use bolty_core::store::meta;
use bolty_core::{CoreError, CoreResult, Engine};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tracing::{info, warn};

use http::{Access, Running};
use mail::Mail;

/// Client configs hold the URL, so the port only changes when something else has this one.
pub const DEFAULT_PORT: u16 = 47821;
const PORT_TRIES: u16 = 10;
const SETTINGS_KEY: &str = "mcp_settings";
const TOKEN_KEY: &str = "mcp_token";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpSettings {
    pub enabled: bool,
    /// Lets clients send mail. While off, the send tools aren't listed and refuse calls.
    pub allow_send: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpStatus {
    pub running: bool,
    /// Set while running.
    pub url: Option<String>,
    /// Why the server isn't running although it's enabled.
    pub error: Option<String>,
}

/// What a client needs to connect. The token gives access to the user's mail.
#[derive(Clone, PartialEq, Eq)]
pub struct McpConnection {
    pub url: String,
    pub token: String,
}

/// Owns the server's settings, token and lifecycle. Call it from within a tokio runtime.
pub struct McpHost {
    engine: Engine,
    secrets: Arc<dyn SecretStore>,
    port: u16,
    /// Where save_attachment writes.
    downloads: Option<PathBuf>,
    access: Arc<Access>,
    /// Held across every change, so they apply one at a time.
    running: tokio::sync::Mutex<Option<Running>>,
    status: Mutex<McpStatus>,
}

impl McpHost {
    /// `secrets` keeps the token; pass the store the engine uses.
    pub fn new(engine: Engine, secrets: Arc<dyn SecretStore>) -> Self {
        Self::with_port(engine, secrets, DEFAULT_PORT)
    }

    /// Port 0 takes any free port.
    pub fn with_port(engine: Engine, secrets: Arc<dyn SecretStore>, port: u16) -> Self {
        Self {
            engine,
            secrets,
            port,
            downloads: save::downloads(),
            access: Arc::default(),
            running: Default::default(),
            status: Default::default(),
        }
    }

    /// Saves attachments here instead of in the user's Downloads folder.
    pub fn with_downloads(mut self, folder: PathBuf) -> Self {
        self.downloads = Some(folder);
        self
    }

    pub async fn settings(&self) -> CoreResult<McpSettings> {
        let stored = self
            .engine
            .db()
            .read(|c| meta::kv_get(c, SETTINGS_KEY))
            .await?;
        Ok(stored.unwrap_or_default())
    }

    /// Stores the settings and starts or stops the server to match. A server that can't start is
    /// reported in the status, not as an error.
    pub async fn set_settings(&self, settings: McpSettings) -> CoreResult<McpStatus> {
        let mut running = self.running.lock().await;
        self.engine
            .db()
            .write(move |tx| meta::kv_set(tx, SETTINGS_KEY, &settings))
            .await?;
        self.apply(&mut running, settings).await;
        Ok(self.status())
    }

    /// Starts the server if the user has it on. Failures end up in the status.
    pub async fn start(&self) {
        let mut running = self.running.lock().await;
        match self.settings().await {
            Ok(settings) => self.apply(&mut running, settings).await,
            Err(e) => self.set_status(None, Some(e.to_string())),
        }
    }

    /// Stops the server without changing the setting. Returns once the port is free.
    pub async fn stop(&self) {
        let mut running = self.running.lock().await;
        self.shut_down(&mut running).await;
    }

    pub fn status(&self) -> McpStatus {
        self.status.lock().unwrap().clone()
    }

    /// URL and token for a client's config. Creates the token on first use.
    pub async fn connection(&self) -> CoreResult<McpConnection> {
        let _turn = self.running.lock().await;
        let token = self.token().await?;
        let url = self.status().url.unwrap_or_else(|| http::url(self.port));
        Ok(McpConnection { url, token })
    }

    /// Replaces the token; clients using the old one are refused from here on.
    pub async fn regenerate_token(&self) -> CoreResult<McpConnection> {
        {
            let running = self.running.lock().await;
            let token = self.new_token().await?;
            if running.is_some() {
                self.access.set_token(Some(token));
            }
        }
        self.connection().await
    }

    async fn apply(&self, running: &mut Option<Running>, settings: McpSettings) {
        self.access.set_allow_send(settings.allow_send);
        if !settings.enabled {
            return self.shut_down(running).await;
        }
        if running.is_some() {
            return;
        }
        match self.launch().await {
            Ok(server) => {
                info!(port = server.port, "MCP server started");
                self.set_status(Some(http::url(server.port)), None);
                *running = Some(server);
            }
            Err(e) => {
                warn!(error = %e, "MCP server did not start");
                self.set_status(None, Some(e.to_string()));
            }
        }
    }

    async fn launch(&self) -> CoreResult<Running> {
        let token = self.token().await?;
        let listener = self.bind().await?;
        self.access.set_token(Some(token));
        let mail = Mail::new(self.engine.clone(), self.downloads.clone());
        http::serve(listener, mail, self.access.clone())
            .map_err(|e| CoreError::Invalid(format!("The MCP server could not start: {e}")))
    }

    async fn bind(&self) -> CoreResult<TcpListener> {
        let ports = self.port..=self.port.saturating_add(PORT_TRIES - 1);
        let mut failure = None;
        for port in ports.clone() {
            match TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await {
                Ok(listener) => return Ok(listener),
                Err(e) => failure = Some(e),
            }
        }
        let why = failure.map(|e| e.to_string()).unwrap_or_default();
        Err(CoreError::Invalid(format!(
            "Ports {} to {} are not available: {why}",
            ports.start(),
            ports.end()
        )))
    }

    async fn shut_down(&self, running: &mut Option<Running>) {
        self.access.set_token(None);
        if let Some(server) = running.take() {
            server.stop().await;
            info!("MCP server stopped");
        }
        self.set_status(None, None);
    }

    fn set_status(&self, url: Option<String>, error: Option<String>) {
        *self.status.lock().unwrap() = McpStatus {
            running: url.is_some(),
            url,
            error,
        };
    }

    async fn token(&self) -> CoreResult<String> {
        let secrets = self.secrets.clone();
        match on_blocking_thread(move || Ok(secrets.get(TOKEN_KEY))).await? {
            Some(token) if !token.is_empty() => Ok(token),
            _ => self.new_token().await,
        }
    }

    async fn new_token(&self) -> CoreResult<String> {
        let token = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
        let (secrets, stored) = (self.secrets.clone(), token.clone());
        on_blocking_thread(move || secrets.set(TOKEN_KEY, &stored)).await?;
        Ok(token)
    }
}

/// The Keychain can wait on the user.
async fn on_blocking_thread<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> CoreResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| CoreError::Secrets(e.to_string()))?
        .map_err(CoreError::Secrets)
}
