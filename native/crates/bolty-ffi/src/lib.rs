//! UniFFI surface shared by the macOS (Swift) and Windows (C#) apps.
//! Every async call runs on the core's own tokio runtime; hosts just await.

use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;

use bolty_core::secrets::{FileSecretStore, SecretStore};
use bolty_core::store::Db;
use bolty_core::{Engine, EngineConfig, EventSink};
use bolty_mcp::McpHost;
use bolty_model::actions::ThreadAction;
use bolty_model::autocomplete::CompletionRequest;
use bolty_model::compose::{ComposeMode, CopiedMail};
use bolty_model::email_render::{RenderOptions, RenderedEmail};
use bolty_model::events::CoreEvent;
use bolty_model::settings::Settings;
use bolty_model::snippets::{RecipientParts, SnippetVariables, parse_recipient};
use bolty_model::ui::ViewId;
use bolty_model::{
    AccountSummary, Contact, Draft, DraftAttachment, Label, Mailbox, Snippet, SnoozeKind,
    SyncState, ThreadCursor, ThreadDetail, ThreadFilter, ThreadPage, Timestamp,
};

uniffi::setup_scaffolding!();

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum CoreError {
    #[error("{message}")]
    Offline { message: String },
    #[error("{message}")]
    AuthExpired { message: String },
    #[error("{message}")]
    NotFound { message: String },
    #[error("{message}")]
    Invalid { message: String },
    #[error("{message}")]
    Cancelled { message: String },
    #[error("{message}")]
    Internal { message: String },
}

impl From<bolty_core::CoreError> for CoreError {
    fn from(e: bolty_core::CoreError) -> Self {
        use bolty_core::ErrorKind;
        let message = e.to_string();
        match e.kind() {
            ErrorKind::Offline => Self::Offline { message },
            ErrorKind::AuthExpired => Self::AuthExpired { message },
            ErrorKind::NotFound => Self::NotFound { message },
            ErrorKind::Invalid => Self::Invalid { message },
            ErrorKind::Cancelled => Self::Cancelled { message },
            ErrorKind::Internal => Self::Internal { message },
        }
    }
}

/// Host-provided secure storage (Keychain, Credential Manager, libsecret).
#[uniffi::export(with_foreign)]
pub trait SecretStorage: Send + Sync {
    fn get(&self, key: String) -> Option<String>;
    fn set(&self, key: String, value: String) -> bool;
    fn delete(&self, key: String) -> bool;
}

#[uniffi::export(with_foreign)]
pub trait CoreListener: Send + Sync {
    fn on_event(&self, event: CoreEvent);
}

#[uniffi::export(with_foreign)]
pub trait UrlOpener: Send + Sync {
    fn open_url(&self, url: String) -> bool;
}

struct ForeignSecrets(Arc<dyn SecretStorage>);

impl SecretStore for ForeignSecrets {
    fn get(&self, key: &str) -> Option<String> {
        self.0.get(key.to_string())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.0
            .set(key.to_string(), value.to_string())
            .then_some(())
            .ok_or_else(|| "secret write failed".into())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        self.0
            .delete(key.to_string())
            .then_some(())
            .ok_or_else(|| "secret delete failed".into())
    }
}

struct ForeignEvents(Arc<dyn CoreListener>);

impl EventSink for ForeignEvents {
    fn emit(&self, event: CoreEvent) {
        self.0.on_event(event);
    }
}

#[derive(uniffi::Record)]
pub struct CoreConfig {
    pub data_dir: String,
    /// None disables push; accounts then poll Gmail every few minutes.
    pub relay_url: Option<String>,
    /// Google OAuth Desktop client. Its secret ships in the app and is not confidential.
    pub google_client_id: String,
    pub google_client_secret: String,
    /// None stores secrets in a file inside `data_dir` (development builds only).
    pub secrets: Option<Arc<dyn SecretStorage>>,
    pub backfill_target: u32,
}

