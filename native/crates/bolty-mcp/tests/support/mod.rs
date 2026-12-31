//! A Gmail account on mock servers, an engine synced with it, and an MCP server in front.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bolty_auth::{Endpoints as AuthEndpoints, OAuthClient};
use bolty_core::engine::StoredCredential;
use bolty_core::secrets::{MemorySecretStore, SecretStore};
use bolty_core::store::{Db, meta};
use bolty_core::{Engine, EngineConfig, EventSink};
use bolty_gmail::Endpoints;
use bolty_mcp::{McpHost, McpSettings};
use bolty_model::Account;
use bolty_model::events::CoreEvent;
use reqwest::{RequestBuilder, Response};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

pub const ACCOUNT: &str = "gmail:me@example.com";
const BASE: &str = "/gmail/v1/users/me";
pub const NEWEST: i64 = 1_790_000_000_000;

struct Quiet;

impl EventSink for Quiet {
    fn emit(&self, _: CoreEvent) {}
}

pub fn b64(data: impl AsRef<[u8]>) -> String {
    URL_SAFE_NO_PAD.encode(data)
}

/// `minutes` before the newest mail.
pub fn message(
    id: &str,
    labels: &[&str],
    minutes: i64,
    from: &str,
    subject: &str,
    body: &str,
) -> Value {
    json!({
        "id": id,
        "labelIds": labels,
        "snippet": body.chars().take(150).collect::<String>(),
        "internalDate": (NEWEST - minutes * 60_000).to_string(),
        "payload": {
            "mimeType": "multipart/mixed",
            "headers": [
                {"name": "Subject", "value": subject},
                {"name": "From", "value": from},
                {"name": "To", "value": "me@example.com, Carol <carol@example.com>"},
                {"name": "Message-ID", "value": format!("<{id}@mail.example.com>")},
            ],
            "parts": [{"partId": "0", "mimeType": "text/plain", "body": {"data": b64(body), "size": body.len()}}],
        },
    })
}

pub fn attach(message: &mut Value, id: &str, name: &str, mime: &str, size: usize) {
    let parts = message["payload"]["parts"].as_array_mut().unwrap();
    let part = parts.len().to_string();
    parts.push(json!({"partId": part, "filename": name, "mimeType": mime, "body": {"attachmentId": id, "size": size}}));
}

pub fn thread(id: &str, mut messages: Vec<Value>) -> Value {
    for m in &mut messages {
        m["threadId"] = json!(id);
    }
    json!({"id": id, "historyId": "1", "messages": messages})
}

#[derive(Default)]
pub struct Gmail {
    pub threads: Mutex<BTreeMap<String, Value>>,
    pub attachments: Mutex<BTreeMap<String, Vec<u8>>>,
    drafts: Mutex<BTreeMap<String, Value>>,
    pub sent: Mutex<Vec<String>>,
}

impl Gmail {
    fn labels(t: &Value) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for m in t["messages"].as_array().unwrap() {
            out.extend(
                m["labelIds"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|l| l.as_str().unwrap().to_string()),
            );
        }
        out
    }

    pub fn thread_labels(&self, id: &str) -> Vec<String> {
        Self::labels(&self.threads.lock().unwrap()[id])
    }
}

fn last(req: &Request) -> String {
    req.url.path().rsplit('/').next().unwrap().to_string()
}

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

async fn on(
    server: &MockServer,
    verb: &str,
    route: &str,
    gmail: &Arc<Gmail>,
    answer: impl Fn(&Gmail, &Request) -> ResponseTemplate + Send + Sync + 'static,
) {
    let gmail = gmail.clone();
    Mock::given(method(verb))
        .and(path_regex(format!("^{route}$")))
        .respond_with(move |req: &Request| answer(&gmail, req))
        .mount(server)
        .await;
}

