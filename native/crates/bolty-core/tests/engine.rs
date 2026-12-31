//! End-to-end engine tests against mocked relay, Google OAuth and Gmail servers.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bolty_auth::{Endpoints as AuthEndpoints, OAuthClient};
use bolty_core::engine::StoredCredential;
use bolty_core::secrets::{MemorySecretStore, SecretStore};
use bolty_core::store::{Db, meta, threads};
use bolty_core::{Engine, EngineConfig, EventSink, ThreadListRequest};
use bolty_gmail::Endpoints;
use bolty_model::actions::ThreadAction;
use bolty_model::autocomplete::CompletionRequest;
use bolty_model::compose::ComposeMode;
use bolty_model::events::CoreEvent;
use bolty_model::settings::{Settings, Theme, UndoSend};
use bolty_model::{
    Account, Draft, DraftAttachment, DraftStatus, SnoozeKind, SystemMailbox, ThreadCursor,
    ThreadSummary,
};
use serde_json::{Value, json};
use tokio::sync::Notify;
use url::Url;
use wiremock::matchers::{body_string_contains, method, path, path_regex};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const ACCOUNT: &str = "gmail:me@example.com";
const TOPIC: &str = "projects/p/topics/gmail";
const GMAIL_BASE: &str = "/gmail/v1/users/me";
const T1_DATE: i64 = 1_700_000_300_000;
const T2_DATE: i64 = 1_700_000_200_000;
const T3_DATE: i64 = 1_700_000_100_000;

// ---- event sink ----

#[derive(Default)]
struct Sink {
    events: Mutex<Vec<CoreEvent>>,
    notify: Notify,
}

impl EventSink for Sink {
    fn emit(&self, event: CoreEvent) {
        self.events.lock().unwrap().push(event);
        self.notify.notify_waiters();
    }
}

// ---- fake Gmail / relay state ----

#[derive(Default)]
struct Fake {
    threads: Mutex<BTreeMap<String, Value>>,
    modify_status: AtomicU16,
    /// Gmail history records, each with a numeric `id`.
    history: Mutex<Vec<Value>>,
    history_id: AtomicI64,
    /// When set, `history.list` answers 404 like an expired cursor.
    history_expired: AtomicBool,
    /// Gmail drafts by id: `{"id", "message": <full message>}`; the raw is kept as `message.raw`.
    drafts: Mutex<BTreeMap<String, Value>>,
    draft_seq: AtomicI64,
    /// When set, deleting a Gmail draft fails like a dropped connection.
    draft_delete_fails: AtomicBool,
    /// Drafts sent from another client, by draft id: the id can still reach the sent message,
    /// and deleting the draft deletes it.
    sent_drafts: Mutex<BTreeMap<String, Value>>,
    /// Mail sent with `drafts.send`, after which the draft id answers 404.
    sent: Mutex<Vec<Value>>,
    send_fault: Mutex<Option<SendFault>>,
}

/// What `drafts.send` does wrong, until cleared.
#[derive(Clone, Copy, PartialEq)]
enum SendFault {
    /// Sends the mail, then answers 500.
    AnswerLost,
    /// Answers 503 without sending.
    Unavailable,
    /// Answers 400: this mail will never go out.
    Refused,
}

/// A sent raw message as Gmail lists it on a thread.
fn sent_message(id: &str, thread: &str, raw: &str) -> Value {
    let unfolded = raw.replace("\r\n ", " ");
    let header = |name: &str| {
        unfolded
            .lines()
            .take_while(|l| !l.is_empty())
            .find_map(|l| l.strip_prefix(&format!("{name}: ")))
            .unwrap_or_default()
            .to_string()
    };
    let text = raw
        .split("Content-Type: text/plain")
        .nth(1)
        .and_then(|p| p.split_once("\r\n\r\n"))
        .map(|(_, body)| body.split("\r\n--").next().unwrap_or_default())
        .unwrap_or_default();
    // Only tracked mail needs its HTML back.
    let html = raw
        .split("Content-Type: text/html")
        .nth(1)
        .and_then(|p| p.split_once("\r\n\r\n"))
        .map(|(_, body)| body.split("\r\n--").next().unwrap_or_default())
        .map(|body| body.replace("=\r\n", "").replace("=3D", "="))
        .filter(|body| body.contains("/o/bolty/"));
    let (mime, text) = match &html {
        Some(html) => ("text/html", html.as_str()),
        None => ("text/plain", text),
    };
    json!({
        "id": id,
        "threadId": thread,
        "labelIds": ["SENT"],
        "snippet": text,
        "internalDate": bolty_core::engine::now_ms().to_string(),
        "payload": {
            "mimeType": mime,
            "headers": [
                {"name": "Subject", "value": header("Subject")},
                {"name": "From", "value": "me@example.com"},
                {"name": "To", "value": header("To")},
            ],
            "body": {"data": b64(text), "size": text.len()},
        },
    })
}

/// A draft as another client leaves it in Gmail: a reply on `thread` saying `body`.
fn gdraft(id: &str, message_id: &str, thread: &str, body: &str) -> Value {
    json!({
        "id": id,
        "message": {
            "id": message_id,
            "threadId": thread,
            "labelIds": ["DRAFT"],
            "internalDate": "1700000000000",
            "payload": {
                "mimeType": "text/plain",
                "headers": [
                    {"name": "Subject", "value": "Re: Quarterly report"},
                    {"name": "From", "value": "me@example.com"},
                    {"name": "To", "value": "Alice Smith <alice@example.com>"},
                    {"name": "In-Reply-To", "value": format!("<{thread}@mail.example.com>")},
                ],
                "body": {"data": b64(body), "size": body.len()},
            },
        },
    })
}

fn draft_raw(draft: &Value) -> String {
    let raw = draft["message"]["raw"].as_str().unwrap_or_default();
    String::from_utf8(URL_SAFE_NO_PAD.decode(raw).unwrap()).unwrap()
}

fn b64(s: &str) -> String {
    URL_SAFE_NO_PAD.encode(s)
}

fn gthread(
    id: &str,
    labels: &[&str],
    date_ms: i64,
    from: &str,
    subject: &str,
    body: &str,
) -> Value {
    json!({
        "id": id,
        "historyId": "1",
        "messages": [{
            "id": format!("{id}-m1"),
            "threadId": id,
            "labelIds": labels,
            "snippet": body,
            "internalDate": date_ms.to_string(),
            "payload": {
                "mimeType": "text/plain",
                "headers": [
                    {"name": "Subject", "value": subject},
                    {"name": "From", "value": from},
                    {"name": "To", "value": "me@example.com"},
                    {"name": "Message-ID", "value": format!("<{id}@mail.example.com>")},
                ],
                "body": {"data": b64(body), "size": body.len()},
            },
        }],
    })
}

fn thread_labels(thread: &Value) -> Vec<String> {
    thread["messages"][0]["labelIds"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|l| l.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn multipart(parts: &[(usize, u16, String)]) -> ResponseTemplate {
    let mut body = String::new();
    for (i, status, json) in parts {
        body.push_str(&format!(
            "--batch_resp\r\nContent-Type: application/http\r\nContent-ID: <response-item-{i}>\r\n\r\n\
             HTTP/1.1 {status} X\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{json}\r\n"
        ));
    }
    body.push_str("--batch_resp--\r\n");
    ResponseTemplate::new(200).set_body_raw(body, "multipart/mixed; boundary=batch_resp")
}

/// `(item index, thread id)` for every GET line in a Gmail batch request body.
fn batch_items(body: &[u8]) -> Vec<(usize, String)> {
    let text = String::from_utf8_lossy(body);
    let mut index = None;
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Content-ID: <item-") {
            index = rest.trim_end_matches('>').parse().ok();
        } else if let (Some(rest), Some(i)) = (line.strip_prefix("GET "), index) {
            let path = rest.split('?').next().unwrap_or_default();
            out.push((i, path.rsplit('/').next().unwrap_or_default().to_string()));
        }
    }
    out
}

