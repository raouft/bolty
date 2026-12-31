//! wasm-bindgen surface for the Chrome extension; mirrors bolty-ffi. Runs in a dedicated worker
//! (OPFS sync access handles are worker-only). Failures reject with an `Error` whose `name` is a
//! `CoreErrorName`.
#![cfg(target_arch = "wasm32")]

mod log_sink;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;

use bolty_auth::{AuthError, Authorizer, OAuthClient};
use bolty_core::secrets::DbSecretStore;
use bolty_core::store::Db;
use bolty_core::{CoreError, Engine, EngineConfig, ErrorKind, EventSink, ThreadListRequest};
use bolty_model::actions::ThreadAction;
use bolty_model::autocomplete::CompletionRequest;
use bolty_model::compose::ComposeMode;
use bolty_model::email_render::RenderOptions;
use bolty_model::events::CoreEvent;
use bolty_model::gmail::split_recipients;
use bolty_model::settings::Settings;
use bolty_model::snippets::{SnippetVariables, parse_recipient, render_snippet};
use bolty_model::{Draft, SnoozeKind, ThreadCursor, ThreadFilter, Timestamp};
use js_sys::{Function, Promise, Uint8Array};
use send_wrapper::SendWrapper;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sqlite_wasm_vfs::sahpool::{OpfsSAHPoolCfg, install as install_opfs};
use tsify::Tsify;
use url::Url;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, future_to_promise};

const DB_PATH: &str = "/bolty.sqlite3";

/// Clock and randomness for the OPFS VFS; sqlite-wasm-rs 0.5 only implements the older VFS trait.
#[derive(Default)]
struct BrowserOs;

impl rsqlite_vfs::OsCallback for BrowserOs {
    // One connection, so SQLite never waits on a lock; the worker can't block anyway.
    fn sleep(&self, _dur: std::time::Duration) {}

    fn random(&self, buf: &mut [u8]) -> usize {
        getrandom::fill(buf).map_or(0, |()| buf.len())
    }

    fn epoch_timestamp_in_ms(&self) -> rsqlite_vfs::VfsResult<i64> {
        Ok(js_sys::Date::now() as i64)
    }
}

#[wasm_bindgen(typescript_custom_section)]
const TS: &str = r#"
/** Unix epoch milliseconds (UTC). */
export type Timestamp = number;
export type CoreErrorName = "Offline" | "AuthExpired" | "NotFound" | "Invalid" | "Cancelled" | "Internal";
"#;

#[derive(Deserialize, Tsify)]
pub struct CoreConfig {
    /// None disables push; accounts then poll Gmail every few minutes.
    pub relay_url: Option<String>,
    /// Google OAuth Web client registered for the extension's redirect URI.
    pub google_client_id: String,
    /// `chrome.identity.getRedirectURL(...)`.
    pub redirect_uri: String,
    pub backfill_target: u32,
}

#[derive(Deserialize, Tsify)]
pub struct ThreadQuery {
    /// Empty means every connected account.
    pub account_ids: Vec<String>,
    pub mailbox: String,
    pub filter: ThreadFilter,
    pub query: Option<String>,
    pub limit: u32,
    pub cursor: Option<ThreadCursor>,
}

#[derive(Serialize, Tsify)]
pub struct SnoozeOption {
    pub id: String,
    pub label: String,
    pub wake_at: Timestamp,
}

#[derive(Serialize, Tsify)]
pub struct CoreDiagnostics {
    pub core_version: String,
    pub sqlite_version: String,
}

#[wasm_bindgen(start)]
fn init() {
    console_error_panic_hook::set_once();
    use tracing_subscriber::layer::SubscriberExt;
    let config = tracing_wasm::WASMLayerConfigBuilder::new()
        .set_report_logs_in_timings(false)
        .set_max_level(tracing::Level::INFO)
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_subscriber::filter::LevelFilter::INFO)
        .with(tracing_wasm::WASMLayer::new(config))
        .with(log_sink::SinkLayer);
    let _ = tracing::subscriber::set_global_default(subscriber);
}