async fn mount(server: &MockServer, gmail: &Arc<Gmail>) {
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ok(json!({"access_token": "t", "expires_in": 3599})))
        .mount(server)
        .await;
    on(server, "GET", "/userinfo", gmail, |_, _| {
        ok(json!({"id": "1", "email": "me@example.com", "name": "Me Myself"}))
    })
    .await;
    on(server, "GET", &format!("{BASE}/profile"), gmail, |_, _| {
        ok(json!({"emailAddress": "me@example.com", "historyId": "100"}))
    })
    .await;
    on(server, "GET", &format!("{BASE}/history"), gmail, |_, _| {
        ok(json!({"history": [], "historyId": "100"}))
    })
    .await;
    on(server, "GET", &format!("{BASE}/labels"), gmail, |_, _| {
        ok(json!({"labels": [
            {"id": "INBOX", "name": "INBOX", "type": "system"},
            {"id": "UNREAD", "name": "UNREAD", "type": "system"},
            {"id": "Label_1", "name": "Finance", "type": "user"},
            {"id": "Label_2", "name": "Big Trips", "type": "user"},
        ]}))
    })
    .await;
    on(
        server,
        "POST",
        &format!("{BASE}/labels"),
        gmail,
        |_, req| {
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            ok(json!({"id": "Label_9", "name": body["name"], "type": "user"}))
        },
    )
    .await;
    on(server, "GET", &format!("{BASE}/labels/[A-Z_]+"), gmail, |_, req| {
        let id = last(req);
        ok(json!({"id": id, "name": id, "type": "system", "threadsUnread": 0, "threadsTotal": 0}))
    })
    .await;
    on(
        server,
        "GET",
        &format!("{BASE}/threads"),
        gmail,
        |g, req| {
            let pairs: Vec<(String, String)> = req.url.query_pairs().into_owned().collect();
            let wanted: Vec<&String> = pairs
                .iter()
                .filter(|(k, _)| k == "labelIds")
                .map(|(_, v)| v)
                .collect();
            let older = pairs.iter().any(|(k, v)| k == "q" && v.contains("before:"));
            let threads: Vec<Value> = g
                .threads
                .lock()
                .unwrap()
                .values()
                .filter(|t| !older && wanted.iter().all(|w| Gmail::labels(t).contains(w)))
                .map(|t| json!({"id": t["id"], "historyId": "1"}))
                .collect();
            ok(json!({"threads": threads, "resultSizeEstimate": threads.len()}))
        },
    )
    .await;
    on(server, "POST", "/batch", gmail, |g, req| {
        let threads = g.threads.lock().unwrap();
        let text = String::from_utf8_lossy(&req.body).into_owned();
        let (mut out, mut item) = (String::new(), String::new());
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("Content-ID: <item-") {
                item = rest.trim_end_matches('>').to_string();
            } else if let Some(rest) = line.strip_prefix("GET ") {
                let id = rest.split([' ', '?']).next().unwrap().rsplit('/').next().unwrap();
                let (status, body) = match threads.get(id) {
                    Some(t) => (200, t.to_string()),
                    None => (404, json!({"error": {"code": 404, "message": "Not Found"}}).to_string()),
                };
                out.push_str(&format!(
                    "--b\r\nContent-Type: application/http\r\nContent-ID: <response-item-{item}>\r\n\r\n\
                     HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n\r\n{body}\r\n"
                ));
            }
        }
        out.push_str("--b--\r\n");
        ResponseTemplate::new(200).set_body_raw(out, "multipart/mixed; boundary=b")
    })
    .await;
    on(
        server,
        "POST",
        &format!("{BASE}/threads/[^/]+/modify"),
        gmail,
        |g, req| {
            let id = req.url.path().split('/').rev().nth(1).unwrap().to_string();
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            let strings = |key: &str| -> Vec<String> {
                serde_json::from_value(body[key].clone()).unwrap_or_default()
            };
            let (add, remove) = (strings("addLabelIds"), strings("removeLabelIds"));
            if let Some(t) = g.threads.lock().unwrap().get_mut(&id) {
                for m in t["messages"].as_array_mut().unwrap() {
                    let mut labels: Vec<String> =
                        serde_json::from_value(m["labelIds"].clone()).unwrap();
                    labels.retain(|l| !remove.contains(l) && !add.contains(l));
                    labels.extend(add.clone());
                    m["labelIds"] = json!(labels);
                }
            }
            ok(json!({"id": id}))
        },
    )
    .await;
    on(
        server,
        "POST",
        &format!("{BASE}/threads/[^/]+/(un)?trash"),
        gmail,
        |g, req| {
            let id = req.url.path().split('/').rev().nth(1).unwrap().to_string();
            let trash = last(req) == "trash";
            for m in g.threads.lock().unwrap().get_mut(&id).unwrap()["messages"]
                .as_array_mut()
                .unwrap()
            {
                let mut labels: Vec<String> =
                    serde_json::from_value(m["labelIds"].clone()).unwrap();
                labels.retain(|l| l != "TRASH");
                labels.extend(trash.then(|| "TRASH".to_string()));
                m["labelIds"] = json!(labels);
            }
            ok(json!({"id": id}))
        },
    )
    .await;
    on(
        server,
        "GET",
        &format!("{BASE}/messages/[^/]+/attachments/[^/]+"),
        gmail,
        |g, req| match g.attachments.lock().unwrap().get(&last(req)) {
            Some(bytes) => ok(json!({"size": bytes.len(), "data": b64(bytes)})),
            None => ResponseTemplate::new(404)
                .set_body_json(json!({"error": {"code": 404, "message": "Not Found"}})),
        },
    )
    .await;
    on(server, "GET", &format!("{BASE}/drafts"), gmail, |g, _| {
        let drafts: Vec<Value> = g.drafts.lock().unwrap().values().cloned().collect();
        ok(json!({"drafts": drafts}))
    })
    .await;
    on(
        server,
        "GET",
        &format!("{BASE}/drafts/[^/]+"),
        gmail,
        |g, req| match g.drafts.lock().unwrap().get(&last(req)) {
            Some(d) => ok(d.clone()),
            None => ResponseTemplate::new(404),
        },
    )
    .await;
    on(
        server,
        "POST",
        &format!("{BASE}/drafts"),
        gmail,
        |g, req| {
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            let mut drafts = g.drafts.lock().unwrap();
            let n = drafts.len();
            let draft = json!({"id": format!("r{n}"), "message": {
                "id": format!("dm{n}"),
                "threadId": body["message"]["threadId"].as_str().unwrap_or("dt"),
                "labelIds": ["DRAFT"],
                "raw": body["message"]["raw"],
            }});
            drafts.insert(format!("r{n}"), draft.clone());
            ok(draft)
        },
    )
    .await;
    on(
        server,
        "PUT",
        &format!("{BASE}/drafts/[^/]+"),
        gmail,
        |g, req| {
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            match g.drafts.lock().unwrap().get_mut(&last(req)) {
                Some(d) => {
                    d["message"]["raw"] = body["message"]["raw"].clone();
                    ok(d.clone())
                }
                None => ResponseTemplate::new(404),
            }
        },
    )
    .await;
    on(
        server,
        "POST",
        &format!("{BASE}/drafts/send"),
        gmail,
        |g, req| {
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            let Some(d) = g
                .drafts
                .lock()
                .unwrap()
                .remove(body["id"].as_str().unwrap())
            else {
                return ResponseTemplate::new(404);
            };
            let raw = body["message"]["raw"]
                .as_str()
                .or(d["message"]["raw"].as_str())
                .unwrap();
            let raw = String::from_utf8(URL_SAFE_NO_PAD.decode(raw).unwrap()).unwrap();
            g.sent.lock().unwrap().push(raw);
            ok(json!({"id": d["message"]["id"], "threadId": d["message"]["threadId"]}))
        },
    )
    .await;
}