fn query_values(req: &Request, key: &str) -> Vec<String> {
    req.url
        .query_pairs()
        .filter(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
        .collect()
}

async fn mount_relay(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/config"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"gmailTopic": TOPIC, "vapidPublicKey": null})),
        )
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/devices"))
        .respond_with(
            ResponseTemplate::new(201).set_body_json(json!({"deviceToken": "dev.secret"})),
        )
        .mount(server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/devices/current"))
        .respond_with(ResponseTemplate::new(204))
        .mount(server)
        .await;
    // Closes right away, so the client reconnects with backoff.
    Mock::given(method("GET"))
        .and(path("/events"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw("event: check\ndata: {}\n\n", "text/event-stream"),
        )
        .mount(server)
        .await;
}

async fn mount_oauth(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("refresh_token=revoked"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant"})))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"access_token": "gmail-token", "expires_in": 3599})),
        )
        .mount(server)
        .await;
}

async fn mount_history(server: &MockServer, fake: &Arc<Fake>) {
    let f = fake.clone();
    Mock::given(method("GET"))
        .and(path(format!("{GMAIL_BASE}/profile")))
        .respond_with(move |_: &Request| {
            ResponseTemplate::new(200).set_body_json(json!({
                "emailAddress": "me@example.com",
                "historyId": f.history_id.load(Ordering::SeqCst).to_string(),
            }))
        })
        .mount(server)
        .await;
    let f = fake.clone();
    Mock::given(method("GET"))
        .and(path(format!("{GMAIL_BASE}/history")))
        .respond_with(move |req: &Request| {
            if f.history_expired.load(Ordering::SeqCst) {
                return ResponseTemplate::new(404)
                    .set_body_json(json!({"error": {"code": 404, "message": "Not Found"}}));
            }
            let start: i64 = query_values(req, "startHistoryId")
                .first()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let history: Vec<Value> = f
                .history
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r["id"].as_str().unwrap().parse::<i64>().unwrap() > start)
                .cloned()
                .collect();
            ResponseTemplate::new(200).set_body_json(json!({
                "history": history,
                "historyId": f.history_id.load(Ordering::SeqCst).to_string(),
            }))
        })
        .mount(server)
        .await;
    let f = fake.clone();
    Mock::given(method("POST"))
        .and(path(format!("{GMAIL_BASE}/watch")))
        .respond_with(move |_: &Request| {
            ResponseTemplate::new(200).set_body_json(json!({
                "historyId": f.history_id.load(Ordering::SeqCst).to_string(),
                "expiration": "1893456000000",
            }))
        })
        .mount(server)
        .await;
}

async fn mount_gmail(server: &MockServer, fake: &Arc<Fake>) {
    Mock::given(method("GET"))
        .and(path(format!("{GMAIL_BASE}/labels")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "labels": [
                {"id": "INBOX", "name": "INBOX", "type": "system"},
                {"id": "UNREAD", "name": "UNREAD", "type": "system"},
                {"id": "SENT", "name": "SENT", "type": "system"},
                {"id": "Label_1", "name": "Finance", "type": "user"},
            ],
        })))
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path_regex(format!("^{GMAIL_BASE}/labels/[A-Z_]+$")))
        .respond_with(|req: &Request| {
            let id = req.url.path().rsplit('/').next().unwrap().to_string();
            let (unread, total) = if id == "INBOX" { (2, 3) } else { (0, 0) };
            ResponseTemplate::new(200).set_body_json(json!({
                "id": id, "name": id, "type": "system",
                "threadsUnread": unread, "threadsTotal": total,
            }))
        })
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path("/userinfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "1", "email": "me@example.com", "name": "Me Myself",
        })))
        .mount(server)
        .await;

    let f = fake.clone();
    Mock::given(method("GET"))
        .and(path(format!("{GMAIL_BASE}/threads")))
        .respond_with(move |req: &Request| {
            let wanted = query_values(req, "labelIds");
            let mut hits: Vec<(i64, String)> = f
                .threads
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, t)| {
                    let labels = thread_labels(t);
                    wanted.iter().all(|w| labels.contains(w))
                })
                .map(|(id, t)| {
                    (
                        t["messages"][0]["internalDate"]
                            .as_str()
                            .unwrap()
                            .parse()
                            .unwrap(),
                        id.clone(),
                    )
                })
                .collect();
            let before = query_values(req, "q").iter().find_map(|q| {
                q.split_whitespace()
                    .find_map(|w| w.strip_prefix("before:")?.parse::<i64>().ok())
            });
            if let Some(secs) = before {
                hits.retain(|(date, _)| *date < secs * 1000);
            }
            hits.sort_by(|a, b| b.cmp(a));
            if let Some(max) = query_values(req, "maxResults").first() {
                hits.truncate(max.parse().unwrap());
            }
            let all = f.threads.lock().unwrap();
            let threads: Vec<Value> = hits
                .into_iter()
                .map(|(_, id)| json!({"id": id, "historyId": all[&id]["historyId"]}))
                .collect();
            ResponseTemplate::new(200)
                .set_body_json(json!({"threads": threads, "resultSizeEstimate": threads.len()}))
        })
        .mount(server)
        .await;

    let f = fake.clone();
    Mock::given(method("POST"))
        .and(path("/batch"))
        .respond_with(move |req: &Request| {
            let threads = f.threads.lock().unwrap();
            let parts: Vec<(usize, u16, String)> = batch_items(&req.body)
                .into_iter()
                .map(|(i, id)| match threads.get(&id) {
                    Some(t) => (i, 200, t.to_string()),
                    None => (
                        i,
                        404,
                        json!({"error": {"code": 404, "message": "Not Found"}}).to_string(),
                    ),
                })
                .collect();
            multipart(&parts)
        })
        .mount(server)
        .await;

    let f = fake.clone();
    Mock::given(method("POST"))
        .and(path_regex(format!("^{GMAIL_BASE}/threads/[^/]+/modify$")))
        .respond_with(move |req: &Request| {
            let status = f.modify_status.load(Ordering::SeqCst);
            if status != 200 {
                return ResponseTemplate::new(status)
                    .insert_header("Retry-After", "0")
                    .set_body_json(json!({"error": {"code": status, "message": "mock failure"}}));
            }
            let id = req.url.path().split('/').rev().nth(1).unwrap().to_string();
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            let strings = |key: &str| -> Vec<String> {
                body[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            };
            let (add, remove) = (strings("addLabelIds"), strings("removeLabelIds"));
            if let Some(t) = f.threads.lock().unwrap().get_mut(&id) {
                let mut labels = thread_labels(t);
                labels.retain(|l| !remove.contains(l));
                for l in add {
                    if !labels.contains(&l) {
                        labels.push(l);
                    }
                }
                t["messages"][0]["labelIds"] = json!(labels);
            }
            ResponseTemplate::new(200).set_body_json(json!({"id": id}))
        })
        .mount(server)
        .await;

    let f = fake.clone();
    Mock::given(method("GET"))
        .and(path(format!("{GMAIL_BASE}/drafts")))
        .respond_with(move |_: &Request| {
            let drafts: Vec<Value> = f
                .drafts
                .lock()
                .unwrap()
                .values()
                .map(|d| json!({"id": d["id"], "message": {"id": d["message"]["id"], "threadId": d["message"]["threadId"]}}))
                .collect();
            ResponseTemplate::new(200).set_body_json(json!({ "drafts": drafts }))
        })
        .mount(server)
        .await;

    let f = fake.clone();
    Mock::given(method("GET"))
        .and(path_regex(format!("^{GMAIL_BASE}/drafts/[^/]+$")))
        .respond_with(move |req: &Request| {
            let id = req.url.path().rsplit('/').next().unwrap();
            let found = f.drafts.lock().unwrap().get(id).cloned();
            match found.or_else(|| f.sent_drafts.lock().unwrap().get(id).cloned()) {
                Some(d) => ResponseTemplate::new(200).set_body_json(d),
                None => ResponseTemplate::new(404),
            }
        })
        .mount(server)
        .await;

    let f = fake.clone();
    Mock::given(method("POST"))
        .and(path(format!("{GMAIL_BASE}/drafts")))
        .respond_with(move |req: &Request| {
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            let n = f.draft_seq.fetch_add(1, Ordering::SeqCst);
            let id = format!("r{n}");
            let thread = body["message"]["threadId"].as_str().map_or(format!("dt{n}"), str::to_string);
            let draft = json!({"id": id, "message": {"id": format!("dm{n}"), "threadId": thread, "labelIds": ["DRAFT"], "raw": body["message"]["raw"]}});
            f.drafts.lock().unwrap().insert(id, draft.clone());
            ResponseTemplate::new(200).set_body_json(draft)
        })
        .mount(server)
        .await;

    let f = fake.clone();
    Mock::given(method("PUT"))
        .and(path_regex(format!("^{GMAIL_BASE}/drafts/[^/]+$")))
        .respond_with(move |req: &Request| {
            let id = req.url.path().rsplit('/').next().unwrap().to_string();
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            let n = f.draft_seq.fetch_add(1, Ordering::SeqCst);
            let mut drafts = f.drafts.lock().unwrap();
            // Gmail makes a sent draft a draft again when it's updated; the sent mail stays.
            let was_sent = f.sent_drafts.lock().unwrap().get(&id).cloned().or_else(|| {
                f.sent
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|d| d["id"] == id.as_str())
                    .cloned()
            });
            if let (false, Some(mut d)) = (drafts.contains_key(&id), was_sent) {
                d["message"]["labelIds"] = json!(["DRAFT"]);
                drafts.insert(id.clone(), d);
            }
            let Some(d) = drafts.get_mut(&id) else {
                return ResponseTemplate::new(404);
            };
            d["message"]["id"] = json!(format!("dm{n}"));
            d["message"]["raw"] = body["message"]["raw"].clone();
            ResponseTemplate::new(200).set_body_json(d.clone())
        })
        .mount(server)
        .await;

    let f = fake.clone();
    Mock::given(method("DELETE"))
        .and(path_regex(format!("^{GMAIL_BASE}/drafts/[^/]+$")))
        .respond_with(move |req: &Request| {
            if f.draft_delete_fails.load(Ordering::SeqCst) {
                return ResponseTemplate::new(503);
            }
            let id = req.url.path().rsplit('/').next().unwrap();
            let removed = f.drafts.lock().unwrap().remove(id);
            match removed.or_else(|| f.sent_drafts.lock().unwrap().remove(id)) {
                Some(_) => ResponseTemplate::new(204),
                None => ResponseTemplate::new(404),
            }
        })
        .mount(server)
        .await;

    let f = fake.clone();
    Mock::given(method("POST"))
        .and(path(format!("{GMAIL_BASE}/drafts/send")))
        .respond_with(move |req: &Request| {
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            let id = body["id"].as_str().unwrap();
            let fault = *f.send_fault.lock().unwrap();
            let failure = |status: u16| {
                ResponseTemplate::new(status)
                    .set_body_json(json!({"error": {"code": status, "message": "mock failure"}}))
            };
            match fault {
                Some(SendFault::Unavailable) => return failure(503),
                Some(SendFault::Refused) => return failure(400),
                _ => {}
            }
            let Some(mut d) = f.drafts.lock().unwrap().remove(id) else {
                return ResponseTemplate::new(404);
            };
            if let Some(raw) = body["message"]["raw"].as_str() {
                d["message"]["raw"] = json!(raw);
            }
            let thread = d["message"]["threadId"].as_str().unwrap().to_string();
            let message_id = d["message"]["id"].as_str().unwrap().to_string();
            let message = sent_message(&message_id, &thread, &draft_raw(&d));
            f.threads
                .lock()
                .unwrap()
                .entry(thread.clone())
                .or_insert_with(|| json!({"id": thread, "historyId": "2", "messages": []}))["messages"]
                .as_array_mut()
                .unwrap()
                .push(message);
            f.sent.lock().unwrap().push(d);
            if fault == Some(SendFault::AnswerLost) {
                return failure(500);
            }
            ResponseTemplate::new(200)
                .set_body_json(json!({"id": message_id, "threadId": thread}))
        })
        .mount(server)
        .await;
}

// ---- harness ----

struct Harness {
    engine: Engine,
    relay: MockServer,
    gmail: MockServer,
    sink: Arc<Sink>,
    fake: Arc<Fake>,
    secrets: Arc<MemorySecretStore>,
    _dir: tempfile::TempDir,
}

impl Harness {
    /// Starts an engine with one seeded account against a Gmail holding t1..t3 in the inbox.
    async fn start() -> Self {
        Self::start_with("refresh-token").await
    }

    async fn start_with(refresh_token: &str) -> Self {
        let fake = Arc::new(Fake::default());
        fake.history_id.store(100, Ordering::SeqCst);
        fake.modify_status.store(200, Ordering::SeqCst);
        {
            let mut threads = fake.threads.lock().unwrap();
            for t in [
                gthread(
                    "t1",
                    &["INBOX", "UNREAD"],
                    T1_DATE,
                    "Alice Smith <alice@example.com>",
                    "Quarterly report",
                    "numbers attached",
                ),
                gthread(
                    "t2",
                    &["INBOX"],
                    T2_DATE,
                    "Bob Jones <bob@example.com>",
                    "Lunch tomorrow",
                    "pizza or sushi",
                ),
                gthread(
                    "t3",
                    &["INBOX", "UNREAD"],
                    T3_DATE,
                    "Alice Smith <alice@example.com>",
                    "Invoice 42",
                    "please pay",
                ),
            ] {
                threads.insert(t["id"].as_str().unwrap().to_string(), t);
            }
        }
        let relay = MockServer::start().await;
        let gmail = MockServer::start().await;
        mount_relay(&relay).await;
        mount_oauth(&gmail).await;
        mount_gmail(&gmail, &fake).await;
        mount_history(&gmail, &fake).await;

        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(MemorySecretStore::default());
        let sink = Arc::new(Sink::default());
        let engine = Engine::open(EngineConfig {
            db: Db::open(&dir.path().join("bolty.sqlite3")).unwrap(),
            relay_url: Some(Url::parse(&relay.uri()).unwrap()),
            google: OAuthClient {
                client_id: "desktop-client".into(),
                client_secret: Some("desktop-secret".into()),
                endpoints: AuthEndpoints {
                    authorize: format!("{}/auth", gmail.uri()),
                    token: format!("{}/token", gmail.uri()),
                    userinfo: format!("{}/userinfo", gmail.uri()),
                },
            },
            authorizer: None,
            secrets: secrets.clone(),
            events: sink.clone(),
            backfill_target: 0,
            gmail_endpoints: Some(Endpoints {
                api_base: format!("{}{GMAIL_BASE}", gmail.uri()),
                batch_url: format!("{}/batch", gmail.uri()),
                userinfo_url: format!("{}/userinfo", gmail.uri()),
            }),
        })
        .unwrap();

        engine
            .db()
            .write(|tx| {
                meta::upsert_account(
                    tx,
                    &Account {
                        id: ACCOUNT.into(),
                        email: "me@example.com".into(),
                        display_name: "Me".into(),
                        avatar_url: None,
                        scopes: vec![],
                        last_active_at: 0,
                        connected_at: 0,
                    },
                )
            })
            .await
            .unwrap();
        let credential = StoredCredential {
            refresh_token: Some(refresh_token.into()),
        };
        secrets
            .set(
                &format!("google:{ACCOUNT}"),
                &serde_json::to_string(&credential).unwrap(),
            )
            .unwrap();
        engine.start().await.unwrap();
        Self {
            engine,
            relay,
            gmail,
            sink,
            fake,
            secrets,
            _dir: dir,
        }
    }