/// Also hands every log line, as plain text, to `sink`; dev builds write them to a file.
#[wasm_bindgen(js_name = setLogSink)]
pub fn set_log_sink(sink: Option<Function>) {
    log_sink::set(sink);
}

fn failure(kind: ErrorKind, message: impl AsRef<str>) -> JsValue {
    let error = js_sys::Error::new(message.as_ref());
    error.set_name(&format!("{kind:?}"));
    error.into()
}

fn fail(e: CoreError) -> JsValue {
    failure(e.kind(), e.to_string())
}

fn to_js<T: Serialize + ?Sized>(value: &T) -> Result<JsValue, JsValue> {
    value
        .serialize(&serde_wasm_bindgen::Serializer::new().serialize_maps_as_objects(true))
        .map_err(|e| failure(ErrorKind::Internal, e.to_string()))
}

fn from_js<T: DeserializeOwned>(value: JsValue) -> Result<T, JsValue> {
    serde_wasm_bindgen::from_value(value).map_err(|e| failure(ErrorKind::Invalid, e.to_string()))
}

fn bytes(data: &[u8]) -> JsValue {
    Uint8Array::from(data).into()
}

/// Runs `f` on the engine and serializes its result.
fn call<T, F, Fut>(engine: &Engine, f: F) -> Promise
where
    T: Serialize,
    F: FnOnce(Engine) -> Fut + 'static,
    Fut: Future<Output = Result<T, CoreError>> + 'static,
{
    let engine = engine.clone();
    future_to_promise(async move { to_js(&f(engine).await.map_err(fail)?) })
}

struct JsEvents(SendWrapper<Function>);

impl EventSink for JsEvents {
    fn emit(&self, event: CoreEvent) {
        match to_js(&event) {
            Ok(value) => {
                if let Err(e) = self.0.call1(&JsValue::NULL, &value) {
                    tracing::warn!("event listener threw: {e:?}");
                }
            }
            Err(e) => tracing::warn!("event not serializable: {e:?}"),
        }
    }
}

/// `(url, interactive) => Promise<string>` around `chrome.identity.launchWebAuthFlow`.
struct JsAuthorizer {
    redirect_uri: String,
    authorize: SendWrapper<Function>,
}

impl Authorizer for JsAuthorizer {
    fn redirect_uri(&self) -> String {
        self.redirect_uri.clone()
    }

    fn authorize(
        &self,
        url: Url,
        interactive: bool,
    ) -> bolty_rt::BoxFuture<'_, Result<Url, AuthError>> {
        Box::pin(async move {
            let started = self
                .authorize
                .call2(
                    &JsValue::NULL,
                    &JsValue::from_str(url.as_str()),
                    &JsValue::from_bool(interactive),
                )
                .map_err(|e| auth_error(&e, interactive))?;
            let redirected = JsFuture::from(Promise::from(started))
                .await
                .map_err(|e| auth_error(&e, interactive))?;
            let redirected = redirected
                .as_string()
                .ok_or_else(|| AuthError::OAuth("authorize must resolve with a URL".into()))?;
            Url::parse(&redirected).map_err(|e| AuthError::OAuth(e.to_string()))
        })
    }
}

#[wasm_bindgen]
pub struct Core {
    engine: Engine,
}