pub struct Harness {
    pub engine: Engine,
    pub gmail: Arc<Gmail>,
    pub host: Arc<McpHost>,
    pub secrets: Arc<MemorySecretStore>,
    pub http: reqwest::Client,
    pub url: String,
    pub token: String,
    _server: MockServer,
    pub downloads: PathBuf,
    _dir: tempfile::TempDir,
}

impl Harness {
    pub async fn start(threads: Vec<Value>, settings: McpSettings) -> Self {
        let gmail = Arc::new(Gmail::default());
        let count = threads.len();
        for t in threads {
            gmail
                .threads
                .lock()
                .unwrap()
                .insert(t["id"].as_str().unwrap().to_string(), t);
        }
        let server = MockServer::start().await;
        mount(&server, &gmail).await;
        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(MemorySecretStore::default());
        let uri = server.uri();
        let engine = Engine::open(EngineConfig {
            db: Db::open(&dir.path().join("bolty.sqlite3")).unwrap(),
            relay_url: None,
            google: OAuthClient {
                client_id: "c".into(),
                client_secret: None,
                endpoints: AuthEndpoints {
                    authorize: format!("{uri}/auth"),
                    token: format!("{uri}/token"),
                    userinfo: format!("{uri}/userinfo"),
                },
            },
            authorizer: None,
            secrets: secrets.clone(),
            events: Arc::new(Quiet),
            backfill_target: 0,
            gmail_endpoints: Some(Endpoints {
                api_base: format!("{uri}{BASE}"),
                batch_url: format!("{uri}/batch"),
                userinfo_url: format!("{uri}/userinfo"),
            }),
        })
        .unwrap();
        add_account(&engine, ACCOUNT, "me@example.com").await;
        let credential = StoredCredential {
            refresh_token: Some("r".into()),
        };
        secrets
            .set(
                &format!("google:{ACCOUNT}"),
                &serde_json::to_string(&credential).unwrap(),
            )
            .unwrap();
        engine.start().await.unwrap();
        let ids: Vec<String> = gmail.threads.lock().unwrap().keys().cloned().collect();
        wait_until("sync", || async {
            let mut synced = 0;
            for id in &ids {
                synced += usize::from(
                    engine
                        .get_thread(ACCOUNT, id)
                        .await
                        .is_ok_and(|t| t.is_some()),
                );
            }
            synced == count && engine.labels(ACCOUNT).await.unwrap().len() == 4
        })
        .await;
        let downloads = dir.path().join("Downloads");
        std::fs::create_dir(&downloads).unwrap();
        let host = McpHost::with_port(engine.clone(), secrets.clone(), 0)
            .with_downloads(downloads.clone());
        let host = Arc::new(host);
        let status = host.set_settings(settings).await.unwrap();
        assert_eq!((status.running, status.error), (settings.enabled, None));
        let connection = host.connection().await.unwrap();
        Self {
            engine,
            gmail,
            host,
            secrets,
            http: reqwest::Client::new(),
            url: connection.url,
            token: connection.token,
            _server: server,
            downloads,
            _dir: dir,
        }
    }