    /// Starts and waits until startup sync has stored its history cursor.
    async fn started() -> Self {
        let h = Self::start().await;
        h.wait_until("initial sync", || async {
            h.history_cursor().await.is_some() && h.inbox_ids().await.len() == 3
        })
        .await;
        h
    }

    /// Re-checks `cond` on every emitted event (and every 50 ms) until it holds.
    async fn wait_until<F, Fut>(&self, what: &str, mut cond: F)
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = bool>,
    {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if cond().await {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for: {what}");
            let _ =
                tokio::time::timeout(Duration::from_millis(50), self.sink.notify.notified()).await;
        }
    }

    async fn list(&self, mailbox: &str, query: Option<&str>) -> Vec<ThreadSummary> {
        self.engine
            .list_threads(ThreadListRequest {
                mailbox: mailbox.into(),
                query: query.map(str::to_string),
                limit: 50,
                ..Default::default()
            })
            .await
            .unwrap()
            .threads
    }

    async fn inbox_ids(&self) -> Vec<String> {
        self.list("inbox", None)
            .await
            .into_iter()
            .map(|t| t.id)
            .collect()
    }

    async fn pending_ops(&self) -> u32 {
        self.engine
            .db()
            .read(|c| meta::pending_op_count(c, ACCOUNT))
            .await
            .unwrap()
    }

    async fn op_retries(&self) -> Option<u32> {
        self.engine
            .db()
            .read(
                |c| Ok(c.query_row("SELECT MIN(retry_count) FROM pending_ops", [], |r| r.get(0))?),
            )
            .await
            .unwrap()
    }

    async fn history_cursor(&self) -> Option<String> {
        self.engine
            .db()
            .read(|c| Ok(meta::get_sync(c, ACCOUNT)?.history_id))
            .await
            .unwrap()
    }

    async fn relay_requests(&self, verb: &str, route: &str) -> Vec<Request> {
        self.relay
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|r| r.method.as_str() == verb && r.url.path() == route)
            .collect()
    }

    async fn gmail_requests(&self, suffix: &str) -> Vec<Request> {
        self.gmail
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|r| r.method.as_str() == "POST" && r.url.path().ends_with(suffix))
            .collect()
    }

    fn events(&self) -> Vec<CoreEvent> {
        self.sink.events.lock().unwrap().clone()
    }
}

fn json_body(req: &Request) -> Value {
    serde_json::from_slice(&req.body).unwrap()
}

// ---- tests ----

#[tokio::test]
async fn idle_engine_does_not_spin_the_scheduler() {
    let h = Harness::started().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = h
        .events()
        .iter()
        .filter(|e| matches!(e, CoreEvent::SyncStateChanged { .. }))
        .count();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let after = h
        .events()
        .iter()
        .filter(|e| matches!(e, CoreEvent::SyncStateChanged { .. }))
        .count();
    assert!(
        after - before < 10,
        "scheduler emitted {} sync states while idle",
        after - before
    );
}

#[tokio::test]
async fn startup_hydrates_inbox_newest_first_with_gmail_counts() {
    let h = Harness::started().await;

    assert_eq!(h.inbox_ids().await, ["t1", "t2", "t3"]);
    let threads = h.list("inbox", None).await;
    assert_eq!(threads[0].subject, "Quarterly report");
    assert!(threads[0].unread && !threads[1].unread);
    assert!(!threads[0].archived);

    h.wait_until("label counts", || async {
        let boxes = h.engine.mailboxes(vec![]).await.unwrap();
        boxes
            .iter()
            .any(|m| m.system == Some(SystemMailbox::Inbox) && m.total_count == 3)
    })
    .await;
    let boxes = h.engine.mailboxes(vec![]).await.unwrap();
    let inbox = boxes
        .iter()
        .find(|m| m.system == Some(SystemMailbox::Inbox))
        .unwrap();
    assert_eq!((inbox.unread_count, inbox.total_count), (2, 3));
    assert!(boxes.iter().any(|m| m.id == "label:Finance"));

    // Profile from userinfo lands on the account.
    h.wait_until("profile", || async {
        h.engine
            .accounts()
            .await
            .unwrap()
            .first()
            .is_some_and(|a| a.display_name == "Me Myself")
    })
    .await;
    let detail = h.engine.get_thread(ACCOUNT, "t1").await.unwrap().unwrap();
    assert_eq!(detail.messages[0].body_text, "numbers attached");
}

#[tokio::test]
async fn first_sync_fetches_unread_inbox_threads_first() {
    let h = Harness::started().await;
    let first = h.gmail_requests("/batch").await.into_iter().next().unwrap();
    let ids: Vec<String> = batch_items(&first.body)
        .into_iter()
        .map(|(_, id)| id)
        .collect();
    assert_eq!(ids, ["t1", "t3", "t2"]);
}

#[tokio::test]
async fn inbox_check_refetches_threads_gmail_changed_without_history() {
    let h = Harness::started().await;
    {
        let mut threads = h.fake.threads.lock().unwrap();
        let t2 = threads.get_mut("t2").unwrap();
        let mut reply = t2["messages"][0].clone();
        reply["id"] = json!("t2-m2");
        reply["internalDate"] = json!((T1_DATE + 60_000).to_string());
        reply["labelIds"] = json!(["INBOX", "UNREAD"]);
        t2["messages"].as_array_mut().unwrap().push(reply);
        t2["historyId"] = json!("2");
    }
    h.engine.refresh();
    h.wait_until("changed thread refetched", || async {
        h.inbox_ids().await.first().map(String::as_str) == Some("t2")
    })
    .await;
    let threads = h.list("inbox", None).await;
    assert_eq!((threads[0].message_count, threads[0].unread), (2, true));
}

#[tokio::test]
async fn relay_device_is_registered_and_gmail_watch_points_at_its_topic() {
    let h = Harness::started().await;
    h.wait_until("device registered", || async {
        !h.relay_requests("POST", "/devices").await.is_empty()
    })
    .await;
    let register = &h.relay_requests("POST", "/devices").await[0];
    assert_eq!(json_body(register)["accessToken"], "gmail-token");

    h.wait_until("watch", || async {
        !h.gmail_requests("/watch").await.is_empty()
    })
    .await;
    assert_eq!(
        json_body(&h.gmail_requests("/watch").await[0])["topicName"],
        TOPIC
    );
    h.wait_until("device kept alive", || async {
        !h.relay_requests("PUT", "/devices/current").await.is_empty()
    })
    .await;
    let update = &h.relay_requests("PUT", "/devices/current").await[0];
    assert_eq!(
        update.headers.get("authorization").unwrap(),
        "Bearer dev.secret"
    );
    h.wait_until("events stream", || async {
        !h.relay_requests("GET", "/events").await.is_empty()
    })
    .await;
    assert_eq!(h.history_cursor().await.as_deref(), Some("100"));
}

#[tokio::test]
async fn gmail_history_is_applied_on_relay_check() {
    let h = Harness::started().await;

    let now = chrono::Utc::now().timestamp_millis();
    {
        let mut threads = h.fake.threads.lock().unwrap();
        threads.remove("t1");
        threads.insert(
            "t9".into(),
            gthread(
                "t9",
                &["INBOX", "UNREAD"],
                now,
                "Carol <carol@example.com>",
                "Fresh mail",
                "just arrived",
            ),
        );
    }
    h.fake.history.lock().unwrap().push(json!({
        "id": "101",
        "messagesAdded": [{"message": {"id": "t9-m1", "threadId": "t9", "labelIds": ["INBOX", "UNREAD"]}}],
        "messagesDeleted": [{"message": {"id": "t1-m1", "threadId": "t1"}}],
    }));
    h.fake.history_id.store(101, Ordering::SeqCst);

    h.wait_until("t9 in, t1 out", || async {
        h.inbox_ids().await == ["t9", "t2", "t3"]
    })
    .await;
    h.wait_until("cursor advanced", || async {
        h.history_cursor().await.as_deref() == Some("101")
    })
    .await;
    let t1 = h
        .engine
        .db()
        .read(|c| bolty_core::store::threads::get_summary(c, ACCOUNT, "t1"))
        .await
        .unwrap();
    assert!(t1.is_none(), "deleted thread must be gone locally");
    h.wait_until("new mail event", || async {
        h.events()
            .iter()
            .any(|e| matches!(e, CoreEvent::NewMail { thread_id, .. } if thread_id == "t9"))
    })
    .await;
}

#[tokio::test]
async fn expired_history_cursor_resyncs_from_the_inbox() {
    let h = Harness::started().await;
    h.fake.history_expired.store(true, Ordering::SeqCst);
    h.fake.history_id.store(500, Ordering::SeqCst);
    h.fake.threads.lock().unwrap().remove("t2");
    h.engine.refresh();
    h.wait_until("cursor reset from profile", || async {
        h.history_cursor().await.as_deref() == Some("500")
    })
    .await;
    h.wait_until("stale thread dropped", || async {
        h.inbox_ids().await == ["t1", "t3"]
    })
    .await;
}

#[tokio::test]
async fn revoked_google_grant_reports_auth_expired() {
    let h = Harness::start_with("revoked").await;
    h.wait_until("auth expired", || async {
        h.events()
            .iter()
            .any(|e| matches!(e, CoreEvent::AuthExpired { account_id } if account_id == ACCOUNT))
    })
    .await;
    let accounts = h.engine.accounts().await.unwrap();
    assert!(
        accounts
            .iter()
            .find(|a| a.id == ACCOUNT)
            .unwrap()
            .needs_sign_in
    );
    assert!(h.engine.sync_states().is_empty());
}

#[tokio::test]
async fn account_without_credential_needs_sign_in_after_restart() {
    let h = Harness::started().await;
    assert!(!h.engine.accounts().await.unwrap()[0].needs_sign_in);
    h.secrets.delete(&format!("google:{ACCOUNT}")).unwrap();
    h.engine.start().await.unwrap();
    h.wait_until("flagged", || async {
        h.engine.accounts().await.unwrap()[0].needs_sign_in
    })
    .await;
}

