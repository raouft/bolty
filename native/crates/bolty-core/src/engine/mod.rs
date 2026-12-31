//! The Bolty engine: owns the local store, per-account sync, the mutation queue and timers.

mod account;
mod actions;
mod autocomplete;
mod compose;
mod draft_sync;
mod scheduler;
mod send;
mod settings;
mod sync;
mod views;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use bolty_auth::{AccessToken, Authorizer, GoogleAuth, Grant, OAuthClient};
use bolty_gmail::GmailError;
use bolty_model::events::CoreEvent;
use bolty_model::gmail::normalize_label;
use bolty_model::search::SearchQuery;
use bolty_model::{
    Account, AccountSummary, Contact, Label, Mailbox, SyncState, SyncStatus, ThreadCursor,
    ThreadDetail, ThreadFilter, ThreadPage, Timestamp,
};
use bolty_relay_client::{DeviceToken, RelayClient, RelayConfig};
use tokio::sync::{Notify, OnceCell};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::error::{CoreError, CoreResult};
use crate::secrets::SecretStore;
use crate::store::{Db, meta, threads};

pub use account::StoredCredential;
use account::{AccountCtx, AccountInit, credential_key, device_key};

const PUSH_ENDPOINT_KEY: &str = "push_endpoint";

pub fn now_ms() -> Timestamp {
    chrono::Utc::now().timestamp_millis()
}

pub trait EventSink: Send + Sync {
    fn emit(&self, event: CoreEvent);
}

pub struct EngineConfig {
    pub db: Arc<Db>,
    /// None disables push; accounts then poll Gmail every few minutes.
    pub relay_url: Option<Url>,
    pub google: OAuthClient,
    /// Browser hosts: runs the implicit-grant flow for sign-in and silent token renewal.
    pub authorizer: Option<Arc<dyn Authorizer>>,
    pub secrets: Arc<dyn SecretStore>,
    pub events: Arc<dyn EventSink>,
    /// Threads to hydrate in the background per account for offline search.
    pub backfill_target: u32,
    /// Overrides Google endpoints (tests).
    pub gmail_endpoints: Option<bolty_gmail::Endpoints>,
}

const INDEX_PAUSE: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Default)]
pub struct ThreadListRequest {
    pub account_ids: Vec<String>,
    pub mailbox: String,
    pub filter: ThreadFilter,
    pub query: Option<String>,
    pub limit: u32,
    pub cursor: Option<ThreadCursor>,
}

pub(crate) struct Inner {
    pub db: Arc<Db>,
    pub http: reqwest::Client,
    pub relay: Option<RelayClient>,
    relay_config: OnceCell<RelayConfig>,
    pub auth: Arc<GoogleAuth>,
    pub authorizer: Option<Arc<dyn Authorizer>>,
    pub secrets: Arc<dyn SecretStore>,
    pub events: Arc<dyn EventSink>,
    pub accounts: RwLock<HashMap<String, Arc<AccountCtx>>>,
    pub scheduler_wake: Notify,
    pub login_cancel: Mutex<Option<CancellationToken>>,
    pub backfill_target: u32,
    pub gmail_endpoints: Option<bolty_gmail::Endpoints>,
    pub logos: crate::logos::LogoCache,
    pub phrases: Mutex<autocomplete::Phrases>,
    pub phrases_building: AtomicBool,
    /// Pushes and pulls of drafts take turns, so a draft being created isn't also pulled as new.
    pub draft_sync: tokio::sync::Mutex<()>,
    /// Held while one draft is pushed or sent: a push landing after the send would bring the
    /// sent draft back.
    pub draft_turns: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// After a failed push, drafts wait until then (ms) so an offline Mac doesn't spin.
    pub draft_push_retry_at: AtomicI64,
    /// Drafts closed in the composer: no more typing is coming, so they push without the pause.
    pub drafts_closed: Mutex<std::collections::HashSet<String>>,
    /// Tries so far for sends that are waiting to be retried.
    pub send_tries: Mutex<HashMap<String, u32>>,
    /// Draft rows trashed this session, so Undo can bring them back.
    pub trashed_drafts: Mutex<HashMap<String, bolty_model::Draft>>,
}

#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

impl Inner {
    pub fn emit(&self, event: CoreEvent) {
        self.events.emit(event);
    }

    /// The lock on one draft's Gmail copy.
    pub fn draft_turn(&self, draft_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut turns = self.draft_turns.lock().unwrap();
        turns.entry(draft_id.to_string()).or_default().clone()
    }

