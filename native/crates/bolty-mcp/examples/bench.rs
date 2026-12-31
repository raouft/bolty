//! Times the MCP server over HTTP against a synthetic mailbox of about 50,000 messages, then counts
//! how often a search for a thread has it in the first 20 rows.
//!
//!     cargo run --release -p bolty-mcp --example bench
//!     cargo run --release -p bolty-mcp --example bench -- /tmp/x         # keeps the mailbox there
//!     cargo run --release -p bolty-mcp --example bench -- /tmp/x serve   # stays up for a client
//!
//! Without a directory it uses a temp dir. Gmail is an address nothing listens on.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bolty_auth::{Endpoints as AuthEndpoints, OAuthClient};
use bolty_core::secrets::{MemorySecretStore, SecretStore};
use bolty_core::store::{Db, StoreResult, meta, threads};
use bolty_core::{Engine, EngineConfig, EventSink};
use bolty_gmail::Endpoints;
use bolty_mcp::{McpHost, McpSettings};
use bolty_model::events::CoreEvent;
use bolty_model::gmail::{GmailMessage, GmailThread, normalize_thread};
use bolty_model::{Account, Label};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use serde_json::{Value, json};

const ACCOUNT: &str = "gmail:me@example.com";
const MESSAGES: usize = 50_000;
const NOWHERE: &str = "http://127.0.0.1:9";
const SYLLABLES: [&str; 16] = [
    "ra", "to", "mi", "sel", "ku", "ne", "vor", "di", "pa", "lum", "os", "cre", "ti", "ban", "ge",
    "fy",
];

struct Quiet;
impl EventSink for Quiet {
    fn emit(&self, _: CoreEvent) {}
}

/// About 4,000 words, a few of them very common, as in real text.
fn word(rng: &mut StdRng) -> String {
    let rank = (4000f64.powf(rng.random::<f64>())) as usize;
    let (a, b, c) = (rank % 16, rank / 16 % 16, rank / 256 % 16);
    format!("{}{}{}", SYLLABLES[a], SYLLABLES[b], SYLLABLES[c])
}

fn words(rng: &mut StdRng, n: usize) -> String {
    (0..n).map(|_| word(rng)).collect::<Vec<_>>().join(" ")
}

fn synthetic(rng: &mut StdRng, id: &str, count: usize, newest: i64) -> GmailThread {
    let subject = words(rng, 5);
    let mut earlier = String::new();
    let messages: Vec<GmailMessage> = (0..count)
        .map(|i| {
            let person = rng.random_range(0..2_000);
            let from = if rng.random_ratio(1, 5) {
                "Me <me@example.com>".to_string()
            } else {
                format!("Person{person} Test <p{person}@example.com>")
            };
            let length = rng.random_range(30..250);
            let mut body = words(rng, length);
            if rng.random_ratio(1, 3) {
                body.push_str(" report");
            }
            if rng.random_ratio(1, 5_000) {
                body.push_str(" xylophone");
            }
            // The odd very long mail, past what a search index might stop at.
            if rng.random_ratio(1, 500) {
                body.push_str(&format!("\n{}\ndeepword{id}", words(rng, 6_000)));
            }
            let html = format!(
                "<html><body><div style=\"font-family:Arial\"><p>{body}</p></div>\
                 <div class=\"gmail_quote\"><div>On Mon, 5 Oct 2026 at 9:00, {from} wrote:<br></div>\
                 <blockquote>{earlier}</blockquote></div></body></html>"
            );
            let text = format!("{body}\n\nOn Mon, 5 Oct 2026 at 9:00, {from} wrote:\n> {earlier}");
            earlier = body.clone();
            let mut labels = vec!["INBOX"];
            if rng.random_ratio(9, 10) {
                labels.clear();
            }
            if rng.random_ratio(1, 6) {
                labels.push("UNREAD");
            }
            if rng.random_ratio(1, 4) {
                labels.push("Label_1");
            }
            if from.starts_with("Me") {
                labels.push("SENT");
            }
            let b64 = |s: &str| {
                use base64::Engine as _;
                base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s)
            };
            serde_json::from_value(json!({
                "id": format!("{id}m{i}"), "threadId": id, "labelIds": labels,
                "snippet": body.chars().take(180).collect::<String>(),
                "internalDate": (newest - (count - i) as i64 * 3_600_000).to_string(),
                "payload": {"mimeType": "multipart/alternative", "headers": [
                    {"name": "Subject", "value": subject}, {"name": "From", "value": from},
                    {"name": "To", "value": "Me <me@example.com>, Team <team@example.com>"},
                ], "parts": [
                    {"partId": "0", "mimeType": "text/plain", "body": {"data": b64(&text), "size": text.len()}},
                    {"partId": "1", "mimeType": "text/html", "body": {"data": b64(&html), "size": html.len()}},
                ]},
            }))
            .expect("a Gmail message")
        })
        .collect();
    GmailThread {
        id: id.into(),
        messages,
        ..Default::default()
    }
}