#[wasm_bindgen]
impl Core {
    /// Opens the store on OPFS. Only one worker may hold it at a time.
    /// `authorize` runs `launchWebAuthFlow`; with `interactive: false` it must reject instead of showing UI.
    pub async fn open(
        #[wasm_bindgen(unchecked_param_type = "CoreConfig")] config: JsValue,
        #[wasm_bindgen(unchecked_param_type = "(event: CoreEvent) => void")] listener: Function,
        #[wasm_bindgen(
            unchecked_param_type = "(url: string, interactive: boolean) => Promise<string>"
        )]
        authorize: Function,
    ) -> Result<Core, JsValue> {
        let config: CoreConfig = from_js(config)?;
        install_opfs::<BrowserOs>(&OpfsSAHPoolCfg::default(), true)
            .await
            .map_err(|e| failure(ErrorKind::Internal, format!("OPFS unavailable: {e}")))?;
        let db = Db::open(Path::new(DB_PATH)).map_err(|e| fail(e.into()))?;
        let relay_url = config
            .relay_url
            .filter(|url| !url.is_empty())
            .map(|url| Url::parse(&url))
            .transpose()
            .map_err(|e| failure(ErrorKind::Invalid, e.to_string()))?;
        let engine = Engine::open(EngineConfig {
            db: db.clone(),
            relay_url,
            google: OAuthClient {
                client_id: config.google_client_id,
                client_secret: None,
                endpoints: Default::default(),
            },
            authorizer: Some(Arc::new(JsAuthorizer {
                redirect_uri: config.redirect_uri,
                authorize: SendWrapper::new(authorize),
            })),
            secrets: Arc::new(DbSecretStore(db)),
            events: Arc::new(JsEvents(SendWrapper::new(listener))),
            backfill_target: config.backfill_target,
            gmail_endpoints: None,
        })
        .map_err(fail)?;
        Ok(Core { engine })
    }

    #[wasm_bindgen(unchecked_return_type = "CoreDiagnostics")]
    pub fn diagnostics(&self) -> Result<JsValue, JsValue> {
        let sqlite_version = self
            .engine
            .db()
            .read_blocking(|c| Ok(c.query_row("SELECT sqlite_version()", [], |r| r.get(0))?))
            .unwrap_or_default();
        to_js(&CoreDiagnostics {
            core_version: bolty_core::CORE_VERSION.to_string(),
            sqlite_version,
        })
    }

    /// Starts sync for every stored account plus timers.
    #[wasm_bindgen(unchecked_return_type = "Promise<void>")]
    pub fn start(&self) -> Promise {
        call(&self.engine, |e| async move { e.start().await })
    }

    /// Call when the browser wakes or regains network.
    pub fn refresh(&self) {
        self.engine.refresh();
    }

    // ---- accounts ----

    /// Interactive Google sign-in through the `authorize` function given to `open`.
    /// `loginHint` preselects the Google account, for signing an account in again.
    #[wasm_bindgen(js_name = connectAccount, unchecked_return_type = "Promise<AccountSummary>")]
    pub fn connect_account(&self, login_hint: Option<String>) -> Promise {
        call(&self.engine, move |e| async move {
            e.connect_account(login_hint.as_deref()).await
        })
    }

    /// The service worker's Web Push subscription endpoint, or null when unsubscribed.
    #[wasm_bindgen(js_name = setPushEndpoint, unchecked_return_type = "Promise<void>")]
    pub fn set_push_endpoint(&self, endpoint: Option<String>) -> Promise {
        call(&self.engine, move |e| async move {
            e.set_push_endpoint(endpoint).await
        })
    }

    /// Key for `pushManager.subscribe`; null when the relay has Web Push disabled.
    #[wasm_bindgen(js_name = vapidPublicKey, unchecked_return_type = "Promise<string | null>")]
    pub fn vapid_public_key(&self) -> Promise {
        call(&self.engine, |e| async move { e.vapid_public_key().await })
    }

    #[wasm_bindgen(js_name = cancelConnect)]
    pub fn cancel_connect(&self) {
        self.engine.cancel_connect();
    }

    #[wasm_bindgen(js_name = disconnectAccount, unchecked_return_type = "Promise<void>")]
    pub fn disconnect_account(&self, account_id: String) -> Promise {
        call(&self.engine, move |e| async move {
            e.disconnect_account(&account_id).await
        })
    }

    #[wasm_bindgen(unchecked_return_type = "Promise<AccountSummary[]>")]
    pub fn accounts(&self) -> Promise {
        call(&self.engine, |e| async move { e.accounts().await })
    }

    #[wasm_bindgen(js_name = setAccountOrder, unchecked_return_type = "Promise<void>")]
    pub fn set_account_order(&self, ids: Vec<String>) -> Promise {
        call(&self.engine, move |e| async move {
            e.set_account_order(ids).await
        })
    }

    #[wasm_bindgen(js_name = syncStates, unchecked_return_type = "SyncState[]")]
    pub fn sync_states(&self) -> Result<JsValue, JsValue> {
        to_js(&self.engine.sync_states())
    }

    // ---- reading ----

    #[wasm_bindgen(unchecked_return_type = "Promise<Mailbox[]>")]
    pub fn mailboxes(&self, account_ids: Vec<String>) -> Promise {
        call(&self.engine, move |e| async move {
            e.mailboxes(account_ids).await
        })
    }

    #[wasm_bindgen(unchecked_return_type = "Promise<Label[]>")]
    pub fn labels(&self, account_id: String) -> Promise {
        call(
            &self.engine,
            move |e| async move { e.labels(&account_id).await },
        )
    }

    #[wasm_bindgen(js_name = createLabel, unchecked_return_type = "Promise<Label>")]
    pub fn create_label(&self, account_id: String, name: String) -> Promise {
        call(&self.engine, move |e| async move {
            e.create_label(&account_id, &name).await
        })
    }

    /// Sender suggestions for search.
    #[wasm_bindgen(js_name = searchContacts, unchecked_return_type = "Promise<Contact[]>")]
    pub fn search_contacts(&self, query: String, limit: u32) -> Promise {
        call(&self.engine, move |e| async move {
            e.search_contacts(query, limit).await
        })
    }

    /// Ghost text to show after the caret in the message body.
    #[wasm_bindgen(unchecked_return_type = "Promise<string | undefined>")]
    pub fn complete(
        &self,
        #[wasm_bindgen(unchecked_param_type = "CompletionRequest")] request: JsValue,
    ) -> Result<Promise, JsValue> {
        let request: CompletionRequest = from_js(request)?;
        Ok(call(&self.engine, move |e| async move {
            e.complete(request).await
        }))
    }

    #[wasm_bindgen(js_name = recentSearches, unchecked_return_type = "Promise<string[]>")]
    pub fn recent_searches(&self) -> Promise {
        call(
            &self.engine,
            move |e| async move { e.recent_searches().await },
        )
    }

    #[wasm_bindgen(js_name = rememberSearch, unchecked_return_type = "Promise<void>")]
    pub fn remember_search(&self, query: String) -> Promise {
        call(&self.engine, move |e| async move {
            e.remember_search(query).await
        })
    }

    #[wasm_bindgen(unchecked_return_type = "Promise<ThreadPage>")]
    pub fn threads(
        &self,
        #[wasm_bindgen(unchecked_param_type = "ThreadQuery")] query: JsValue,
    ) -> Result<Promise, JsValue> {
        let query: ThreadQuery = from_js(query)?;
        Ok(call(&self.engine, move |e| async move {
            e.list_threads(ThreadListRequest {
                account_ids: query.account_ids,
                mailbox: query.mailbox,
                filter: query.filter,
                query: query.query,
                limit: query.limit,
                cursor: query.cursor,
            })
            .await
        }))
    }

    #[wasm_bindgen(unchecked_return_type = "Promise<ThreadDetail | null>")]
    pub fn thread(&self, account_id: String, thread_id: String) -> Promise {
        call(&self.engine, move |e| async move {
            e.get_thread(&account_id, &thread_id).await
        })
    }

    #[wasm_bindgen(unchecked_return_type = "Promise<Uint8Array>")]
    pub fn attachment(
        &self,
        account_id: String,
        message_id: String,
        attachment_id: String,
    ) -> Promise {
        let engine = self.engine.clone();
        future_to_promise(async move {
            let data = engine
                .attachment(&account_id, &message_id, &attachment_id)
                .await
                .map_err(fail)?;
            Ok(bytes(&data))
        })
    }

    /// SVG of the sender's brand logo, or null when the brand has none.
    #[wasm_bindgen(js_name = senderLogo, unchecked_return_type = "Promise<Uint8Array | null>")]
    pub fn sender_logo(&self, email: String) -> Promise {
        let engine = self.engine.clone();
        future_to_promise(async move {
            Ok(engine
                .sender_logo(&email)
                .await
                .map_or(JsValue::NULL, |svg| bytes(&svg)))
        })
    }

    // ---- actions ----

    #[wasm_bindgen(unchecked_return_type = "Promise<void>")]
    pub fn perform(
        &self,
        account_id: String,
        thread_ids: Vec<String>,
        #[wasm_bindgen(unchecked_param_type = "ThreadAction")] action: JsValue,
    ) -> Result<Promise, JsValue> {
        let action: ThreadAction = from_js(action)?;
        Ok(call(&self.engine, move |e| async move {
            e.perform(&account_id, thread_ids, action).await
        }))
    }

    /// A typed time ("8 am", "3 days", "aug 7") as a timestamp, or undefined.
    #[wasm_bindgen(js_name = parseWhen)]
    pub fn parse_when(&self, text: String) -> Option<f64> {
        self.engine.parse_when(&text).map(|at| at as f64)
    }

    #[wasm_bindgen(js_name = snoozeOptions, unchecked_return_type = "SnoozeOption[]")]
    pub fn snooze_options(&self) -> Result<JsValue, JsValue> {
        let options: Vec<SnoozeOption> = self
            .engine
            .snooze_presets()
            .into_iter()
            .map(|(p, wake_at)| SnoozeOption {
                id: p.id,
                label: p.label,
                wake_at,
            })
            .collect();
        to_js(&options)
    }

    #[wasm_bindgen(unchecked_return_type = "Promise<void>")]
    pub fn snooze(
        &self,
        account_id: String,
        thread_id: String,
        wake_at: f64,
        #[wasm_bindgen(unchecked_param_type = "SnoozeKind")] kind: JsValue,
    ) -> Result<Promise, JsValue> {
        let kind: SnoozeKind = from_js(kind)?;
        Ok(call(&self.engine, move |e| async move {
            e.snooze(&account_id, &thread_id, wake_at as Timestamp, kind)
                .await
        }))
    }

    #[wasm_bindgen(unchecked_return_type = "Promise<void>")]
    pub fn unsnooze(&self, account_id: String, thread_id: String) -> Promise {
        call(&self.engine, move |e| async move {
            e.unsnooze(&account_id, &thread_id).await
        })
    }

    // ---- compose ----

    #[wasm_bindgen(unchecked_return_type = "Promise<Draft>")]
    pub fn compose(
        &self,
        account_id: String,
        #[wasm_bindgen(unchecked_param_type = "ComposeMode")] mode: JsValue,
        thread_id: Option<String>,
    ) -> Result<Promise, JsValue> {
        let mode: ComposeMode = from_js(mode)?;
        Ok(call(&self.engine, move |e| async move {
            e.compose(&account_id, mode, thread_id).await
        }))
    }

    #[wasm_bindgen(js_name = copyThread, unchecked_return_type = "Promise<CopiedMail>")]
    pub fn copy_thread(&self, account_id: String, thread_id: String, whole: bool) -> Promise {
        call(&self.engine, move |e| async move {
            e.copy_thread(&account_id, &thread_id, whole).await
        })
    }

    #[wasm_bindgen(js_name = composePasted, unchecked_return_type = "Promise<Draft>")]
    pub fn compose_pasted(&self, account_id: String, subject: String, text: String) -> Promise {
        call(&self.engine, move |e| async move {
            e.compose_pasted(&account_id, subject, text).await
        })
    }

    #[wasm_bindgen(js_name = composeMailto, unchecked_return_type = "Promise<Draft>")]
    pub fn compose_mailto(&self, account_id: String, url: String) -> Promise {
        call(&self.engine, move |e| async move {
            e.compose_mailto(&account_id, &url).await
        })
    }

    #[wasm_bindgen(js_name = saveDraft, unchecked_return_type = "Promise<Draft>")]
    pub fn save_draft(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Draft")] draft: JsValue,
    ) -> Result<Promise, JsValue> {
        let draft: Draft = from_js(draft)?;
        Ok(call(&self.engine, move |e| async move {
            e.save_draft(draft).await
        }))
    }

    /// Leaving the composer: keeps a draft with something in it, drops one without.
    #[wasm_bindgen(js_name = closeDraft, unchecked_return_type = "Promise<Draft | undefined>")]
    pub fn close_draft(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Draft")] draft: JsValue,
        edited: bool,
    ) -> Result<Promise, JsValue> {
        let draft: Draft = from_js(draft)?;
        Ok(call(&self.engine, move |e| async move {
            e.close_draft(draft, edited).await
        }))
    }

    /// The draft behind a draft row in the list.
    #[wasm_bindgen(unchecked_return_type = "Promise<Draft | undefined>")]
    pub fn draft(&self, draft_id: String) -> Promise {
        call(
            &self.engine,
            move |e| async move { e.draft(draft_id).await },
        )
    }

    /// The reply being written on a thread, reopened under it when the thread opens.
    #[wasm_bindgen(js_name = threadDraft, unchecked_return_type = "Promise<Draft | undefined>")]
    pub fn thread_draft(&self, account_id: String, thread_id: String) -> Promise {
        call(&self.engine, move |e| async move {
            e.thread_draft(account_id, thread_id).await
        })
    }

    #[wasm_bindgen(unchecked_return_type = "Promise<Draft[]>")]
    pub fn drafts(&self, account_ids: Vec<String>) -> Promise {
        call(
            &self.engine,
            move |e| async move { e.drafts(account_ids).await },
        )
    }

    #[wasm_bindgen(js_name = deleteDraft, unchecked_return_type = "Promise<void>")]
    pub fn delete_draft(&self, draft_id: String) -> Promise {
        call(&self.engine, move |e| async move {
            e.delete_draft(&draft_id).await
        })
    }

    /// Stores a picked file's bytes; add the result to the draft's attachments.
    #[wasm_bindgen(js_name = addAttachment, unchecked_return_type = "Promise<DraftAttachment>")]
    pub fn add_attachment(&self, filename: String, mime_type: String, data: Vec<u8>) -> Promise {
        call(&self.engine, move |e| async move {
            e.add_attachment(filename, mime_type, data).await
        })
    }

    #[wasm_bindgen(js_name = sendDraft, unchecked_return_type = "Promise<Draft>")]
    pub fn send_draft(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Draft")] draft: JsValue,
        delay_ms: f64,
    ) -> Result<Promise, JsValue> {
        let draft: Draft = from_js(draft)?;
        Ok(call(&self.engine, move |e| async move {
            e.send_draft(draft, delay_ms as i64).await
        }))
    }

    // ---- settings ----

    #[wasm_bindgen(unchecked_return_type = "Promise<Settings>")]
    pub fn settings(&self) -> Promise {
        call(&self.engine, move |e| async move { e.settings().await })
    }

    #[wasm_bindgen(js_name = setSettings, unchecked_return_type = "Promise<void>")]
    pub fn set_settings(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Settings")] settings: JsValue,
    ) -> Result<Promise, JsValue> {
        let settings: Settings = from_js(settings)?;
        Ok(call(&self.engine, move |e| async move {
            e.set_settings(settings).await
        }))
    }

    #[wasm_bindgen(unchecked_return_type = "Promise<string>")]
    pub fn signature(&self, account_id: String) -> Promise {
        call(&self.engine, move |e| async move {
            e.signature(&account_id).await
        })
    }

    #[wasm_bindgen(js_name = setSignature, unchecked_return_type = "Promise<void>")]
    pub fn set_signature(&self, account_id: String, body: String) -> Promise {
        call(&self.engine, move |e| async move {
            e.set_signature(&account_id, &body).await
        })
    }

    #[wasm_bindgen(unchecked_return_type = "Promise<Snippet[]>")]
    pub fn snippets(&self, account_ids: Vec<String>) -> Promise {
        call(&self.engine, move |e| async move {
            e.snippets(account_ids).await
        })
    }

    /// Creates the snippet when `id` is undefined, otherwise updates it.
    #[wasm_bindgen(js_name = saveSnippet, unchecked_return_type = "Promise<Snippet>")]
    pub fn save_snippet(
        &self,
        id: Option<String>,
        account_id: String,
        name: String,
        body: String,
    ) -> Promise {
        call(&self.engine, move |e| async move {
            e.save_snippet(id, account_id, name, body).await
        })
    }

    #[wasm_bindgen(js_name = deleteSnippet, unchecked_return_type = "Promise<void>")]
    pub fn delete_snippet(&self, id: String) -> Promise {
        call(
            &self.engine,
            move |e| async move { e.delete_snippet(&id).await },
        )
    }

    #[wasm_bindgen(js_name = cancelSend, unchecked_return_type = "Promise<Draft | null>")]
    pub fn cancel_send(&self, draft_id: String) -> Promise {
        call(&self.engine, move |e| async move {
            e.cancel_send(&draft_id).await
        })
    }
}