    pub fn account(&self, id: &str) -> CoreResult<Arc<AccountCtx>> {
        self.accounts
            .read()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| CoreError::UnknownAccount(id.to_string()))
    }

    pub fn account_list(&self) -> Vec<Arc<AccountCtx>> {
        self.accounts.read().unwrap().values().cloned().collect()
    }

    pub fn sync_state(&self, ctx: &AccountCtx) -> CoreResult<SyncState> {
        let (row, pending) = self.db.read_blocking(|c| {
            Ok((
                meta::get_sync(c, &ctx.id)?,
                meta::pending_op_count(c, &ctx.id)?,
            ))
        })?;
        let live = ctx.live.lock().unwrap().clone();
        Ok(SyncState {
            account_id: ctx.id.clone(),
            status: live.status.unwrap_or(SyncStatus::Idle),
            last_synced_at: row.last_synced_at,
            pending_operations: pending,
            last_error: live.last_error,
            live: live.live,
            bootstrap: live.bootstrap,
        })
    }

    pub fn update_live(&self, ctx: &AccountCtx, f: impl FnOnce(&mut account::LiveState)) {
        f(&mut ctx.live.lock().unwrap());
        if let Ok(state) = self.sync_state(ctx) {
            self.emit(CoreEvent::SyncStateChanged { state });
        }
    }

    pub async fn relay_config(&self) -> CoreResult<&RelayConfig> {
        let relay = self
            .relay
            .as_ref()
            .ok_or_else(|| CoreError::Invalid("no relay configured".into()))?;
        Ok(self.relay_config.get_or_try_init(|| relay.config()).await?)
    }

    pub async fn push_endpoint(&self) -> CoreResult<Option<String>> {
        Ok(self.db.read(|c| meta::kv_get(c, PUSH_ENDPOINT_KEY)).await?)
    }

    /// Stops syncing and flags the account so hosts show sign-in instead of a stale inbox.
    /// Runs on its own task: the caller can be the account's sync task, which `stop` aborts.
    fn auth_expired(self: &Arc<Self>, account_id: &str) {
        let ctx = self.accounts.write().unwrap().remove(account_id);
        let inner = self.clone();
        let account_id = account_id.to_string();
        bolty_rt::spawn(async move {
            inner.release_account(&account_id, ctx).await;
            let id = account_id.clone();
            if let Err(e) = inner
                .db
                .write(move |tx| meta::mark_needs_sign_in(tx, &id))
                .await
            {
                tracing::warn!(account = %account_id, error = %e, "could not record sign-in loss");
            }
            inner.emit(CoreEvent::AuthExpired { account_id });
            inner.emit(CoreEvent::AccountsChanged);
        });
    }

    /// Stops the account's tasks, unregisters its relay device and deletes its stored secrets.
    /// The Gmail watch is left to lapse: stopping it would cut off this user's other devices.
    async fn release_account(&self, account_id: &str, ctx: Option<Arc<AccountCtx>>) {
        let device = match ctx {
            Some(ctx) => {
                ctx.stop();
                ctx.device()
            }
            None => self
                .secrets
                .get(&device_key(account_id))
                .map(DeviceToken::new),
        };
        if let (Some(relay), Some(device)) = (&self.relay, device)
            && let Err(e) = relay.unregister(&device).await
        {
            tracing::warn!(account = %account_id, error = %e, "could not unregister relay device");
        }
        for key in [credential_key(account_id), device_key(account_id)] {
            if let Err(e) = self.secrets.delete(&key) {
                tracing::warn!(account = %account_id, error = %e, "could not delete stored secret");
            }
        }
    }

    /// Creates the account context and starts its sync loop.
    fn activate(
        self: &Arc<Self>,
        account: &Account,
        credential: StoredCredential,
        access: Option<AccessToken>,
    ) -> Arc<AccountCtx> {
        let weak = Arc::downgrade(self);
        let account_id = account.id.clone();
        let device = self
            .secrets
            .get(&device_key(&account.id))
            .map(DeviceToken::new);
        let ctx = AccountCtx::new(
            AccountInit {
                id: account.id.clone(),
                email: account.email.clone(),
                credential,
                access,
                device,
            },
            self.http.clone(),
            self.auth.clone(),
            self.authorizer.clone(),
            self.gmail_endpoints.clone(),
            Box::new(move || {
                if let Some(inner) = weak.upgrade() {
                    inner.auth_expired(&account_id);
                }
            }),
        );
        let task = bolty_rt::spawn(sync::run_account(self.clone(), ctx.clone()));
        ctx.tasks.lock().unwrap().push(task);
        if let Some(old) = self
            .accounts
            .write()
            .unwrap()
            .insert(account.id.clone(), ctx.clone())
        {
            old.stop();
        }
        ctx
    }
}