async fn fill(engine: &Engine) -> StoreResult<usize> {
    let mut rng = StdRng::seed_from_u64(7);
    let now = chrono::Utc::now().timestamp_millis();
    engine
        .db()
        .write(move |tx| {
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
            )?;
            let label = |id: &str, name: &str, system| Label {
                id: id.into(),
                account_id: ACCOUNT.into(),
                name: name.into(),
                system,
                color: None,
            };
            meta::replace_labels(
                tx,
                ACCOUNT,
                &[
                    label("INBOX", "INBOX", true),
                    label("Label_1", "Finance", false),
                ],
            )
        })
        .await?;
    let (mut messages, mut n) = (0, 0u64);
    while messages < MESSAGES {
        let mut batch = Vec::new();
        for _ in 0..500 {
            let count = match n {
                0 => 100,
                1 => 1,
                _ if rng.random_ratio(1, 2) => 1,
                _ => rng.random_range(2..7),
            };
            messages += count;
            let t = synthetic(
                &mut rng,
                &format!("t{n}"),
                count,
                now - n as i64 * 1_800_000,
            );
            batch.push(normalize_thread(ACCOUNT, &t, now));
            n += 1;
        }
        engine
            .db()
            .write(move |tx| {
                for t in &batch {
                    threads::upsert_thread(tx, &t.thread, &t.messages, now)?;
                }
                Ok(())
            })
            .await?;
    }
    println!("{messages} messages in {n} threads");
    Ok(messages)
}

fn open(dir: &Path, secrets: Arc<MemorySecretStore>) -> Engine {
    let at = |path: &str| format!("{NOWHERE}{path}");
    Engine::open(EngineConfig {
        db: Db::open(&dir.join("bench.sqlite3")).expect("database"),
        relay_url: None,
        google: OAuthClient {
            client_id: "bench".into(),
            client_secret: None,
            endpoints: AuthEndpoints {
                authorize: at("/auth"),
                token: at("/token"),
                userinfo: at("/userinfo"),
            },
        },
        authorizer: None,
        secrets,
        events: Arc::new(Quiet),
        backfill_target: 0,
        gmail_endpoints: Some(Endpoints {
            api_base: at("/gmail"),
            batch_url: at("/batch"),
            userinfo_url: at("/userinfo"),
        }),
    })
    .expect("engine")
}

#[derive(Clone)]
struct Client {
    http: reqwest::Client,
    url: String,
    token: String,
}

impl Client {
    /// How long the answer took, its size, and the result.
    async fn send(&self, method: &str, params: &Value) -> (Duration, usize, Value) {
        let body =
            json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string();
        let started = Instant::now();
        let response = self
            .http
            .post(&self.url)
            .bearer_auth(&self.token)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(body)
            .send()
            .await
            .expect("answer");
        let bytes = response.bytes().await.expect("body");
        let took = started.elapsed();
        let mut value: Value = serde_json::from_slice(&bytes).expect("JSON");
        assert!(
            value["error"].is_null() && value["result"]["isError"] != true,
            "{method} {params}: {value}"
        );
        (took, bytes.len(), value["result"].take())
    }
}

fn report(name: &str, mut times: Vec<Duration>, bytes: usize, model_bytes: usize) {
    times.sort();
    let at = |p: f64| times[((times.len() - 1) as f64 * p).round() as usize].as_secs_f64() * 1000.0;
    println!(
        "| {name} | {} | {:.2} | {:.2} | {:.2} | {bytes} | {model_bytes} |",
        times.len(),
        at(0.5),
        at(0.95),
        at(1.0)
    );
}