#[tokio::test]
async fn archive_is_optimistic_and_calls_gmail_modify() {
    let h = Harness::started().await;

    h.engine
        .perform(ACCOUNT, vec!["t1".into()], ThreadAction::Archive)
        .await
        .unwrap();
    // Local state flips before Gmail is involved.
    assert_eq!(h.inbox_ids().await, ["t2", "t3"]);
    let archived = h.list("archive", None).await;
    assert_eq!(
        archived.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        ["t1"]
    );

    h.wait_until("modify call", || async {
        !h.gmail_requests("/threads/t1/modify").await.is_empty()
    })
    .await;
    let body = json_body(&h.gmail_requests("/threads/t1/modify").await[0]);
    assert_eq!(body["removeLabelIds"], json!(["INBOX"]));
    assert_eq!(body["addLabelIds"], json!([]));

    h.wait_until("mutation settled", || async { h.pending_ops().await == 0 })
        .await;
    assert_eq!(h.inbox_ids().await, ["t2", "t3"]);
}

#[tokio::test]
async fn create_label_stores_the_gmail_label_and_reuses_one_with_that_name() {
    let h = Harness::started().await;
    Mock::given(method("POST"))
        .and(path(format!("{GMAIL_BASE}/labels")))
        .respond_with(|req: &Request| {
            let name = json_body(req)["name"].as_str().unwrap().to_string();
            ResponseTemplate::new(200)
                .set_body_json(json!({"id": "Label_9", "name": name, "type": "user"}))
        })
        .mount(&h.gmail)
        .await;

    let label = h.engine.create_label(ACCOUNT, "  Receipts ").await.unwrap();
    assert_eq!(
        (label.id.as_str(), label.name.as_str()),
        ("Label_9", "Receipts")
    );
    let body = json_body(&h.gmail_requests("/labels").await[0]);
    assert_eq!(body["name"], "Receipts");
    assert!(
        h.engine
            .labels(ACCOUNT)
            .await
            .unwrap()
            .iter()
            .any(|l| l.id == "Label_9")
    );
    assert!(
        h.events()
            .iter()
            .any(|e| matches!(e, CoreEvent::MailboxesChanged))
    );

    // Existing names, in any case, come back without another Gmail call.
    let finance = h.engine.create_label(ACCOUNT, "finance").await.unwrap();
    assert_eq!(finance.id, "Label_1");
    assert_eq!(h.gmail_requests("/labels").await.len(), 1);

    h.engine
        .perform(
            ACCOUNT,
            vec!["t1".into()],
            ThreadAction::AddLabels {
                label_ids: vec![label.id.clone()],
            },
        )
        .await
        .unwrap();
    let t1 = h
        .list("inbox", None)
        .await
        .into_iter()
        .find(|t| t.id == "t1")
        .unwrap();
    assert!(t1.label_ids.contains(&"Label_9".to_string()));
    assert!(h.engine.create_label(ACCOUNT, "   ").await.is_err());
}

#[tokio::test]
async fn create_label_conflict_returns_the_label_gmail_already_has() {
    let h = Harness::started().await;
    Mock::given(method("POST"))
        .and(path(format!("{GMAIL_BASE}/labels")))
        .respond_with(ResponseTemplate::new(409).set_body_json(
            json!({"error": {"code": 409, "message": "Label name exists or conflicts"}}),
        ))
        .mount(&h.gmail)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{GMAIL_BASE}/labels")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "labels": [{"id": "Label_7", "name": "Travel", "type": "user"}],
        })))
        .with_priority(1)
        .mount(&h.gmail)
        .await;

    let label = h.engine.create_label(ACCOUNT, "Travel").await.unwrap();
    assert_eq!(label.id, "Label_7");
}

#[tokio::test]
async fn archive_with_transient_gmail_failure_is_queued_and_stays_archived() {
    let h = Harness::started().await;
    h.fake.modify_status.store(503, Ordering::SeqCst);

    h.engine
        .perform(ACCOUNT, vec!["t1".into()], ThreadAction::Archive)
        .await
        .unwrap();
    assert_eq!(h.inbox_ids().await, ["t2", "t3"]);

    h.wait_until("attempt recorded", || async {
        h.op_retries().await == Some(1)
    })
    .await;
    assert!(!h.gmail_requests("/threads/t1/modify").await.is_empty());

    let detail = h.engine.get_thread(ACCOUNT, "t1").await.unwrap().unwrap();
    assert!(
        detail.thread.archived,
        "local archive must survive a queued retry"
    );
    assert_eq!(h.inbox_ids().await, ["t2", "t3"]);
    let state = h
        .engine
        .sync_states()
        .into_iter()
        .find(|s| s.account_id == ACCOUNT)
        .unwrap();
    assert_eq!(state.pending_operations, 1);
}

#[tokio::test]
async fn permanent_gmail_error_rolls_back_the_action() {
    let h = Harness::started().await;
    h.fake.modify_status.store(400, Ordering::SeqCst);

    h.engine
        .perform(ACCOUNT, vec!["t1".into()], ThreadAction::Archive)
        .await
        .unwrap();

    h.wait_until("rolled back into inbox", || async {
        !h.gmail_requests("/threads/t1/modify").await.is_empty()
            && h.inbox_ids().await == ["t1", "t2", "t3"]
    })
    .await;
    assert_eq!(h.pending_ops().await, 0);
    let detail = h.engine.get_thread(ACCOUNT, "t1").await.unwrap().unwrap();
    assert!(!detail.thread.archived);
}

#[tokio::test]
async fn reply_is_sent_threaded_and_draft_removed() {
    let h = Harness::started().await;

    let mut draft = h
        .engine
        .compose(ACCOUNT, ComposeMode::Reply, Some("t1".into()))
        .await
        .unwrap();
    assert_eq!(draft.thread_id.as_deref(), Some("t1"));
    assert_eq!(draft.subject, "Re: Quarterly report");
    assert_eq!(draft.to, ["Alice Smith <alice@example.com>"]);
    draft.body_text = "Thanks, looks good.".into();
    draft.body_html = "<p>Thanks, looks good.</p>".into();
    let attachment = h
        .engine
        .add_attachment(
            "notes.txt".into(),
            "text/plain".into(),
            b"attached notes".to_vec(),
        )
        .await
        .unwrap();
    assert_eq!(attachment.size, 14);
    draft.attachments.push(attachment);

    let draft = h.engine.send_draft(draft, 0).await.unwrap();
    assert_eq!(draft.thread_id.as_deref(), Some("t1"));

    h.wait_until("send request", || async { !sent(&h).is_empty() })
        .await;
    let mail = sent(&h);
    assert_eq!(mail.len(), 1);
    assert_eq!(mail[0]["message"]["threadId"], "t1");
    let raw = draft_raw(&mail[0]);
    assert!(raw.contains("In-Reply-To: <t1@mail.example.com>"), "{raw}");
    assert!(raw.contains("alice@example.com"), "{raw}");
    assert!(raw.contains("Subject: Re: Quarterly report"), "{raw}");
    assert!(
        raw.contains(
            "filename=\"notes.txt\"\r\nContent-Transfer-Encoding: 7bit\r\n\r\nattached notes"
        ),
        "{raw}"
    );

    h.wait_until("draft deleted", || async {
        h.engine
            .db()
            .read(|c| meta::list_drafts(c, &[ACCOUNT.to_string()]))
            .await
            .unwrap()
            .is_empty()
    })
    .await;
}

#[tokio::test]
async fn reminder_becomes_a_follow_up_on_the_sent_thread() {
    let h = Harness::started().await;
    let mut draft = h
        .engine
        .compose(ACCOUNT, ComposeMode::Reply, Some("t1".into()))
        .await
        .unwrap();
    let remind_at = i64::MAX / 2;
    draft.remind_at = Some(remind_at);
    h.engine.send_draft(draft, 0).await.unwrap();

    h.wait_until("draft deleted", || async {
        h.engine
            .db()
            .read(|c| meta::list_drafts(c, &[ACCOUNT.to_string()]))
            .await
            .unwrap()
            .is_empty()
    })
    .await;
    let follow_ups = h.engine.db().read(meta::follow_ups).await.unwrap();
    assert_eq!(follow_ups.len(), 1);
    assert_eq!(follow_ups[0].thread_id, "t1");
    assert_eq!(follow_ups[0].wake_at, remind_at);
}

#[tokio::test]
async fn a_recipient_that_is_not_an_address_is_refused() {
    let h = Harness::started().await;
    for to in ["org", "ann@gmail", "a b@example.org"] {
        let mut draft = h
            .engine
            .compose(ACCOUNT, ComposeMode::New, None)
            .await
            .unwrap();
        draft.to = vec![format!("Bob <bob@example.org>, {to}")];
        let error = h.engine.send_draft(draft, 0).await.unwrap_err();
        assert!(error.to_string().contains(to), "{error}");
    }
}

#[tokio::test]
async fn reminder_before_the_send_is_refused() {
    let h = Harness::started().await;
    let mut draft = h
        .engine
        .compose(ACCOUNT, ComposeMode::Reply, Some("t1".into()))
        .await
        .unwrap();
    draft.remind_at = Some(1);
    assert!(h.engine.send_draft(draft, 60_000).await.is_err());
}

#[tokio::test]
async fn closing_keeps_written_drafts_and_drops_empty_ones() {
    let h = Harness::started().await;
    let empty = h
        .engine
        .compose(ACCOUNT, ComposeMode::New, None)
        .await
        .unwrap();
    assert!(h.engine.close_draft(empty, true).await.unwrap().is_none());
    assert!(h.engine.drafts(vec![]).await.unwrap().is_empty());

    let mut written = h
        .engine
        .compose(ACCOUNT, ComposeMode::New, None)
        .await
        .unwrap();
    written.to = vec!["bob@example.com".into()];
    assert!(h.engine.close_draft(written, true).await.unwrap().is_some());
    // Listed once Gmail holds it, which closing pushes without waiting for more typing.
    h.wait_until("listed after reaching Gmail", || async {
        h.engine.loose_drafts(vec![]).await.unwrap().len() == 1
    })
    .await;

    // A reply arrives addressed; only what's typed makes it worth keeping.
    let reply = h
        .engine
        .compose(ACCOUNT, ComposeMode::Reply, Some("t1".into()))
        .await
        .unwrap();
    assert!(h.engine.close_draft(reply, true).await.unwrap().is_none());
}