/// Brings an older version's search index up to date a few threads at a time, between other work.
async fn index_backlog(inner: Arc<Inner>) {
    loop {
        bolty_rt::sleep(INDEX_PAUSE).await;
        match inner.db.write(|tx| threads::index_backlog(tx, 5)).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                tracing::warn!(error = %e, "indexing long mail failed");
                return;
            }
        }
    }
}

impl Engine {
    /// Call `start` from inside the runtime (tokio, or the browser event loop) to begin syncing.
    pub fn open(config: EngineConfig) -> CoreResult<Self> {
        let db = config.db;
        // No overall timeout: the same client carries long-lived SSE streams.
        let builder = reqwest::Client::builder();
        #[cfg(not(target_arch = "wasm32"))]
        let builder = builder
            .connect_timeout(std::time::Duration::from_secs(15))
            .user_agent(concat!("Bolty/", env!("CARGO_PKG_VERSION")));
        let http = builder
            .build()
            .map_err(|e| CoreError::Invalid(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(Inner {
                db: db.clone(),
                http: http.clone(),
                relay: config
                    .relay_url
                    .map(|url| RelayClient::new(http.clone(), url)),
                relay_config: OnceCell::new(),
                auth: Arc::new(GoogleAuth::new(http.clone(), config.google)),
                authorizer: config.authorizer,
                secrets: config.secrets,
                events: config.events,
                accounts: RwLock::new(HashMap::new()),
                scheduler_wake: Notify::new(),
                login_cancel: Mutex::new(None),
                backfill_target: config.backfill_target,
                gmail_endpoints: config.gmail_endpoints,
                logos: crate::logos::LogoCache::new(db, http),
                phrases: Mutex::default(),
                phrases_building: AtomicBool::new(false),
                draft_sync: tokio::sync::Mutex::new(()),
                draft_turns: Mutex::default(),
                draft_push_retry_at: AtomicI64::new(0),
                drafts_closed: Mutex::default(),
                send_tries: Mutex::default(),
                trashed_drafts: Mutex::new(HashMap::new()),
            }),
        })
    }

    /// SVG of the sender's brand logo (BIMI), fetched and cached on first sight.
    pub async fn sender_logo(&self, email: &str) -> Option<Vec<u8>> {
        self.inner.logos.logo(email).await
    }

    pub fn db(&self) -> &Arc<Db> {
        &self.inner.db
    }

    pub async fn start(&self) -> CoreResult<()> {
        let inner = &self.inner;
        let ids = inner.db.read(meta::account_ids).await?;
        for id in ids {
            let Some(account) = inner
                .db
                .read({
                    let id = id.clone();
                    move |c| meta::get_account(c, &id)
                })
                .await?
            else {
                continue;
            };
            let credential = inner
                .secrets
                .get(&credential_key(&id))
                .and_then(|raw| serde_json::from_str::<StoredCredential>(&raw).ok());
            match credential {
                Some(credential) => {
                    inner.activate(&account, credential, None);
                }
                None => inner.auth_expired(&id),
            }
        }
        bolty_rt::spawn(scheduler::run(inner.clone()));
        bolty_rt::spawn(index_backlog(inner.clone()));
        compose::delete_orphan_blobs(inner).await;
        Ok(())
    }

    // ---- accounts ----

    /// Google sign-in through the host's `Authorizer` (browser hosts). `login_hint` preselects an account to sign in again.
    pub async fn connect_account(&self, login_hint: Option<&str>) -> CoreResult<AccountSummary> {
        let authorizer = self.inner.authorizer.clone().ok_or_else(|| {
            CoreError::Invalid("this host signs in with connect_account_loopback".into())
        })?;
        let cancel = self.begin_connect();
        let grant = self
            .inner
            .auth
            .sign_in_browser(
                authorizer.as_ref(),
                login_hint,
                bolty_auth::DEFAULT_TIMEOUT,
                cancel,
            )
            .await?;
        self.finish_connect(grant).await
    }