/// A neighbouring letter for one in the middle of the longest word.
fn misspell(text: &str) -> String {
    let longest = text
        .split_whitespace()
        .max_by_key(|w| w.len())
        .unwrap_or("");
    let mut letters = longest.as_bytes().to_vec();
    let i = letters.len() / 2;
    letters[i] = if letters[i] == b'z' {
        b'a'
    } else {
        letters[i] + 1
    };
    text.replacen(longest, &String::from_utf8_lossy(&letters), 1)
}

async fn accuracy(engine: &Engine, client: &Client) {
    let sample: Vec<(String, String, String)> = engine
        .db()
        .read(|c| {
            let mut stmt = c.prepare(
                "SELECT t.id, t.subject, m.body_text FROM threads t
                 JOIN messages m ON m.account_id = t.account_id AND m.thread_id = t.id
                 WHERE t.message_count = 1 AND t.rowid % 97 = 0 LIMIT 100",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
        .await
        .expect("sample");
    let deep: Vec<(String, String)> = engine
        .db()
        .read(|c| {
            let mut stmt = c.prepare(
                "SELECT thread_id, 'deepword' || thread_id FROM messages
                 WHERE body_text LIKE '%deepword' || thread_id || '%' LIMIT 50",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
        .await
        .expect("long mail");
    let within = |body: &str, from: usize, n: usize| {
        let words: Vec<&str> = body.split_whitespace().skip(from).take(n).collect();
        words.join(" ")
    };
    let of = |make: &dyn Fn(&str, &str) -> String| -> Vec<(String, String)> {
        sample
            .iter()
            .map(|(id, subject, body)| (id.clone(), make(subject, body)))
            .collect()
    };
    let kinds = [
        ("subject", of(&|s, _| s.to_string())),
        ("subject, a letter wrong", of(&|s, _| misspell(s))),
        (
            "phrase in the body",
            of(&|_, b| format!("\"{}\"", within(b, 10, 4))),
        ),
        ("3 words in the body", of(&|_, b| within(b, 10, 3))),
        ("end of a long mail", deep),
    ];
    println!("\n| Search for | n | first | in 20 | p50 ms | max ms |\n|---|---|---|---|---|---|");
    for (name, queries) in kinds {
        let (mut first, mut listed, mut times) = (0, 0, Vec::new());
        for (id, query) in &queries {
            let args = json!({"name": "search_threads", "arguments": {"query": query}});
            let (took, _, result) = client.send("tools/call", &args).await;
            times.push(took);
            let rows = result["structuredContent"]["threads"].as_array().cloned();
            let at = rows
                .unwrap_or_default()
                .iter()
                .position(|r| r["id"] == **id);
            first += usize::from(at == Some(0));
            listed += usize::from(at.is_some());
        }
        times.sort();
        let ms = |d: Option<&Duration>| d.map_or(0.0, |d| d.as_secs_f64() * 1000.0);
        println!(
            "| {name} | {} | {first} | {listed} | {:.2} | {:.2} |",
            queries.len(),
            ms(times.get(times.len() / 2)),
            ms(times.last())
        );
    }
}

#[tokio::main]
async fn main() {
    let dir = tempfile::tempdir().expect("temp dir");
    let secrets = Arc::new(MemorySecretStore::default());
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .map_or(dir.path().to_path_buf(), std::path::PathBuf::from);
    let serve = args.next().as_deref() == Some("serve");
    let engine = open(&path, secrets.clone());
    let filled = engine.db().read(meta::account_ids).await.expect("accounts");
    if filled.is_empty() {
        let started = Instant::now();
        fill(&engine).await.expect("mailbox");
        println!("filled in {:.1} s", started.elapsed().as_secs_f64());
    }
    if serve {
        // Signed in, so that tools which change mail work; the changes wait for a Gmail that never answers.
        secrets
            .set(&format!("google:{ACCOUNT}"), r#"{"refreshToken":"none"}"#)
            .expect("secret");
        engine.start().await.expect("start");
    }
    let host = McpHost::with_port(engine.clone(), secrets, 0);
    let status = host
        .set_settings(McpSettings {
            enabled: true,
            allow_send: serve,
        })
        .await
        .expect("settings");
    assert!(status.running, "{status:?}");
    let connection = host.connection().await.expect("connection");
    if serve {
        // The token guards nothing but this made-up mailbox.
        println!("url {}\ntoken {}", connection.url, connection.token);
        let _ = tokio::signal::ctrl_c().await;
        return host.stop().await;
    }

    let client = Client {
        http: reqwest::Client::new(),
        url: connection.url,
        token: connection.token,
    };
    let call = |tool: &str, args: Value| ("tools/call", json!({"name": tool, "arguments": args}));
    let init = json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "bench", "version": "1"}});
    let search = |q: &str| call("search_threads", json!({"query": q}));
    let page = client
        .send(
            "tools/call",
            &json!({"name": "search_threads", "arguments": {"mailbox": "all", "limit": 100}}),
        )
        .await
        .2;
    let cursor = page["structuredContent"]["next_cursor"].clone();
    let cases = [
        ("initialize", ("initialize", init)),
        ("tools/list", ("tools/list", json!({}))),
        ("list_accounts", call("list_accounts", json!({}))),
        ("list inbox", call("search_threads", json!({}))),
        (
            "list all, page 2",
            call(
                "search_threads",
                json!({"mailbox": "all", "limit": 100, "cursor": cursor}),
            ),
        ),
        (
            "list label",
            call("search_threads", json!({"mailbox": "label:Finance"})),
        ),
        ("search common", search("report")),
        ("search common pair", search("report ra")),
        (
            "search common, unread inbox",
            search("report in:inbox is:unread"),
        ),
        (
            "search common, newest first",
            call(
                "search_threads",
                json!({"query": "report", "sort": "newest"}),
            ),
        ),
        ("search phrase", search("\"report on mon\"")),
        ("search OR", search("report (xylophone OR ra)")),
        ("search typo", search("xylophine")),
        ("search typo, 5 words", search("report ra to xylophine mi")),
        ("search rare", search("xylophone")),
        ("search from:", search("from:person42")),
        ("search none", search("qqqqzz")),
        (
            "read thread, 1 message",
            call("read_thread", json!({"id": "t1"})),
        ),
        (
            "read thread, 100 messages",
            call("read_thread", json!({"id": "t0"})),
        ),
        (
            "read thread, 100, 100k chars",
            call("read_thread", json!({"id": "t0", "max_chars": 100000})),
        ),
        (
            "search_contacts",
            call("search_contacts", json!({"query": "person1"})),
        ),
    ];
    println!(
        "\n| Request | n | p50 ms | p95 ms | max ms | HTTP bytes | text bytes |\n|---|---|---|---|---|---|---|"
    );
    for (name, (method, params)) in &cases {
        let (mut times, mut size, mut text) = (Vec::new(), 0, 0);
        for i in 0..220 {
            let (took, bytes, result) = client.send(method, params).await;
            if i >= 20 {
                times.push(took);
            }
            size = bytes;
            text = result["content"][0]["text"]
                .as_str()
                .map_or(bytes, str::len);
        }
        report(name, times, size, text);
    }

    accuracy(&engine, &client).await;

    // Eight clients at once, while mail keeps arriving.
    let writer = tokio::spawn({
        let engine = engine.clone();
        async move {
            let mut rng = StdRng::seed_from_u64(9);
            let now = chrono::Utc::now().timestamp_millis();
            for n in 0..u32::MAX {
                let t =
                    normalize_thread(ACCOUNT, &synthetic(&mut rng, &format!("w{n}"), 2, now), now);
                let _ = engine
                    .db()
                    .write(move |tx| threads::upsert_thread(tx, &t.thread, &t.messages, now))
                    .await;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    });
    let cases = Arc::new(cases.map(|(name, request)| (name.to_string(), request)));
    let started = Instant::now();
    let workers: Vec<_> = (0..8usize)
        .map(|w| {
            let (client, cases) = (client.clone(), cases.clone());
            tokio::spawn(async move {
                let mut times = Vec::new();
                for i in 0..200 {
                    let (_, (method, params)) = &cases[(w * 5 + i * 7) % cases.len()];
                    times.push(client.send(method, params).await.0);
                }
                times
            })
        })
        .collect();
    let mut times = Vec::new();
    for w in workers {
        times.extend(w.await.expect("worker"));
    }
    let rate = times.len() as f64 / started.elapsed().as_secs_f64();
    writer.abort();
    report("mixed, 8 at once + writes", times, 0, 0);
    println!("\n{rate:.0} requests/s in the mixed run");
    host.stop().await;
}