#[derive(uniffi::Record)]
pub struct ThreadQuery {
    /// Empty means every connected account.
    pub account_ids: Vec<String>,
    pub mailbox: String,
    pub filter: ThreadFilter,
    pub query: Option<String>,
    pub limit: u32,
    pub cursor: Option<ThreadCursor>,
}

#[derive(uniffi::Record)]
pub struct SnoozeOption {
    pub id: String,
    pub label: String,
    pub wake_at: Timestamp,
}

#[derive(uniffi::Record)]
pub struct CoreDiagnostics {
    pub core_version: String,
    pub sqlite_version: String,
}

/// The server that lets AI clients on this computer work with the user's mail. Both off by default.
#[derive(uniffi::Record)]
pub struct McpSettings {
    pub enabled: bool,
    /// Lets clients send mail. While off they can only write drafts.
    pub allow_send: bool,
}

#[derive(uniffi::Record)]
pub struct McpStatus {
    pub running: bool,
    /// Set while running. The port differs from the usual one when that was taken.
    pub url: Option<String>,
    /// Why the server isn't running although it's enabled.
    pub error: Option<String>,
}

/// For a client's config: streamable HTTP at `url` with the header `Authorization: Bearer <token>`.
/// The token opens the user's mail, so show it only on request.
#[derive(uniffi::Record)]
pub struct McpConnection {
    pub url: String,
    pub token: String,
}

impl From<bolty_mcp::McpStatus> for McpStatus {
    fn from(s: bolty_mcp::McpStatus) -> Self {
        Self {
            running: s.running,
            url: s.url,
            error: s.error,
        }
    }
}

impl From<bolty_mcp::McpConnection> for McpConnection {
    fn from(c: bolty_mcp::McpConnection) -> Self {
        Self {
            url: c.url,
            token: c.token,
        }
    }
}

#[derive(uniffi::Object)]
pub struct BoltyCore {
    runtime: tokio::runtime::Runtime,
    engine: Engine,
    mcp: Arc<McpHost>,
}

/// Swift calls non-throwing exports with `try!`, so a panic there would take the app down.
fn guarded<T>(name: &str, fallback: impl FnOnce() -> T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        tracing::error!("{name} panicked");
        fallback()
    })
}

impl BoltyCore {
    async fn run<T, F>(&self, f: impl FnOnce(Engine) -> F) -> Result<T, CoreError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, bolty_core::CoreError>> + Send + 'static,
    {
        let fut = f(self.engine.clone());
        self.runtime
            .spawn(fut)
            .await
            .map_err(|e| CoreError::Internal {
                message: e.to_string(),
            })?
            .map_err(Into::into)
    }
}