    /// Google sign-in in the system browser; `open_url` must open it at the URL.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn connect_account_loopback(
        &self,
        login_hint: Option<&str>,
        open_url: impl FnOnce(Url) -> Result<(), String>,
    ) -> CoreResult<AccountSummary> {
        let cancel = self.begin_connect();
        let grant = bolty_auth::run_loopback_login(
            &self.inner.auth,
            login_hint,
            open_url,
            bolty_auth::DEFAULT_TIMEOUT,
            cancel,
        )
        .await?;
        self.finish_connect(grant).await
    }

    fn begin_connect(&self) -> CancellationToken {
        let cancel = CancellationToken::new();
        if let Some(previous) = self
            .inner
            .login_cancel
            .lock()
            .unwrap()
            .replace(cancel.clone())
        {
            previous.cancel();
        }
        cancel
    }

    async fn finish_connect(&self, grant: Grant) -> CoreResult<AccountSummary> {
        let inner = &self.inner;
        let now = now_ms();
        let email = grant.email.to_lowercase();
        let account = Account {
            id: format!("gmail:{email}"),
            display_name: grant.name.clone().unwrap_or_else(|| email.clone()),
            email,
            avatar_url: None,
            scopes: bolty_auth::SCOPES.split(' ').map(str::to_owned).collect(),
            last_active_at: now,
            connected_at: now,
        };
        let credential = StoredCredential {
            refresh_token: grant.refresh_token,
        };
        inner
            .secrets
            .set(
                &credential_key(&account.id),
                &serde_json::to_string(&credential)
                    .map_err(|e| CoreError::Secrets(e.to_string()))?,
            )
            .map_err(CoreError::Secrets)?;
        inner
            .db
            .write({
                let account = account.clone();
                move |tx| meta::upsert_account(tx, &account)
            })
            .await?;
        inner.activate(&account, credential, Some(grant.access));
        inner.emit(CoreEvent::AccountsChanged);
        let id = account.id.clone();
        let summary = inner
            .db
            .read(move |c| meta::list_accounts(c, now))
            .await?
            .into_iter()
            .find(|a| a.id == id)
            .ok_or_else(|| CoreError::NotFound("account".into()))?;
        Ok(summary)
    }

    pub fn cancel_connect(&self) {
        if let Some(cancel) = self.inner.login_cancel.lock().unwrap().take() {
            cancel.cancel();
        }
    }

    pub async fn disconnect_account(&self, account_id: &str) -> CoreResult<()> {
        let inner = &self.inner;
        let ctx = inner.accounts.write().unwrap().remove(account_id);
        inner.release_account(account_id, ctx).await;
        let id = account_id.to_string();
        inner
            .db
            .write(move |tx| meta::delete_account(tx, &id))
            .await?;
        inner.forget_phrases();
        inner.emit(CoreEvent::AccountsChanged);
        inner.emit(CoreEvent::MailboxesChanged);
        inner.emit(CoreEvent::SettingsChanged);
        Ok(())
    }

    /// Browser hosts pass their Web Push subscription so the relay can wake them while closed.
    pub async fn set_push_endpoint(&self, endpoint: Option<String>) -> CoreResult<()> {
        let inner = &self.inner;
        if inner.push_endpoint().await? == endpoint {
            return Ok(());
        }
        let mut failure = None;
        if let Some(relay) = &inner.relay {
            for ctx in inner.account_list() {
                let Some(device) = ctx.device() else { continue };
                if let Err(e) = relay.update(&device, endpoint.as_deref()).await {
                    tracing::warn!(account = %ctx.id, error = %e, "relay push endpoint update failed");
                    failure.get_or_insert(e);
                }
            }
        }
        if let Some(e) = failure {
            return Err(e.into());
        }
        inner
            .db
            .write(move |tx| match &endpoint {
                Some(e) => meta::kv_set(tx, PUSH_ENDPOINT_KEY, e),
                None => meta::kv_delete(tx, PUSH_ENDPOINT_KEY),
            })
            .await?;
        Ok(())
    }

    /// Public key browser hosts need to create a Web Push subscription.
    pub async fn vapid_public_key(&self) -> CoreResult<Option<String>> {
        Ok(self.inner.relay_config().await?.vapid_public_key.clone())
    }

    pub async fn accounts(&self) -> CoreResult<Vec<AccountSummary>> {
        let now = now_ms();
        Ok(self
            .inner
            .db
            .read(move |c| meta::list_accounts(c, now))
            .await?)
    }

    /// Persists the user's account order; the first account is the default sender.
    pub async fn set_account_order(&self, ids: Vec<String>) -> CoreResult<()> {
        self.inner
            .db
            .write(move |tx| meta::set_account_order(tx, &ids))
            .await?;
        self.inner.emit(CoreEvent::AccountsChanged);
        Ok(())
    }

    pub fn sync_states(&self) -> Vec<SyncState> {
        self.inner
            .account_list()
            .iter()
            .filter_map(|ctx| self.inner.sync_state(ctx).ok())
            .collect()
    }

    // ---- reading ----

    pub async fn mailboxes(&self, account_ids: Vec<String>) -> CoreResult<Vec<Mailbox>> {
        let ids = if account_ids.is_empty() {
            self.inner.db.read(meta::account_ids).await?
        } else {
            account_ids
        };
        Ok(self
            .inner
            .db
            .read(move |c| meta::list_mailboxes(c, &ids))
            .await?)
    }

    pub async fn labels(&self, account_id: &str) -> CoreResult<Vec<Label>> {
        let id = account_id.to_string();
        Ok(self
            .inner
            .db
            .read(move |c| meta::list_labels(c, &id))
            .await?)
    }

    /// Creates a user label in Gmail, or returns the account's label already named so.
    pub async fn create_label(&self, account_id: &str, name: &str) -> CoreResult<Label> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err(CoreError::Invalid("label name is empty".into()));
        }
        let ctx = self.inner.account(account_id)?;
        let named = |l: &Label| !l.system && l.name.to_lowercase() == name.to_lowercase();
        if let Some(existing) = self.labels(account_id).await?.into_iter().find(named) {
            return Ok(existing);
        }
        let label = match ctx.gmail.create_label(&name).await {
            Ok(created) => normalize_label(account_id, &created),
            // Created elsewhere since the last label sync.
            Err(GmailError::Http { status: 409, .. }) => ctx
                .gmail
                .list_labels()
                .await?
                .iter()
                .map(|l| normalize_label(account_id, l))
                .find(named)
                .ok_or_else(|| CoreError::NotFound(format!("label {name}")))?,
            Err(e) => return Err(e.into()),
        };
        let (id, stored) = (account_id.to_string(), label.clone());
        self.inner
            .db
            .write(move |tx| meta::upsert_label(tx, &id, &stored))
            .await?;
        self.inner.emit(CoreEvent::MailboxesChanged);
        Ok(label)
    }

    /// Searches the local store for best matches first, starting `ranked_from` rows in, or newest
    /// first when that's `None` or the query has no words.
    pub async fn find_threads(
        &self,
        req: ThreadListRequest,
        ranked_from: Option<u32>,
    ) -> CoreResult<threads::Found> {
        let query = threads::ListQuery {
            account_ids: req.account_ids,
            mailbox: req.mailbox,
            filter: req.filter,
            search: req.query.as_deref().map(SearchQuery::parse),
            limit: req.limit,
            cursor: req.cursor,
            now: now_ms(),
        };
        Ok(self
            .inner
            .db
            .read(move |c| threads::find_threads(c, &query, ranked_from))
            .await?)
    }

    /// Serves from the local store; short pages trigger Gmail hydration in the background.
    pub async fn list_threads(&self, req: ThreadListRequest) -> CoreResult<ThreadPage> {
        let search = req
            .query
            .as_deref()
            .map(SearchQuery::parse)
            .filter(|q| !q.is_empty());
        let query = threads::ListQuery {
            account_ids: req.account_ids.clone(),
            mailbox: req.mailbox.clone(),
            filter: req.filter.clone(),
            search: search.clone(),
            limit: req.limit,
            cursor: req.cursor.clone(),
            now: now_ms(),
        };
        let mut page = self
            .inner
            .db
            .read({
                let query = query.clone();
                move |c| threads::list_threads(c, &query)
            })
            .await?;
        if req.mailbox == "inbox" && search.is_none() && req.filter == ThreadFilter::default() {
            // Drafts of new mail sit in the inbox like mail, each page taking those in its span.
            let newer_than = page.next_cursor.as_ref().map(|c| c.last_message_at);
            let up_to = req.cursor.as_ref().map(|c| c.last_message_at);
            let own: Vec<String> = self
                .inner
                .account_list()
                .iter()
                .map(|c| c.email.clone())
                .collect();
            let drafts = self.loose_drafts(req.account_ids.clone()).await?;
            page.threads.extend(
                drafts
                    .iter()
                    .filter(|d| newer_than.is_none_or(|t| d.updated_at > t))
                    .filter(|d| up_to.is_none_or(|t| d.updated_at <= t))
                    .map(|d| bolty_model::compose::draft_row(d, &own)),
            );
            page.threads
                .sort_by_key(|t| std::cmp::Reverse(t.last_message_at));
        }
        if search.is_none() && page.next_cursor.is_none() {
            let loaded = self
                .inner
                .db
                .read(move |c| threads::count_matching(c, &query))
                .await?;
            let accounts = if req.account_ids.is_empty() {
                self.inner.account_list()
            } else {
                req.account_ids
                    .iter()
                    .filter_map(|id| self.inner.account(id).ok())
                    .collect()
            };
            // Past the end of what's stored, ask each account for the next page older than the
            // list's last thread; topping up from the newest mostly fills gaps above it instead.
            let oldest = page
                .threads
                .last()
                .map(|t| t.last_message_at)
                .or(req.cursor.as_ref().map(|c| c.last_message_at));
            for ctx in accounts {
                match oldest {
                    Some(before) => sync::ensure_mailbox(
                        self.inner.clone(),
                        ctx,
                        req.mailbox.clone(),
                        // The bound includes the last row's second, so that row comes back too.
                        req.limit + 1,
                        Some(before),
                    ),
                    None => sync::ensure_mailbox(
                        self.inner.clone(),
                        ctx,
                        req.mailbox.clone(),
                        loaded + req.limit,
                        None,
                    ),
                }
            }
        }
        Ok(page)
    }

    pub async fn search_contacts(&self, query: String, limit: u32) -> CoreResult<Vec<Contact>> {
        Ok(self
            .inner
            .db
            .read(move |c| threads::search_contacts(c, &query, limit, now_ms()))
            .await?)
    }

    pub async fn recent_searches(&self) -> CoreResult<Vec<String>> {
        Ok(self.inner.db.read(meta::recent_searches).await?)
    }

    pub async fn remember_search(&self, query: String) -> CoreResult<()> {
        Ok(self
            .inner
            .db
            .write(move |tx| meta::remember_search(tx, &query))
            .await?)
    }

    pub async fn get_thread(
        &self,
        account_id: &str,
        thread_id: &str,
    ) -> CoreResult<Option<ThreadDetail>> {
        let (a, t) = (account_id.to_string(), thread_id.to_string());
        let local = self
            .inner
            .db
            .read(move |c| {
                Ok((
                    send::thread_with_sending(c, &a, &t)?,
                    threads::is_stale(c, &a, &t)?,
                ))
            })
            .await?;
        if let (Some(detail), stale) = local {
            if stale && let Ok(ctx) = self.inner.account(account_id) {
                let (inner, id) = (self.inner.clone(), thread_id.to_string());
                bolty_rt::spawn(async move {
                    let _guard = ctx.sync_lock.lock().await;
                    if let Err(e) = sync::hydrate(&inner, &ctx, &[id]).await {
                        tracing::warn!(error = %e, "stored thread not refreshed");
                    }
                });
            }
            return Ok(Some(detail));
        }
        let ctx = self.inner.account(account_id)?;
        sync::hydrate(&self.inner, &ctx, &[thread_id.to_string()]).await?;
        let (a, t) = (account_id.to_string(), thread_id.to_string());
        Ok(self
            .inner
            .db
            .read(move |c| send::thread_with_sending(c, &a, &t))
            .await?)
    }

    pub async fn attachment(
        &self,
        account_id: &str,
        message_id: &str,
        attachment_id: &str,
    ) -> CoreResult<Vec<u8>> {
        let ctx = self.inner.account(account_id)?;
        self.attachment_bytes(&ctx, message_id, attachment_id).await
    }

    // ---- lifecycle hints from the host ----

    /// App became active or the machine woke: catch up immediately.
    pub fn refresh(&self) {
        for ctx in self.inner.account_list() {
            ctx.kick.notify_one();
        }
        let inner = self.inner.clone();
        bolty_rt::spawn(async move { send::retry_waiting(&inner).await });
    }

    pub(crate) fn inner(&self) -> &Arc<Inner> {
        &self.inner
    }
}