    pub async fn allow_send(&self, allow_send: bool) {
        self.host
            .set_settings(McpSettings {
                enabled: true,
                allow_send,
            })
            .await
            .unwrap();
    }

    /// A legacy-style (2025-11-25) JSON-RPC request with valid credentials.
    pub fn request(&self, body: impl Into<reqwest::Body>) -> RequestBuilder {
        self.http
            .post(&self.url)
            .bearer_auth(&self.token)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-11-25")
            .body(body)
    }

    pub async fn rpc(&self, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        json_body(self.request(body.to_string()).send().await.unwrap()).await
    }

    async fn call(&self, tool: &str, args: Value) -> Value {
        self.rpc("tools/call", json!({"name": tool, "arguments": args}))
            .await["result"]
            .clone()
    }

    /// The structured result of a call that has to succeed.
    pub async fn ok(&self, tool: &str, args: Value) -> Value {
        let result = self.call(tool, args.clone()).await;
        assert_eq!(result["isError"], false, "{tool} {args}: {result}");
        let text: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text, result["structuredContent"], "both forms agree");
        text
    }

    /// The message of a call that has to fail.
    pub async fn err(&self, tool: &str, args: Value) -> String {
        let result = self.call(tool, args.clone()).await;
        assert_eq!(result["isError"], true, "{tool} {args}: {result}");
        result["content"][0]["text"].as_str().unwrap().to_string()
    }

    pub async fn tool_names(&self) -> Vec<String> {
        let list = self.rpc("tools/list", json!({})).await;
        list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    }
}

pub async fn json_body(response: Response) -> Value {
    let status = response.status();
    let text = response.text().await.unwrap();
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{status} {e}: {text}"))
}

pub async fn add_account(engine: &Engine, id: &str, email: &str) {
    let account = Account {
        id: id.into(),
        email: email.into(),
        display_name: "Me".into(),
        avatar_url: None,
        scopes: vec![],
        last_active_at: 0,
        connected_at: 0,
    };
    engine
        .db()
        .write(move |tx| meta::upsert_account(tx, &account))
        .await
        .unwrap();
}

pub async fn wait_until<F: Future<Output = bool>>(what: &str, mut cond: impl FnMut() -> F) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !cond().await {
        assert!(Instant::now() < deadline, "timed out waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