#[tokio::test]
async fn a_draft_of_new_mail_is_an_inbox_row_and_trash_discards_it() {
    let h = Harness::started().await;
    let mut draft = h
        .engine
        .compose(ACCOUNT, ComposeMode::New, None)
        .await
        .unwrap();
    draft.to = vec!["Bob Jones <bob@example.com>".into()];
    draft.subject = "Plans".into();
    let draft = h.engine.close_draft(draft, true).await.unwrap().unwrap();
    // Gmail holds it a moment before the local draft is linked to it.
    h.wait_until("listed once on Gmail", || async {
        h.list("inbox", None).await.len() == 4
    })
    .await;

    let rows = h.list("inbox", None).await;
    // Edited just now, so it leads the threads.
    let row = &rows[0];
    assert_eq!(row.draft_id.as_deref(), Some(draft.id.as_str()));
    assert_eq!(
        (row.subject.as_str(), row.draft_to.as_deref()),
        ("Plans", Some("Bob Jones"))
    );
    assert_eq!(rows.len(), 4);
    assert!(
        h.list("archive", None)
            .await
            .iter()
            .all(|t| t.draft_id.is_none())
    );

    h.engine
        .perform(ACCOUNT, vec![draft.id.clone()], ThreadAction::Trash)
        .await
        .unwrap();
    assert!(h.engine.draft(draft.id.clone()).await.unwrap().is_none());
    assert_eq!(h.list("inbox", None).await.len(), 3);

    // Undo brings it back.
    h.engine
        .perform(ACCOUNT, vec![draft.id.clone()], ThreadAction::Restore)
        .await
        .unwrap();
    assert_eq!(
        h.engine.draft(draft.id).await.unwrap().unwrap().subject,
        "Plans"
    );
    h.wait_until("back on Gmail and listed", || async {
        h.list("inbox", None).await.len() == 4
    })
    .await;
}

#[tokio::test]
async fn an_unsent_reply_marks_its_thread_and_reopens() {
    let h = Harness::started().await;
    let mut reply = h
        .engine
        .compose(ACCOUNT, ComposeMode::Reply, Some("t1".into()))
        .await
        .unwrap();
    reply.body_text = "Sounds good".into();
    let saved = h.engine.close_draft(reply, true).await.unwrap().unwrap();
    // Gmail holds it a moment before the local draft is linked to it.
    h.wait_until("marked once on Gmail", || async {
        h.list("inbox", None)
            .await
            .iter()
            .any(|t| t.id == "t1" && t.draft)
    })
    .await;

    let row = h
        .list("inbox", None)
        .await
        .into_iter()
        .find(|t| t.id == "t1")
        .unwrap();
    assert_eq!(row.draft_to.as_deref(), Some("Alice Smith"));
    assert!(h.engine.loose_drafts(vec![]).await.unwrap().is_empty());

    let again = h
        .engine
        .compose(ACCOUNT, ComposeMode::Reply, Some("t1".into()))
        .await
        .unwrap();
    assert_eq!(again.id, saved.id);
    assert_eq!(again.body_text, "Sounds good");
}

/// A Gmail draft sent from another client: gone from Drafts, its id now reaching the sent mail.
fn send_elsewhere(h: &Harness, id: &str) {
    let mut d = h.fake.drafts.lock().unwrap().remove(id).unwrap();
    d["message"]["labelIds"] = json!(["SENT"]);
    h.fake.sent_drafts.lock().unwrap().insert(id.into(), d);
}

fn sent(h: &Harness) -> Vec<Value> {
    h.fake.sent.lock().unwrap().clone()
}

fn gmail_drafts(h: &Harness) -> Vec<Value> {
    h.fake.drafts.lock().unwrap().values().cloned().collect()
}