#[uniffi::export]
impl BoltyCore {
    #[uniffi::constructor]
    pub fn new(
        config: CoreConfig,
        listener: Arc<dyn CoreListener>,
    ) -> Result<Arc<Self>, CoreError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .thread_name("bolty-core")
            .enable_all()
            .build()
            .map_err(|e| CoreError::Internal {
                message: e.to_string(),
            })?;
        let data_dir = PathBuf::from(&config.data_dir);
        init_logging(&data_dir);
        let db = Db::open(&data_dir.join("bolty.sqlite3")).map_err(bolty_core::CoreError::from)?;
        let secrets: Arc<dyn SecretStore> = match config.secrets {
            Some(s) => Arc::new(ForeignSecrets(s)),
            None => Arc::new(FileSecretStore::new(data_dir.join("secrets.dev.json"))),
        };
        let relay_url = config
            .relay_url
            .filter(|url| !url.is_empty())
            .map(|url| url::Url::parse(&url))
            .transpose()
            .map_err(|e| CoreError::Invalid {
                message: e.to_string(),
            })?;
        let engine = Engine::open(EngineConfig {
            db,
            relay_url,
            google: bolty_auth::OAuthClient {
                client_id: config.google_client_id,
                client_secret: Some(config.google_client_secret),
                endpoints: Default::default(),
            },
            authorizer: None,
            secrets: secrets.clone(),
            events: Arc::new(ForeignEvents(listener)),
            backfill_target: config.backfill_target,
            gmail_endpoints: None,
        })?;
        let mcp = Arc::new(McpHost::new(engine.clone(), secrets));
        Ok(Arc::new(Self {
            runtime,
            engine,
            mcp,
        }))
    }

    pub fn diagnostics(&self) -> CoreDiagnostics {
        let sqlite_version = guarded("diagnostics", String::new, || {
            self.engine
                .db()
                .read_blocking(|c| Ok(c.query_row("SELECT sqlite_version()", [], |r| r.get(0))?))
                .unwrap_or_default()
        });
        CoreDiagnostics {
            core_version: bolty_core::CORE_VERSION.to_string(),
            sqlite_version,
        }
    }

    /// Starts sync for every stored account plus timers, and the MCP server if it's enabled.
    pub async fn start(&self) -> Result<(), CoreError> {
        let mcp = self.mcp.clone();
        self.run(|e| async move {
            let started = e.start().await;
            mcp.start().await;
            started
        })
        .await
    }

    /// Call on app activation and wake from sleep.
    pub fn refresh(&self) {
        let _guard = self.runtime.enter();
        guarded("refresh", || (), || self.engine.refresh());
    }

    // ---- MCP server ----

    pub async fn mcp_settings(&self) -> Result<McpSettings, CoreError> {
        let mcp = self.mcp.clone();
        let s = self.run(|_| async move { mcp.settings().await }).await?;
        Ok(McpSettings {
            enabled: s.enabled,
            allow_send: s.allow_send,
        })
    }

    /// Saves the settings and starts or stops the server before returning. A server that can't
    /// start doesn't throw; see the status's `error`.
    pub async fn set_mcp_settings(&self, settings: McpSettings) -> Result<McpStatus, CoreError> {
        let mcp = self.mcp.clone();
        let settings = bolty_mcp::McpSettings {
            enabled: settings.enabled,
            allow_send: settings.allow_send,
        };
        self.run(|_| async move { mcp.set_settings(settings).await })
            .await
            .map(Into::into)
    }

    /// Cheap; only changes through `start` and the calls here.
    pub fn mcp_status(&self) -> McpStatus {
        let stopped = || McpStatus {
            running: false,
            url: None,
            error: None,
        };
        guarded("mcp_status", stopped, || self.mcp.status().into())
    }

    /// Creates the token the first time.
    pub async fn mcp_connection(&self) -> Result<McpConnection, CoreError> {
        let mcp = self.mcp.clone();
        self.run(|_| async move { mcp.connection().await })
            .await
            .map(Into::into)
    }

    /// Clients with the old token are refused from here on, until given the new one.
    pub async fn regenerate_mcp_token(&self) -> Result<McpConnection, CoreError> {
        let mcp = self.mcp.clone();
        self.run(|_| async move { mcp.regenerate_token().await })
            .await
            .map(Into::into)
    }

    /// Call when the app quits, so clients get their last answers and the port is freed.
    pub async fn stop_mcp(&self) -> Result<(), CoreError> {
        let mcp = self.mcp.clone();
        self.run(|_| async move {
            mcp.stop().await;
            Ok(())
        })
        .await
    }

    // ---- accounts ----

    /// `login_hint` preselects the Google account, for signing an account in again.
    pub async fn connect_account(
        &self,
        opener: Arc<dyn UrlOpener>,
        login_hint: Option<String>,
    ) -> Result<AccountSummary, CoreError> {
        self.run(|e| async move {
            e.connect_account_loopback(login_hint.as_deref(), move |url| {
                opener
                    .open_url(url.to_string())
                    .then_some(())
                    .ok_or_else(|| "Could not open browser".into())
            })
            .await
        })
        .await
    }

    pub fn cancel_connect(&self) {
        guarded("cancel_connect", || (), || self.engine.cancel_connect());
    }

    pub async fn disconnect_account(&self, account_id: String) -> Result<(), CoreError> {
        self.run(|e| async move { e.disconnect_account(&account_id).await })
            .await
    }

    pub async fn accounts(&self) -> Result<Vec<AccountSummary>, CoreError> {
        self.run(|e| async move { e.accounts().await }).await
    }

    pub async fn set_account_order(&self, ids: Vec<String>) -> Result<(), CoreError> {
        self.run(|e| async move { e.set_account_order(ids).await })
            .await
    }

    pub fn sync_states(&self) -> Vec<SyncState> {
        guarded("sync_states", Vec::new, || self.engine.sync_states())
    }

    // ---- reading ----

    pub async fn mailboxes(&self, account_ids: Vec<String>) -> Result<Vec<Mailbox>, CoreError> {
        self.run(|e| async move { e.mailboxes(account_ids).await })
            .await
    }

    pub async fn labels(&self, account_id: String) -> Result<Vec<Label>, CoreError> {
        self.run(|e| async move { e.labels(&account_id).await })
            .await
    }

    pub async fn create_label(&self, account_id: String, name: String) -> Result<Label, CoreError> {
        self.run(|e| async move { e.create_label(&account_id, &name).await })
            .await
    }

    pub async fn threads(&self, query: ThreadQuery) -> Result<ThreadPage, CoreError> {
        self.run(|e| async move {
            e.list_threads(bolty_core::ThreadListRequest {
                account_ids: query.account_ids,
                mailbox: query.mailbox,
                filter: query.filter,
                query: query.query,
                limit: query.limit,
                cursor: query.cursor,
            })
            .await
        })
        .await
    }

    /// Sender suggestions for search.
    pub async fn search_contacts(
        &self,
        query: String,
        limit: u32,
    ) -> Result<Vec<Contact>, CoreError> {
        self.run(|e| async move { e.search_contacts(query, limit).await })
            .await
    }

    /// Ghost text to show after the caret in the message body.
    pub async fn complete(&self, request: CompletionRequest) -> Result<Option<String>, CoreError> {
        self.run(|e| async move { e.complete(request).await }).await
    }

    pub async fn recent_searches(&self) -> Result<Vec<String>, CoreError> {
        self.run(|e| async move { e.recent_searches().await }).await
    }

    pub async fn remember_search(&self, query: String) -> Result<(), CoreError> {
        self.run(|e| async move { e.remember_search(query).await })
            .await
    }

    pub async fn thread(
        &self,
        account_id: String,
        thread_id: String,
    ) -> Result<Option<ThreadDetail>, CoreError> {
        self.run(|e| async move { e.get_thread(&account_id, &thread_id).await })
            .await
    }

    pub async fn attachment(
        &self,
        account_id: String,
        message_id: String,
        attachment_id: String,
    ) -> Result<Vec<u8>, CoreError> {
        self.run(|e| async move { e.attachment(&account_id, &message_id, &attachment_id).await })
            .await
    }

    /// SVG of the sender's brand logo, or None when the brand has none.
    pub async fn sender_logo(&self, email: String) -> Option<Vec<u8>> {
        let engine = self.engine.clone();
        self.runtime
            .spawn(async move { engine.sender_logo(&email).await })
            .await
            .ok()
            .flatten()
    }

    // ---- actions ----

    pub async fn perform(
        &self,
        account_id: String,
        thread_ids: Vec<String>,
        action: ThreadAction,
    ) -> Result<(), CoreError> {
        self.run(|e| async move { e.perform(&account_id, thread_ids, action).await })
            .await
    }

    /// A typed time ("8 am", "3 days", "aug 7") as a timestamp, or None.
    pub fn parse_when(&self, text: String) -> Option<i64> {
        guarded("parse_when", || None, || self.engine.parse_when(&text))
    }

    pub fn snooze_options(&self) -> Vec<SnoozeOption> {
        guarded("snooze_options", Vec::new, || {
            self.engine
                .snooze_presets()
                .into_iter()
                .map(|(p, wake_at)| SnoozeOption {
                    id: p.id,
                    label: p.label,
                    wake_at,
                })
                .collect()
        })
    }

    pub async fn snooze(
        &self,
        account_id: String,
        thread_id: String,
        wake_at: Timestamp,
        kind: SnoozeKind,
    ) -> Result<(), CoreError> {
        self.run(|e| async move { e.snooze(&account_id, &thread_id, wake_at, kind).await })
            .await
    }

    pub async fn unsnooze(&self, account_id: String, thread_id: String) -> Result<(), CoreError> {
        self.run(|e| async move { e.unsnooze(&account_id, &thread_id).await })
            .await
    }

    // ---- compose ----

    pub async fn compose(
        &self,
        account_id: String,
        mode: ComposeMode,
        thread_id: Option<String>,
    ) -> Result<Draft, CoreError> {
        self.run(|e| async move { e.compose(&account_id, mode, thread_id).await })
            .await
    }

    /// The newest message for the clipboard, or with `whole` the whole thread.
    pub async fn copy_thread(
        &self,
        account_id: String,
        thread_id: String,
        whole: bool,
    ) -> Result<CopiedMail, CoreError> {
        self.run(|e| async move { e.copy_thread(&account_id, &thread_id, whole).await })
            .await
    }

    pub async fn compose_pasted(
        &self,
        account_id: String,
        subject: String,
        text: String,
    ) -> Result<Draft, CoreError> {
        self.run(|e| async move { e.compose_pasted(&account_id, subject, text).await })
            .await
    }

    pub async fn compose_mailto(
        &self,
        account_id: String,
        url: String,
    ) -> Result<Draft, CoreError> {
        self.run(|e| async move { e.compose_mailto(&account_id, &url).await })
            .await
    }

    pub async fn save_draft(&self, draft: Draft) -> Result<Draft, CoreError> {
        self.run(|e| async move { e.save_draft(draft).await }).await
    }

    /// Leaving the composer: keeps a draft with something in it, drops one without.
    pub async fn close_draft(
        &self,
        draft: Draft,
        edited: bool,
    ) -> Result<Option<Draft>, CoreError> {
        self.run(|e| async move { e.close_draft(draft, edited).await })
            .await
    }

    /// The draft behind a draft row in the list.
    pub async fn draft(&self, draft_id: String) -> Result<Option<Draft>, CoreError> {
        self.run(|e| async move { e.draft(draft_id).await }).await
    }

    /// The reply being written on a thread, reopened under it when the thread opens.
    pub async fn thread_draft(
        &self,
        account_id: String,
        thread_id: String,
    ) -> Result<Option<Draft>, CoreError> {
        self.run(|e| async move { e.thread_draft(account_id, thread_id).await })
            .await
    }

    pub async fn drafts(&self, account_ids: Vec<String>) -> Result<Vec<Draft>, CoreError> {
        self.run(|e| async move { e.drafts(account_ids).await })
            .await
    }

    pub async fn delete_draft(&self, draft_id: String) -> Result<(), CoreError> {
        self.run(|e| async move { e.delete_draft(&draft_id).await })
            .await
    }

    /// Sends after `delay_ms` (undo window). Use `cancel_send` to undo.
    pub async fn send_draft(&self, draft: Draft, delay_ms: i64) -> Result<Draft, CoreError> {
        self.run(|e| async move { e.send_draft(draft, delay_ms).await })
            .await
    }

    /// Stores a picked file's bytes; add the result to the draft's attachments.
    pub async fn add_attachment(
        &self,
        filename: String,
        mime_type: String,
        data: Vec<u8>,
    ) -> Result<DraftAttachment, CoreError> {
        self.run(|e| async move { e.add_attachment(filename, mime_type, data).await })
            .await
    }

    pub async fn settings(&self) -> Result<Settings, CoreError> {
        self.run(|e| async move { e.settings().await }).await
    }

    pub async fn set_settings(&self, settings: Settings) -> Result<(), CoreError> {
        self.run(|e| async move { e.set_settings(settings).await })
            .await
    }

    pub async fn signature(&self, account_id: String) -> Result<String, CoreError> {
        self.run(|e| async move { e.signature(&account_id).await })
            .await
    }

    pub async fn set_signature(&self, account_id: String, body: String) -> Result<(), CoreError> {
        self.run(|e| async move { e.set_signature(&account_id, &body).await })
            .await
    }

    pub async fn snippets(&self, account_ids: Vec<String>) -> Result<Vec<Snippet>, CoreError> {
        self.run(|e| async move { e.snippets(account_ids).await })
            .await
    }

    /// Creates the snippet when `id` is None, otherwise updates it.
    pub async fn save_snippet(
        &self,
        id: Option<String>,
        account_id: String,
        name: String,
        body: String,
    ) -> Result<Snippet, CoreError> {
        self.run(|e| async move { e.save_snippet(id, account_id, name, body).await })
            .await
    }

    pub async fn delete_snippet(&self, id: String) -> Result<(), CoreError> {
        self.run(|e| async move { e.delete_snippet(&id).await })
            .await
    }

    pub async fn cancel_send(&self, draft_id: String) -> Result<Option<Draft>, CoreError> {
        self.run(|e| async move { e.cancel_send(&draft_id).await })
            .await
    }
}