/// `authorize` rejects with an Error named `Cancelled` when the user closes the sign-in page; a
/// silent attempt that fails means Google wants the user.
fn auth_error(value: &JsValue, interactive: bool) -> AuthError {
    match value.dyn_ref::<js_sys::Error>() {
        Some(e) if String::from(e.name()) == "Cancelled" => AuthError::Cancelled,
        Some(e) if String::from(e.name()) == "SignInRequired" => AuthError::SignInRequired,
        // A silent renewal that failed for any other reason (offline, page load timeout) is retried.
        _ if !interactive => AuthError::Network(js_message(value)),
        _ => AuthError::OAuth(js_message(value)),
    }
}

fn js_message(value: &JsValue) -> String {
    value
        .dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| value.as_string())
        .unwrap_or_else(|| format!("{value:?}"))
}

#[wasm_bindgen(js_name = recipientParts, unchecked_return_type = "RecipientParts")]
pub fn recipient_parts(recipient: String) -> Result<JsValue, JsValue> {
    to_js(&parse_recipient(&recipient))
}

#[wasm_bindgen(js_name = splitRecipients)]
pub fn split_recipients_js(value: String) -> Vec<String> {
    split_recipients(&value)
}

#[wasm_bindgen(js_name = renderSnippet)]
pub fn render_snippet_js(
    body: String,
    #[wasm_bindgen(unchecked_param_type = "SnippetVariables")] variables: JsValue,
) -> Result<String, JsValue> {
    let variables: SnippetVariables = from_js(variables)?;
    Ok(render_snippet(&body, &variables))
}

#[wasm_bindgen(js_name = renderEmail, unchecked_return_type = "RenderedEmail")]
pub fn render_email(
    html: String,
    text: String,
    has_html: bool,
    #[wasm_bindgen(unchecked_param_type = "RenderOptions")] options: JsValue,
) -> Result<JsValue, JsValue> {
    let options: RenderOptions = from_js(options)?;
    to_js(&bolty_model::email_render::render_email(
        &html, &text, has_html, &options,
    ))
}