#[tokio::test]
async fn a_written_draft_goes_to_gmail_and_discarding_it_deletes_it_there() {
    let h = Harness::started().await;
    let mut draft = h
        .engine
        .compose(ACCOUNT, ComposeMode::New, None)
        .await
        .unwrap();
    draft.to = vec!["bob@example.com".into()];
    draft.body_text = "First go".into();
    let draft = h.engine.close_draft(draft, true).await.unwrap().unwrap();
    h.wait_until("draft created in Gmail", || async {
        gmail_drafts(&h)
            .iter()
            .any(|d| draft_raw(d).contains("First go"))
    })
    .await;

    let mut edited = draft.clone();
    edited.body_text = "Second go".into();
    h.engine.save_draft(edited).await.unwrap();
    h.wait_until("same Gmail draft updated", || async {
        let drafts = gmail_drafts(&h);
        drafts.len() == 1 && draft_raw(&drafts[0]).contains("Second go")
    })
    .await;
    let local = h.engine.drafts(vec![]).await.unwrap().remove(0);
    assert_eq!(local.gmail.unwrap().draft_id, "r0");

    h.engine.delete_draft(&local.id).await.unwrap();
    h.wait_until("Gmail draft deleted", || async {
        gmail_drafts(&h).is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_draft_shows_only_once_gmail_holds_it_even_with_a_bad_recipient() {
    let h = Harness::started().await;
    let mut draft = h
        .engine
        .compose(ACCOUNT, ComposeMode::New, None)
        .await
        .unwrap();
    // Gmail refuses a To header holding "abti"; the Gmail copy leaves it out instead.
    draft.to = vec!["abti".into()];
    draft.body_text = "this is a test email".into();
    let saved = h.engine.save_draft(draft).await.unwrap();
    assert!(h.engine.loose_drafts(vec![]).await.unwrap().is_empty());

    h.wait_until("listed after reaching Gmail", || async {
        h.engine.loose_drafts(vec![]).await.unwrap().len() == 1
    })
    .await;
    let raw = draft_raw(&gmail_drafts(&h)[0]);
    assert!(
        raw.contains("this is a test email") && !raw.contains("abti"),
        "{raw}"
    );
    assert_eq!(
        h.engine.draft(saved.id).await.unwrap().unwrap().to,
        vec!["abti".to_string()]
    );
}

#[tokio::test]
async fn a_draft_from_another_client_arrives_on_its_thread_and_leaves_with_it() {
    let h = Harness::started().await;
    h.fake.drafts.lock().unwrap().insert(
        "g1".into(),
        gdraft("g1", "gm1", "t1", "Written on my phone"),
    );
    h.engine.refresh();
    h.wait_until("pulled", || async {
        h.engine
            .thread_draft(ACCOUNT.into(), "t1".into())
            .await
            .unwrap()
            .is_some_and(|d| d.body_text == "Written on my phone")
    })
    .await;
    let row = h
        .list("inbox", None)
        .await
        .into_iter()
        .find(|t| t.id == "t1")
        .unwrap();
    assert_eq!(row.draft_to.as_deref(), Some("Alice Smith"));
    // Already in Gmail, so nothing goes back up.
    tokio::time::sleep(Duration::from_millis(3_500)).await;
    assert!(h.gmail_requests("/drafts").await.is_empty());

    send_elsewhere(&h, "g1");
    h.engine.refresh();
    h.wait_until("dropped once sent elsewhere", || async {
        h.engine
            .thread_draft(ACCOUNT.into(), "t1".into())
            .await
            .unwrap()
            .is_none()
    })
    .await;
    // Runs whatever the pull queued for Gmail.
    h.engine.refresh();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert!(
        h.fake.sent_drafts.lock().unwrap().contains_key("g1"),
        "the sent mail must survive"
    );
}

async fn pulled_reply(h: &Harness) -> Draft {
    h.engine.refresh();
    h.wait_until("pulled", || async {
        h.engine
            .thread_draft(ACCOUNT.into(), "t1".into())
            .await
            .unwrap()
            .is_some()
    })
    .await;
    h.engine
        .thread_draft(ACCOUNT.into(), "t1".into())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn closing_an_untouched_composer_keeps_an_edit_made_elsewhere() {
    let h = Harness::started().await;
    h.fake
        .drafts
        .lock()
        .unwrap()
        .insert("g1".into(), gdraft("g1", "gm1", "t1", "First"));
    let open = pulled_reply(&h).await;

    h.fake
        .drafts
        .lock()
        .unwrap()
        .insert("g1".into(), gdraft("g1", "gm2", "t1", "Second"));
    h.engine.refresh();
    h.wait_until("edit pulled", || async {
        h.engine
            .thread_draft(ACCOUNT.into(), "t1".into())
            .await
            .unwrap()
            .is_some_and(|d| d.body_text == "Second")
    })
    .await;

    let kept = h.engine.close_draft(open, false).await.unwrap().unwrap();
    assert_eq!(kept.body_text, "Second");
}

#[tokio::test]
async fn a_discarded_draft_stays_gone_while_gmail_is_unreachable() {
    let h = Harness::started().await;
    h.fake
        .drafts
        .lock()
        .unwrap()
        .insert("g1".into(), gdraft("g1", "gm1", "t1", "Bye"));
    let draft = pulled_reply(&h).await;
    h.fake.draft_delete_fails.store(true, Ordering::SeqCst);
    h.engine.delete_draft(&draft.id).await.unwrap();

    h.engine.refresh();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert!(h.engine.drafts(vec![]).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_scheduled_draft_sent_elsewhere_is_not_sent_again() {
    let h = Harness::started().await;
    h.fake
        .drafts
        .lock()
        .unwrap()
        .insert("g1".into(), gdraft("g1", "gm1", "t1", "Later"));
    let draft = pulled_reply(&h).await;
    h.engine.send_draft(draft, 60 * 60 * 1000).await.unwrap();
    h.wait_until("schedule pushed", || async {
        h.engine
            .drafts(vec![])
            .await
            .unwrap()
            .iter()
            .all(|d| d.gmail.as_ref().is_some_and(|g| g.version == d.updated_at))
    })
    .await;

    send_elsewhere(&h, "g1");
    h.engine.refresh();
    h.wait_until("dropped", || async {
        h.engine.drafts(vec![]).await.unwrap().is_empty()
    })
    .await;
    // Runs whatever the pull queued for Gmail.
    h.engine.refresh();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert!(
        h.fake.sent_drafts.lock().unwrap().contains_key("g1"),
        "the sent mail must survive"
    );
}

/// A pulled reply saved here again, then sent from another client as `body` before the save
/// reaches Gmail.
async fn sent_elsewhere_with_a_save_waiting(h: &Harness, local: &str, body: &str) {
    h.fake
        .drafts
        .lock()
        .unwrap()
        .insert("g1".into(), gdraft("g1", "gm1", "t1", "On it"));
    let mut draft = pulled_reply(h).await;
    draft.body_text = local.into();
    draft.body_html = format!("<p>{local}</p>");
    h.engine.save_draft(draft).await.unwrap();

    send_elsewhere(h, "g1");
    let raw = format!(
        "Subject: Re: Quarterly report\r\nTo: Alice Smith <alice@example.com>\r\nContent-Type: text/plain\r\n\r\n{body}"
    );
    let mut threads = h.fake.threads.lock().unwrap();
    let messages = threads.get_mut("t1").unwrap()["messages"].as_array_mut();
    messages.unwrap().push(sent_message("gm1", "t1", &raw));
}

#[tokio::test]
async fn a_late_save_does_not_bring_back_a_draft_sent_elsewhere() {
    // Found out by the push, or by a sync that comes first.
    for refresh in [false, true] {
        let h = Harness::started().await;
        sent_elsewhere_with_a_save_waiting(&h, "On it", "On it").await;
        if refresh {
            h.engine.refresh();
        }
        h.wait_until("dropped", || async {
            h.engine.drafts(vec![]).await.unwrap().is_empty()
        })
        .await;
        tokio::time::sleep(Duration::from_millis(3_500)).await;
        assert!(gmail_drafts(&h).is_empty(), "{:?}", gmail_drafts(&h));
        assert!(h.engine.drafts(vec![]).await.unwrap().is_empty());
        assert!(h.fake.sent_drafts.lock().unwrap().contains_key("g1"));
    }
}

#[tokio::test]
async fn text_missing_from_the_mail_sent_elsewhere_is_kept_as_a_new_draft() {
    let h = Harness::started().await;
    sent_elsewhere_with_a_save_waiting(&h, "Actually, wait", "On it").await;
    h.wait_until("kept as a new draft", || async {
        gmail_drafts(&h).len() == 1
    })
    .await;
    let kept = gmail_drafts(&h).remove(0);
    assert_ne!(kept["id"], "g1");
    assert!(draft_raw(&kept).contains("Actually, wait"));
}

#[tokio::test]
async fn a_draft_sent_while_drafts_are_listed_is_not_pulled() {
    let h = Harness::started().await;
    let mut d = gdraft("g1", "gm1", "t1", "Gone");
    d["message"]["labelIds"] = json!(["SENT"]);
    h.fake.drafts.lock().unwrap().insert("g1".into(), d);
    h.engine.refresh();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert!(h.engine.drafts(vec![]).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_synced_draft_is_sent_as_its_gmail_draft_and_the_sent_mail_stays() {
    let h = Harness::started().await;
    let mut draft = h
        .engine
        .compose(ACCOUNT, ComposeMode::New, None)
        .await
        .unwrap();
    draft.to = vec!["bob@example.com".into()];
    draft.body_text = "Ship it".into();
    let draft = h.engine.close_draft(draft, true).await.unwrap().unwrap();
    h.wait_until("synced", || async { gmail_drafts(&h).len() == 1 })
        .await;

    h.engine.send_draft(draft.clone(), 0).await.unwrap();
    h.wait_until("sent and gone from Gmail drafts", || async {
        !h.gmail_requests("/drafts/send").await.is_empty() && gmail_drafts(&h).is_empty()
    })
    .await;
    h.wait_until("local draft removed", || async {
        h.engine.draft(draft.id.clone()).await.unwrap().is_none()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(3_500)).await;
    assert_eq!(sent(&h).len(), 1);
}

#[tokio::test]
async fn search_filters_hydrated_threads() {
    let h = Harness::started().await;

    let ids = |threads: Vec<ThreadSummary>| threads.into_iter().map(|t| t.id).collect::<Vec<_>>();
    assert_eq!(ids(h.list("inbox", Some("from:alice")).await), ["t1", "t3"]);
    assert_eq!(ids(h.list("inbox", Some("from:bob")).await), ["t2"]);
    assert_eq!(ids(h.list("all", Some("from:alice invoice")).await), ["t3"]);
    assert_eq!(
        ids(h.list("inbox", Some("from:nobody")).await),
        Vec::<String>::new()
    );
    assert_eq!(ids(h.list("inbox", Some("sushi")).await), ["t2"]);
}

fn draft_for(status: DraftStatus) -> Draft {
    Draft {
        id: "d1".into(),
        account_id: ACCOUNT.into(),
        thread_id: None,
        to: vec!["bob@example.com".into()],
        cc: vec![],
        bcc: vec![],
        subject: "Hi".into(),
        body_html: "<p>Hi</p>".into(),
        body_text: "Hi".into(),
        quoted_html: None,
        quoted_text: None,
        in_reply_to: None,
        references: None,
        attachments: vec![],
        status,
        last_error: None,
        scheduled_at: None,
        remind_at: None,
        gmail: None,
        created_at: 0,
        updated_at: 0,
    }
}

async fn draft_status(h: &Harness) -> Option<DraftStatus> {
    h.engine
        .drafts(vec![])
        .await
        .unwrap()
        .first()
        .map(|d| d.status)
}

#[tokio::test]
async fn send_preparation_failure_marks_the_draft_failed() {
    let h = Harness::started().await;
    let mut draft = draft_for(DraftStatus::Local);
    draft.attachments.push(DraftAttachment {
        filename: "gone.txt".into(),
        mime_type: "text/plain".into(),
        size: 1,
        blob_id: Some("missing".into()),
        source: None,
    });
    h.engine.send_draft(draft, 0).await.unwrap();

    // The status lands before the event goes out.
    h.wait_until("send failure", || async {
        draft_status(&h).await == Some(DraftStatus::Error)
            && h.events()
                .iter()
                .any(|e| matches!(e, CoreEvent::SendFailed { draft_id, .. } if draft_id == "d1"))
    })
    .await;
    assert!(sent(&h).is_empty());
}

async fn stored_draft(h: &Harness, id: &str) -> Option<Draft> {
    h.engine.draft(id.to_string()).await.unwrap()
}

fn fail_sends(h: &Harness, fault: Option<SendFault>) {
    *h.fake.send_fault.lock().unwrap() = fault;
}

/// Waiting for its first retry, as after a send that got no clear answer.
async fn wait_held(h: &Harness, id: &str) -> Draft {
    h.wait_until("held for a retry", || async {
        stored_draft(h, id)
            .await
            .is_some_and(|d| d.status == DraftStatus::Scheduled && d.last_error.is_some())
    })
    .await;
    stored_draft(h, id).await.unwrap()
}

#[tokio::test]
async fn a_send_whose_answer_was_lost_goes_out_once() {
    let h = Harness::started().await;
    fail_sends(&h, Some(SendFault::AnswerLost));
    let mut draft = draft_for(DraftStatus::Local);
    draft.remind_at = Some(i64::MAX / 2);
    h.engine.send_draft(draft, 0).await.unwrap();
    let held = wait_held(&h, "d1").await;
    assert!(held.gmail.unwrap().attempt.is_some());

    // Back to normal: a blind resend would now go out a second time.
    fail_sends(&h, None);
    h.engine.refresh();
    h.wait_until("found in Sent", || async {
        stored_draft(&h, "d1").await.is_none()
    })
    .await;
    assert_eq!(sent(&h).len(), 1);
    let follow_ups = h.engine.db().read(meta::follow_ups).await.unwrap();
    assert_eq!(follow_ups[0].thread_id, sent(&h)[0]["message"]["threadId"]);
}

async fn views(h: &Harness, thread: &str) -> Vec<bolty_model::MessageViews> {
    let detail = h.engine.get_thread(ACCOUNT, thread).await;
    detail.ok().flatten().map(|d| d.views).unwrap_or_default()
}

#[tokio::test]
async fn views_of_tracked_mail_reach_its_thread() {
    let h = Harness::started().await;
    // Mail sent before the relay knows this device goes out untracked.
    h.wait_until("device kept alive", || async {
        !h.relay_requests("PUT", "/devices/current").await.is_empty()
    })
    .await;
    let hash = Arc::new(Mutex::new(None::<String>));
    Mock::given(method("POST"))
        .and(path("/pixels"))
        .respond_with({
            let hash = hash.clone();
            move |req: &Request| {
                *hash.lock().unwrap() = json_body(req)["tokenHash"].as_str().map(str::to_string);
                ResponseTemplate::new(204)
            }
        })
        .mount(&h.relay)
        .await;
    let viewed = Arc::new(AtomicBool::new(false));
    Mock::given(method("GET"))
        .and(path("/opens"))
        .respond_with({
            let (hash, viewed) = (hash.clone(), viewed.clone());
            move |req: &Request| {
                let new = viewed.load(Ordering::SeqCst) && query_values(req, "after") == ["0"];
                let opens: Vec<Value> = [1_700_000_000, 1_700_000_100]
                    .iter()
                    .filter(|_| new)
                    .map(|at| json!({"tokenHash": *hash.lock().unwrap(), "at": at}))
                    .collect();
                let cursor = if viewed.load(Ordering::SeqCst) { 2 } else { 0 };
                ResponseTemplate::new(200).set_body_json(json!({"opens": opens, "cursor": cursor}))
            }
        })
        .mount(&h.relay)
        .await;
    let settings = Settings {
        track_opens: true,
        ..Settings::default()
    };
    h.engine.set_settings(settings).await.unwrap();
    h.engine
        .send_draft(draft_for(DraftStatus::Local), 0)
        .await
        .unwrap();
    h.wait_until("sent", || async { sent(&h).len() == 1 }).await;
    let mail = sent(&h);
    assert_eq!(draft_raw(&mail[0]).matches("/o/bolty/").count(), 1);
    let thread = mail[0]["message"]["threadId"].as_str().unwrap().to_string();
    h.wait_until("tracked, not viewed", || async {
        views(&h, &thread)
            .await
            .first()
            .is_some_and(|v| v.count == 0)
    })
    .await;

    viewed.store(true, Ordering::SeqCst);
    h.engine.refresh();
    h.wait_until("viewed twice", || async {
        views(&h, &thread)
            .await
            .first()
            .is_some_and(|v| v.count == 2)
    })
    .await;
    let views = views(&h, &thread).await;
    assert_eq!(views[0].first_at, Some(1_700_000_000_000));
    assert_eq!(views[0].last_at, Some(1_700_000_100_000));
    assert_eq!(views[0].times, [1_700_000_100_000, 1_700_000_000_000]);
}

#[tokio::test]
async fn mail_goes_out_untracked_when_the_relay_does_not_answer() {
    let h = Harness::started().await;
    let settings = Settings {
        track_opens: true,
        ..Settings::default()
    };
    h.engine.set_settings(settings).await.unwrap();
    h.engine
        .send_draft(draft_for(DraftStatus::Local), 0)
        .await
        .unwrap();
    h.wait_until("sent", || async { sent(&h).len() == 1 }).await;
    assert!(!draft_raw(&sent(&h)[0]).contains("/o/bolty/"));
}

/// The ids of a thread's messages as the reader shows them, those still going out as "sending".
async fn shown(h: &Harness, thread: &str) -> Vec<String> {
    let detail = h.engine.get_thread(ACCOUNT, thread).await.unwrap().unwrap();
    assert_eq!(detail.messages.len(), detail.header_lines.len());
    let sending = |m: &bolty_model::Message| m.label_ids.iter().any(|l| l == "SENDING");
    detail
        .messages
        .iter()
        .map(|m| {
            if sending(m) {
                "sending".into()
            } else {
                m.id.clone()
            }
        })
        .collect()
}

#[tokio::test]
async fn a_reply_shows_in_its_thread_until_it_is_sent_or_undone() {
    let h = Harness::started().await;
    let before = shown(&h, "t1").await;
    let mut draft = h
        .engine
        .compose(ACCOUNT, ComposeMode::Reply, Some("t1".into()))
        .await
        .unwrap();
    draft.body_html = "<div>On it</div>".into();
    draft.body_text = "On it".into();
    let file = h
        .engine
        .add_attachment("a.txt".into(), "text/plain".into(), b"file".to_vec())
        .await
        .unwrap();
    draft.attachments = vec![file];
    let queued = h.engine.send_draft(draft, 10_000).await.unwrap();

    let detail = h.engine.get_thread(ACCOUNT, "t1").await.unwrap().unwrap();
    let reply = detail.messages.last().unwrap();
    assert_eq!(reply.id, queued.id);
    assert!(
        reply
            .body_html
            .starts_with("<div>On it</div><br><br><div class=\"gmail_quote")
    );
    assert_eq!(detail.header_lines.last().unwrap(), "Me to Alice");
    assert_eq!(detail.open_message_ids.last(), Some(&queued.id));
    let id = reply.attachments[0].attachment_id.clone().unwrap();
    let bytes = h.engine.attachment(ACCOUNT, &reply.id, &id).await.unwrap();
    assert_eq!(bytes, b"file");
    // Another reply still answers the mail that's there, not the one going out.
    let next = h
        .engine
        .compose(ACCOUNT, ComposeMode::Reply, Some("t1".into()))
        .await
        .unwrap();
    assert_eq!(next.to, queued.to);
    assert!(!next.quoted_text.unwrap().contains("On it"));

    let undone = h.engine.cancel_send(&queued.id).await.unwrap().unwrap();
    assert_eq!(shown(&h, "t1").await, before);

    // One scheduled for later isn't in the thread yet.
    h.engine
        .send_draft(undone.clone(), 3_600_000)
        .await
        .unwrap();
    assert_eq!(shown(&h, "t1").await, before);
    let undone = h.engine.cancel_send(&undone.id).await.unwrap().unwrap();

    // Held up, it stays; sent, Gmail's copy takes its place.
    fail_sends(&h, Some(SendFault::Unavailable));
    h.engine.send_draft(undone, 0).await.unwrap();
    wait_held(&h, &queued.id).await;
    assert_eq!(shown(&h, "t1").await.last().unwrap(), "sending");
    fail_sends(&h, None);
    h.engine.refresh();
    h.wait_until("sent", || async {
        let now = shown(&h, "t1").await;
        now.len() == before.len() + 1 && !now.contains(&"sending".to_string())
    })
    .await;
}

#[tokio::test]
async fn undoing_a_send_that_had_gone_through_says_so() {
    let h = Harness::started().await;
    fail_sends(&h, Some(SendFault::AnswerLost));
    h.engine
        .send_draft(draft_for(DraftStatus::Local), 0)
        .await
        .unwrap();
    wait_held(&h, "d1").await;
    fail_sends(&h, None);
    assert_eq!(h.engine.cancel_send("d1").await.unwrap(), None);
    h.wait_until("wrapped up", || async {
        stored_draft(&h, "d1").await.is_none()
    })
    .await;
    assert_eq!(sent(&h).len(), 1);
}

#[tokio::test]
async fn a_send_gmail_could_not_take_is_retried_by_itself() {
    let h = Harness::started().await;
    fail_sends(&h, Some(SendFault::Unavailable));
    h.engine
        .send_draft(draft_for(DraftStatus::Local), 0)
        .await
        .unwrap();
    wait_held(&h, "d1").await;
    assert!(
        !h.events()
            .iter()
            .any(|e| matches!(e, CoreEvent::SendFailed { .. })),
        "nothing for the user to do yet"
    );
    // Still theirs to take back while it waits.
    let back = h.engine.cancel_send("d1").await.unwrap().unwrap();
    assert_eq!((back.status, back.last_error), (DraftStatus::Local, None));

    fail_sends(&h, None);
    let again = stored_draft(&h, "d1").await.unwrap();
    h.engine.send_draft(again, 0).await.unwrap();
    h.wait_until("sent", || async { stored_draft(&h, "d1").await.is_none() })
        .await;
    assert_eq!(sent(&h).len(), 1);
}

#[tokio::test]
async fn a_refused_send_fails_once_and_can_be_sent_again() {
    let h = Harness::started().await;
    fail_sends(&h, Some(SendFault::Refused));
    h.engine
        .send_draft(draft_for(DraftStatus::Local), 0)
        .await
        .unwrap();
    h.wait_until("failed", || async {
        draft_status(&h).await == Some(DraftStatus::Error)
    })
    .await;
    assert_eq!(h.gmail_requests("/drafts/send").await.len(), 1);

    fail_sends(&h, None);
    let again = stored_draft(&h, "d1").await.unwrap();
    h.engine.send_draft(again, 0).await.unwrap();
    h.wait_until("sent", || async { stored_draft(&h, "d1").await.is_none() })
        .await;
    assert_eq!(sent(&h).len(), 1);
}

#[tokio::test]
async fn a_send_cut_off_by_a_quit_finishes_after_restart() {
    let h = Harness::started().await;
    // Quit before Gmail was reached, and quit right after it accepted.
    let unsent = draft_for(DraftStatus::Sending);
    fail_sends(&h, Some(SendFault::AnswerLost));
    let mut accepted = draft_for(DraftStatus::Local);
    accepted.id = "d2".into();
    accepted.body_text = "Already out".into();
    h.engine.send_draft(accepted, 0).await.unwrap();
    let mut accepted = wait_held(&h, "d2").await;
    fail_sends(&h, None);
    accepted.status = DraftStatus::Sending;
    h.engine
        .db()
        .write(move |tx| {
            meta::save_draft(tx, &accepted)?;
            meta::save_draft(tx, &unsent)
        })
        .await
        .unwrap();

    h.engine.start().await.unwrap();
    h.wait_until("both wrapped up", || async {
        stored_draft(&h, "d1").await.is_none() && stored_draft(&h, "d2").await.is_none()
    })
    .await;
    assert_eq!(sent(&h).len(), 2);
}

#[tokio::test]
async fn a_draft_deleted_elsewhere_still_sends_from_here() {
    let h = Harness::started().await;
    let mut draft = draft_for(DraftStatus::Local);
    draft.updated_at = 1;
    let draft = h.engine.close_draft(draft, true).await.unwrap().unwrap();
    h.wait_until("synced", || async { gmail_drafts(&h).len() == 1 })
        .await;
    let draft = stored_draft(&h, &draft.id).await.unwrap();
    h.fake.drafts.lock().unwrap().clear();
    h.engine.send_draft(draft, 0).await.unwrap();
    h.wait_until("sent", || async { stored_draft(&h, "d1").await.is_none() })
        .await;
    assert_eq!(sent(&h).len(), 1);
}

#[tokio::test]
async fn stored_mail_from_an_older_version_is_read_again() {
    let h = Harness::started().await;
    h.engine
        .db()
        .write(|tx| {
            tx.execute_batch(
                "UPDATE threads SET normalized = 0 WHERE id = 't1';
                 UPDATE messages SET body_text = 'CafÃ©' WHERE thread_id = 't1';",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let body = || async {
        let t = h.engine.get_thread(ACCOUNT, "t1").await.unwrap().unwrap();
        t.messages[0].body_text.clone()
    };
    assert_eq!(body().await, "CafÃ©", "shown at once, refreshed behind");
    h.wait_until("read again", || async {
        body().await == "numbers attached"
    })
    .await;
}

#[tokio::test]
async fn long_mail_from_an_older_version_is_indexed_after_starting() {
    let h = Harness::started().await;
    h.engine
        .db()
        .write(|tx| {
            tx.execute_batch(
                "DELETE FROM threads_fts;
                 INSERT INTO search_backlog SELECT rowid FROM threads;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(h.list("all", Some("sushi")).await.is_empty());
    h.engine.start().await.unwrap();
    h.wait_until("indexed", || async {
        h.list("all", Some("sushi")).await.len() == 1
    })
    .await;
}

#[tokio::test]
async fn due_snooze_is_kept_while_the_account_is_signed_out() {
    let h = Harness::started().await;
    h.secrets.delete(&format!("google:{ACCOUNT}")).unwrap();
    h.engine.start().await.unwrap();
    h.wait_until("flagged", || async {
        h.engine.accounts().await.unwrap()[0].needs_sign_in
    })
    .await;

    h.engine
        .snooze(ACCOUNT, "t1", 1, SnoozeKind::Snooze)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let due = h
        .engine
        .db()
        .read(|c| meta::due_snoozes(c, i64::MAX))
        .await
        .unwrap();
    assert_eq!(
        due.len(),
        1,
        "snooze must survive until its wake action can run"
    );
}

#[tokio::test]
async fn follow_up_on_a_trashed_thread_ends_without_bringing_it_back() {
    let h = Harness::started().await;
    h.engine
        .perform(ACCOUNT, vec!["t1".into()], ThreadAction::Trash)
        .await
        .unwrap();
    h.engine
        .snooze(ACCOUNT, "t1", 1, SnoozeKind::FollowUp)
        .await
        .unwrap();
    h.wait_until("snooze ended", || async {
        h.engine
            .db()
            .read(|c| meta::due_snoozes(c, i64::MAX))
            .await
            .unwrap()
            .is_empty()
    })
    .await;
    let thread = h
        .engine
        .db()
        .read(|c| threads::get_summary(c, ACCOUNT, "t1"))
        .await
        .unwrap()
        .unwrap();
    assert!(!thread.label_ids.iter().any(|l| l == "INBOX"));
}

#[tokio::test]
async fn newer_action_waits_for_an_older_retrying_one_on_the_same_thread() {
    let h = Harness::started().await;
    h.fake.modify_status.store(503, Ordering::SeqCst);
    h.engine
        .perform(ACCOUNT, vec!["t1".into()], ThreadAction::Archive)
        .await
        .unwrap();
    h.wait_until("attempt recorded", || async {
        h.op_retries().await == Some(1)
    })
    .await;
    let attempts = h.gmail_requests("/threads/t1/modify").await.len();

    h.fake.modify_status.store(200, Ordering::SeqCst);
    h.engine
        .perform(ACCOUNT, vec!["t1".into()], ThreadAction::MoveToInbox)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        h.gmail_requests("/threads/t1/modify").await.len(),
        attempts,
        "newer op must not overtake the queued one"
    );
    assert_eq!(h.pending_ops().await, 2);
}

#[tokio::test]
async fn exhausted_retries_roll_the_action_back() {
    let h = Harness::started().await;
    h.fake.modify_status.store(503, Ordering::SeqCst);
    h.engine
        .perform(ACCOUNT, vec!["t1".into()], ThreadAction::Archive)
        .await
        .unwrap();
    h.wait_until("attempt recorded", || async {
        h.op_retries().await == Some(1)
    })
    .await;
    assert_eq!(h.inbox_ids().await, ["t2", "t3"]);

    h.engine
        .db()
        .write(|tx| {
            Ok(tx.execute(
                "UPDATE pending_ops SET retry_count = 9, next_attempt_at = 0",
                [],
            )?)
        })
        .await
        .unwrap();
    h.engine.start().await.unwrap();
    h.wait_until("given up", || async {
        h.pending_ops().await == 0 && h.inbox_ids().await == ["t1", "t2", "t3"]
    })
    .await;
}

#[tokio::test]
async fn queued_action_pauses_while_signed_out() {
    let h = Harness::started().await;
    h.fake.modify_status.store(503, Ordering::SeqCst);
    h.engine
        .perform(ACCOUNT, vec!["t1".into()], ThreadAction::Archive)
        .await
        .unwrap();
    h.wait_until("attempt recorded", || async {
        h.op_retries().await == Some(1)
    })
    .await;
    h.engine
        .db()
        .write(|tx| {
            Ok(tx.execute(
                "UPDATE pending_ops SET retry_count = 9, next_attempt_at = 0",
                [],
            )?)
        })
        .await
        .unwrap();

    h.secrets.delete(&format!("google:{ACCOUNT}")).unwrap();
    h.engine.start().await.unwrap();
    h.wait_until("flagged", || async {
        h.engine.accounts().await.unwrap()[0].needs_sign_in
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(h.pending_ops().await, 1);
}

#[tokio::test]
async fn reaching_the_list_end_fetches_mail_older_than_the_last_row() {
    let h = Harness::started().await;
    {
        let mut threads = h.fake.threads.lock().unwrap();
        // Newer gaps would fill a newest-first fetch and never reach the list's end.
        for i in 0..3 {
            let id = format!("gap{i}");
            threads.insert(
                id.clone(),
                gthread(
                    &id,
                    &["INBOX"],
                    T1_DATE + 1000 * (i + 1),
                    "Gap <gap@example.com>",
                    "Gap",
                    "gap",
                ),
            );
        }
        threads.insert(
            "t0".into(),
            gthread(
                "t0",
                &["INBOX"],
                T3_DATE - 1000,
                "Old <old@example.com>",
                "Older",
                "from before",
            ),
        );
    }
    let page = h
        .engine
        .list_threads(ThreadListRequest {
            mailbox: "inbox".into(),
            limit: 1,
            cursor: Some(ThreadCursor {
                last_message_at: T3_DATE,
                account_id: ACCOUNT.into(),
                thread_id: "t3".into(),
            }),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(page.threads.is_empty());
    h.wait_until("older thread fetched", || async {
        h.inbox_ids().await.contains(&"t0".to_string())
    })
    .await;
}

#[tokio::test]
async fn completions_forget_a_removed_accounts_mail() {
    let h = Harness::started().await;
    h.engine
        .db()
        .write(|tx| {
            for i in 0..5 {
                tx.execute(
                    "INSERT INTO messages (account_id, id, thread_id, from_addr, from_email, to_addrs,
                       cc_addrs, bcc_addrs, reply_to, subject, snippet, received_at, unread, label_ids,
                       body_html, body_text, attachments)
                     VALUES (?1, ?2, ?2, 'Me <me@example.com>', 'me@example.com', '[]', '[]', '[]', '',
                       'Hi', '', ?3, 0, '[\"SENT\"]', '', 'Let me know if you have any questions.', '[]')",
                    rusqlite::params![ACCOUNT, format!("s{i}"), 2_000_000_000_000i64 + i],
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();
    let ask = || {
        h.engine.complete(CompletionRequest {
            to: vec![],
            text: "Let me".into(),
            ..Default::default()
        })
    };
    assert_eq!(
        ask().await.unwrap().as_deref(),
        Some(" know if you have any questions.")
    );

    h.engine.disconnect_account(ACCOUNT).await.unwrap();
    assert_eq!(ask().await.unwrap(), None);
}

#[tokio::test]
async fn completions_finish_a_name_from_the_thread() {
    let h = Harness::started().await;
    h.engine
        .db()
        .write(|tx| {
            tx.execute(
                "INSERT INTO messages (account_id, id, thread_id, from_addr, from_email, to_addrs,
                   cc_addrs, bcc_addrs, reply_to, subject, snippet, received_at, unread, label_ids,
                   body_html, body_text, attachments)
                 VALUES (?1, 'm1', 't9', 'Priya Ramanathan <priya@acme.com>', 'priya@acme.com', '[]',
                   '[]', '[]', '', 'Hi', '', 1, 0, '[\"INBOX\"]', '', 'Ask Hargreaves first.', '[]')",
                rusqlite::params![ACCOUNT],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let ask = |text: &'static str, thread_id: Option<&str>| {
        h.engine.complete(CompletionRequest {
            to: vec![],
            text: text.into(),
            account_id: Some(ACCOUNT.into()),
            thread_id: thread_id.map(Into::into),
        })
    };
    assert_eq!(
        ask("Thanks Ram", Some("t9")).await.unwrap().as_deref(),
        Some("anathan")
    );
    assert_eq!(ask("Thanks Ram", None).await.unwrap(), None);

    // A new message in the thread brings its words.
    assert_eq!(ask("Ask Okon", Some("t9")).await.unwrap(), None);
    h.engine
        .db()
        .write(|tx| {
            tx.execute(
                "INSERT INTO messages (account_id, id, thread_id, from_addr, from_email, to_addrs,
                   cc_addrs, bcc_addrs, reply_to, subject, snippet, received_at, unread, label_ids,
                   body_html, body_text, attachments)
                 VALUES (?1, 'm2', 't9', 'Priya <priya@acme.com>', 'priya@acme.com', '[]',
                   '[]', '[]', '', 'Hi', '', 2, 0, '[\"INBOX\"]', '', 'Loop in Okonkwo too.', '[]')",
                rusqlite::params![ACCOUNT],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(
        ask("Ask Okon", Some("t9")).await.unwrap().as_deref(),
        Some("kwo")
    );
}

// ---- settings ----

fn settings_changed(h: &Harness) -> usize {
    h.events()
        .iter()
        .filter(|e| matches!(e, CoreEvent::SettingsChanged))
        .count()
}

#[tokio::test]
async fn settings_default_then_round_trip_and_notify() {
    let h = Harness::started().await;
    assert_eq!(h.engine.settings().await.unwrap(), Settings::default());

    let before = settings_changed(&h);
    let next = Settings {
        theme: Theme::Light,
        notifications: false,
        undo_send: UndoSend::Thirty,
        ..Settings::default()
    };
    h.engine.set_settings(next.clone()).await.unwrap();
    assert_eq!(h.engine.settings().await.unwrap(), next);
    assert_eq!(settings_changed(&h), before + 1);
}

#[tokio::test]
async fn stored_settings_with_missing_or_unknown_fields_still_load() {
    let h = Harness::started().await;
    h.engine
        .db()
        .write(|tx| {
            tx.execute(
                "INSERT INTO kv (key, value) VALUES ('settings', ?1)",
                [r#"{"theme":"light","autocomplete":false,"later":{"x":1}}"#],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let s = h.engine.settings().await.unwrap();
    assert_eq!(s.theme, Theme::Light);
    assert!(!s.autocomplete && s.sender_avatars && s.notifications);
    assert_eq!(s.undo_send, UndoSend::Ten);
}

#[tokio::test]
async fn signature_is_trimmed_and_a_blank_one_deletes_it() {
    let h = Harness::started().await;
    assert_eq!(h.engine.signature(ACCOUNT).await.unwrap(), "");
    let before = settings_changed(&h);
    h.engine
        .set_signature(ACCOUNT, "  Me\nAcme \n")
        .await
        .unwrap();
    assert_eq!(h.engine.signature(ACCOUNT).await.unwrap(), "Me\nAcme");
    assert_eq!(settings_changed(&h), before + 1);

    h.engine.set_signature(ACCOUNT, " \n ").await.unwrap();
    assert_eq!(h.engine.signature(ACCOUNT).await.unwrap(), "");
    let rows: i64 = h
        .engine
        .db()
        .read(|c| Ok(c.query_row("SELECT COUNT(*) FROM signatures", [], |r| r.get(0))?))
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn only_new_mail_gets_the_signature() {
    let h = Harness::started().await;
    let new = h
        .engine
        .compose(ACCOUNT, ComposeMode::New, None)
        .await
        .unwrap();
    assert_eq!(new.body_text, "");

    h.engine.set_signature(ACCOUNT, "Me").await.unwrap();
    let new = h
        .engine
        .compose(ACCOUNT, ComposeMode::New, None)
        .await
        .unwrap();
    assert_eq!(new.body_text, "\n\n--\nMe");
    assert!(new.body_html.contains("<div>--</div><div>Me</div>"));

    for mode in [
        ComposeMode::Reply,
        ComposeMode::ReplyAll,
        ComposeMode::Forward,
    ] {
        let draft = h
            .engine
            .compose(ACCOUNT, mode, Some("t1".into()))
            .await
            .unwrap();
        assert!(!draft.body_text.contains("Me"), "{mode:?}");
    }
}

#[tokio::test]
async fn disconnecting_clears_its_signature_and_keeps_settings() {
    let h = Harness::started().await;
    h.engine.set_signature(ACCOUNT, "Me").await.unwrap();
    h.engine
        .set_settings(Settings {
            theme: Theme::Light,
            ..Settings::default()
        })
        .await
        .unwrap();
    let before = settings_changed(&h);

    h.engine.disconnect_account(ACCOUNT).await.unwrap();
    assert_eq!(h.engine.settings().await.unwrap().theme, Theme::Light);
    assert_eq!(h.engine.signature(ACCOUNT).await.unwrap(), "");
    assert!(settings_changed(&h) > before);
}

// ---- account order ----

fn accounts_changed(h: &Harness) -> usize {
    h.events()
        .iter()
        .filter(|e| matches!(e, CoreEvent::AccountsChanged))
        .count()
}

async fn add_account(h: &Harness, id: &str) {
    let id = id.to_string();
    h.engine
        .db()
        .write(move |tx| {
            meta::upsert_account(
                tx,
                &Account {
                    id: id.clone(),
                    email: format!("{id}@example.com"),
                    display_name: id,
                    avatar_url: None,
                    scopes: vec![],
                    last_active_at: 0,
                    connected_at: 0,
                },
            )
        })
        .await
        .unwrap();
}

async fn account_order(h: &Harness) -> Vec<String> {
    h.engine
        .accounts()
        .await
        .unwrap()
        .into_iter()
        .map(|a| a.id)
        .collect()
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[tokio::test]
async fn account_order_appends_new_accounts_and_round_trips() {
    let h = Harness::started().await;
    add_account(&h, "b").await;
    add_account(&h, "c").await;
    assert_eq!(account_order(&h).await, ids(&[ACCOUNT, "b", "c"]));

    let before = accounts_changed(&h);
    h.engine
        .set_account_order(ids(&["c", ACCOUNT, "b"]))
        .await
        .unwrap();
    assert_eq!(account_order(&h).await, ids(&["c", ACCOUNT, "b"]));
    assert_eq!(accounts_changed(&h), before + 1);

    add_account(&h, "d").await;
    assert_eq!(account_order(&h).await, ids(&["c", ACCOUNT, "b", "d"]));
}

#[tokio::test]
async fn set_account_order_normalises_unknown_repeated_and_missing_ids() {
    let h = Harness::started().await;
    add_account(&h, "b").await;
    add_account(&h, "c").await;
    h.engine
        .set_account_order(ids(&["ghost", "c", "c"]))
        .await
        .unwrap();
    assert_eq!(account_order(&h).await, ids(&["c", ACCOUNT, "b"]));

    h.engine.set_account_order(ids(&[])).await.unwrap();
    assert_eq!(account_order(&h).await, ids(&["c", ACCOUNT, "b"]));
}

#[tokio::test]
async fn disconnecting_keeps_the_remaining_order() {
    let h = Harness::started().await;
    add_account(&h, "b").await;
    add_account(&h, "c").await;
    h.engine
        .set_account_order(ids(&["c", ACCOUNT, "b"]))
        .await
        .unwrap();
    h.engine.disconnect_account(ACCOUNT).await.unwrap();
    assert_eq!(account_order(&h).await, ids(&["c", "b"]));
    add_account(&h, "d").await;
    assert_eq!(account_order(&h).await, ids(&["c", "b", "d"]));
}