fn init_logging(data_dir: &std::path::Path) {
    use tracing_subscriber::EnvFilter;
    let _ = std::fs::create_dir_all(data_dir);
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data_dir.join("core.log"))
    else {
        return;
    };
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("BOLTY_LOG")
                .unwrap_or_else(|_| EnvFilter::new("info,bolty_core=debug,rmcp=warn")),
        )
        .with_writer(std::sync::Mutex::new(file))
        .with_ansi(false)
        .try_init();
}

/// Views, key bindings, help and palette entries shared by every UI.
#[uniffi::export]
pub fn ui_spec() -> bolty_model::ui::UiSpec {
    bolty_model::ui::ui_spec()
}

#[uniffi::export]
pub fn leaves_view(action: ThreadAction, view: ViewId) -> bool {
    action.leaves_view(view)
}

#[uniffi::export]
pub fn split_recipients(value: String) -> Vec<String> {
    guarded("split_recipients", Vec::new, || {
        bolty_model::gmail::split_recipients(&value)
    })
}

#[uniffi::export]
pub fn recipient_parts(recipient: String) -> RecipientParts {
    guarded("recipient_parts", Default::default, || {
        parse_recipient(&recipient)
    })
}

#[uniffi::export]
pub fn render_snippet(body: String, variables: SnippetVariables) -> String {
    let fallback = body.clone();
    guarded(
        "render_snippet",
        move || fallback,
        || bolty_model::snippets::render_snippet(&body, &variables),
    )
}

#[uniffi::export]
pub fn render_email(
    html: String,
    text: String,
    has_html: bool,
    options: RenderOptions,
) -> RenderedEmail {
    use bolty_model::email_render::{Appearance, render_email};
    // Falls back to the plain-text part, then to an empty page.
    guarded(
        "render_email",
        || {
            guarded(
                "render_email",
                || RenderedEmail {
                    document: String::new(),
                    canvas: Appearance::Light,
                    plain: true,
                    trackers: Vec::new(),
                },
                || render_email("", &text, false, &options),
            )
        },
        || render_email(&html, &text, has_html, &options),
    )
}
