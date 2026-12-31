use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bolty_gmail::{Endpoints, GmailClient, GmailError, RateLimiter, ThreadFormat, TokenSource};
use futures::future::BoxFuture;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct Tokens {
    calls: AtomicUsize,
    refreshes: AtomicUsize,
}

impl Tokens {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            refreshes: AtomicUsize::new(0),
        })
    }
}

impl TokenSource for Tokens {
    fn token(&self, force_refresh: bool) -> BoxFuture<'_, Result<String, GmailError>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if force_refresh {
            self.refreshes.fetch_add(1, Ordering::SeqCst);
        }
        let token = if force_refresh || self.refreshes.load(Ordering::SeqCst) > 0 {
            "new"
        } else {
            "old"
        };
        Box::pin(async move { Ok(token.to_string()) })
    }
}

fn client(server: &MockServer, tokens: Arc<Tokens>) -> GmailClient {
    GmailClient::new(
        reqwest::Client::new(),
        tokens,
        Arc::new(RateLimiter::default()),
    )
    .with_endpoints(Endpoints {
        api_base: format!("{}/gmail/v1/users/me", server.uri()),
        batch_url: format!("{}/batch/gmail/v1", server.uri()),
        userinfo_url: format!("{}/oauth2/v2/userinfo", server.uri()),
    })
    .with_retry_base(Duration::from_millis(5))
}

fn profile_json() -> serde_json::Value {
    serde_json::json!({"emailAddress": "a@b.c", "historyId": "77", "messagesTotal": 10, "threadsTotal": 4})
}

#[tokio::test]
async fn refreshes_token_once_on_401() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/gmail/v1/users/me/profile"))
        .and(header("authorization", "Bearer old"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(serde_json::json!({"error": {"code": 401, "message": "expired"}})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/gmail/v1/users/me/profile"))
        .and(header("authorization", "Bearer new"))
        .respond_with(ResponseTemplate::new(200).set_body_json(profile_json()))
        .expect(1)
        .mount(&server)
        .await;

    let tokens = Tokens::new();
    let profile = client(&server, tokens.clone()).get_profile().await.unwrap();
    assert_eq!(profile.email_address, "a@b.c");
    assert_eq!(profile.history_id, "77");
    assert_eq!(tokens.refreshes.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn second_401_is_unauthorized() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .expect(2)
        .mount(&server)
        .await;
    let err = client(&server, Tokens::new())
        .get_profile()
        .await
        .unwrap_err();
    assert!(matches!(err, GmailError::Unauthorized));
}

#[tokio::test]
async fn retries_429_honoring_retry_after() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/gmail/v1/users/me/profile"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "1"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/gmail/v1/users/me/profile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(profile_json()))
        .mount(&server)
        .await;

    let started = Instant::now();
    client(&server, Tokens::new()).get_profile().await.unwrap();
    assert!(
        started.elapsed() >= Duration::from_millis(950),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn gives_up_after_four_retries() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;
    let err = client(&server, Tokens::new())
        .get_profile()
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        GmailError::RateLimited {
            retry_after_ms: None
        }
    ));
    assert!(err.is_quota());
    assert_eq!(server.received_requests().await.unwrap().len(), 5);
}

#[tokio::test]
async fn parses_google_error_reason() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "error": {"code": 400, "message": "Invalid label", "status": "INVALID_ARGUMENT",
                      "errors": [{"reason": "invalidArgument", "message": "Invalid label"}]}
        })))
        .mount(&server)
        .await;
    let err = client(&server, Tokens::new())
        .trash_thread("t1")
        .await
        .unwrap_err();
    match err {
        GmailError::Http {
            status,
            reason,
            message,
        } => {
            assert_eq!(
                (status, reason.as_deref(), message.as_str()),
                (400, Some("invalidArgument"), "Invalid label")
            );
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn get_thread_404_is_none() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/gmail/v1/users/me/threads/gone"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/gmail/v1/users/me/threads/t1"))
        .and(query_param("format", "metadata"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"id": "t1", "historyId": "9", "messages": []})),
        )
        .mount(&server)
        .await;
    let c = client(&server, Tokens::new());
    assert!(
        c.get_thread("gone", ThreadFormat::Full)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        c.get_thread("t1", ThreadFormat::Metadata)
            .await
            .unwrap()
            .unwrap()
            .id,
        "t1"
    );
}

#[tokio::test]
async fn list_thread_ids_paginates_and_dedupes() {
    let server = MockServer::start().await;
    let page1: Vec<_> = (0..100)
        .map(|i| serde_json::json!({"id": format!("t{i}")}))
        .collect();
    let page2: Vec<_> = (95..145)
        .map(|i| serde_json::json!({"id": format!("t{i}")}))
        .collect();
    Mock::given(method("GET"))
        .and(path("/gmail/v1/users/me/threads"))
        .and(query_param("maxResults", "100"))
        .and(query_param("labelIds", "INBOX"))
        .and(query_param("q", "is:unread"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "threads": page1, "nextPageToken": "P2", "resultSizeEstimate": 1000
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/gmail/v1/users/me/threads"))
        .and(query_param("pageToken", "P2"))
        .and(query_param("maxResults", "50"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"threads": page2, "nextPageToken": "P3"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/gmail/v1/users/me/threads"))
        .and(query_param("pageToken", "P3"))
        .and(query_param("maxResults", "5"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"threads": [{"id": "t145"}, {"id": "t146"}]})),
        )
        .expect(1)
        .mount(&server)
        .await;

    let page = client(&server, Tokens::new())
        .list_thread_ids(&["INBOX"], Some(" is:unread "), 150, None)
        .await
        .unwrap();
    assert_eq!(page.ids.len(), 147);
    assert_eq!(page.ids[0], "t0");
    assert_eq!(page.ids[146], "t146");
    assert_eq!(page.next_page_token, None);
    assert_eq!(page.result_size_estimate, Some(1000));
}

#[tokio::test]
async fn list_thread_ids_returns_next_token_when_full() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("maxResults", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "threads": [{"id": "a"}, {"id": "b"}], "nextPageToken": "NEXT"
        })))
        .mount(&server)
        .await;
    let page = client(&server, Tokens::new())
        .list_thread_ids(&[], None, 2, None)
        .await
        .unwrap();
    assert_eq!(page.ids, ["a", "b"]);
    assert_eq!(page.next_page_token.as_deref(), Some("NEXT"));
}

fn thread_part(index: usize, id: &str) -> String {
    format!(
        "--batch_xyz\r\nContent-Type: application/http\r\nContent-ID: <response-item-{index}>\r\n\r\n\
         HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n\
         {{\"id\":\"{id}\",\"historyId\":\"1\",\"messages\":[]}}\r\n"
    )
}

fn part(index: usize, status_line: &str, body: &str) -> String {
    format!(
        "--batch_xyz\r\nContent-Type: application/http\r\nContent-ID: <response-item-{index}>\r\n\r\n\
         HTTP/1.1 {status_line}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{body}\r\n"
    )
}

fn multipart(parts: &[String]) -> ResponseTemplate {
    let body = format!("{}--batch_xyz--\r\n", parts.concat());
    ResponseTemplate::new(200)
        .set_body_raw(body.into_bytes(), "multipart/mixed; boundary=batch_xyz")
}

#[tokio::test]
async fn batch_get_threads_skips_a_thread_it_cannot_decode() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/batch/gmail/v1"))
        .respond_with(multipart(&[
            thread_part(0, "a"),
            part(1, "200 OK", "{\"id\":42}"),
            thread_part(2, "c"),
        ]))
        .mount(&server)
        .await;

    let ids: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
    let out = client(&server, Tokens::new())
        .batch_get_threads(&ids, ThreadFormat::Full)
        .await
        .unwrap();
    let fetched: Vec<_> = out.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(fetched, ["a", "c"]);
}

#[tokio::test]
async fn batch_get_threads_maps_404_to_none() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/batch/gmail/v1"))
        .respond_with(multipart(&[
            part(2, "200 OK", "{\"id\":\"c\",\"messages\":[]}"),
            part(
                1,
                "404 Not Found",
                "{\"error\":{\"code\":404,\"message\":\"Requested entity was not found.\"}}",
            ),
            thread_part(0, "a"),
        ]))
        .expect(1)
        .mount(&server)
        .await;

    let ids: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
    let out = client(&server, Tokens::new())
        .batch_get_threads(&ids, ThreadFormat::Full)
        .await
        .unwrap();
    let summary: Vec<_> = out
        .iter()
        .map(|(id, t)| (id.as_str(), t.as_ref().map(|t| t.id.as_str())))
        .collect();
    assert_eq!(summary, [("a", Some("a")), ("b", None), ("c", Some("c"))]);

    let req = &server.received_requests().await.unwrap()[0];
    let body = String::from_utf8_lossy(&req.body);
    assert!(body.contains("Content-ID: <item-2>"));
    assert!(body.contains("GET /gmail/v1/users/me/threads/b?format=full\r\n"));
    let ct = req.headers.get("content-type").unwrap().to_str().unwrap();
    assert!(ct.starts_with("multipart/mixed; boundary="));
}

#[tokio::test]
async fn batch_get_threads_retries_rate_limited_items_only() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(multipart(&[
            thread_part(0, "a"),
            part(
                1,
                "429 Too Many Requests",
                "{\"error\":{\"code\":429,\"errors\":[{\"reason\":\"rateLimitExceeded\"}]}}",
            ),
        ]))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(multipart(&[thread_part(0, "b")]))
        .mount(&server)
        .await;

    let ids: Vec<String> = ["a", "b"].map(String::from).to_vec();
    let out = client(&server, Tokens::new())
        .batch_get_threads(&ids, ThreadFormat::Full)
        .await
        .unwrap();
    assert_eq!(out[0].1.as_ref().unwrap().id, "a");
    assert_eq!(out[1].1.as_ref().unwrap().id, "b");

    let reqs = server.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 2);
    let second = String::from_utf8_lossy(&reqs[1].body);
    assert!(second.contains("threads/b?format=full") && !second.contains("threads/a?"));
}

#[tokio::test]
async fn batch_get_threads_splits_into_chunks_of_25() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(move |req: &wiremock::Request| {
            let body = String::from_utf8_lossy(&req.body).into_owned();
            let n = body.matches("Content-ID: <item-").count();
            let parts: Vec<_> = (0..n).map(|i| thread_part(i, &format!("x{i}"))).collect();
            multipart(&parts)
        })
        .mount(&server)
        .await;
    let ids: Vec<String> = (0..60).map(|i| format!("t{i}")).collect();
    let out = client(&server, Tokens::new())
        .batch_get_threads(&ids, ThreadFormat::Full)
        .await
        .unwrap();
    assert_eq!(out.len(), 60);
    assert_eq!(out[0].0, "t0");
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn history_404_is_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/gmail/v1/users/me/history"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let err = client(&server, Tokens::new())
        .list_history("1", None)
        .await
        .unwrap_err();
    assert!(err.is_not_found());
}

#[tokio::test]
async fn history_page_helpers() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/gmail/v1/users/me/history"))
        .and(query_param("startHistoryId", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "history": [
                {"id": "101", "messagesAdded": [{"message": {"id": "m1", "threadId": "t1", "labelIds": ["INBOX"]}}]},
                {"id": "102", "labelsAdded": [{"message": {"id": "m2", "threadId": "t2"}, "labelIds": ["STARRED"]}],
                 "messagesDeleted": [{"message": {"id": "m3", "threadId": "t3"}}]},
                {"id": "103", "labelsRemoved": [{"message": {"id": "m1", "threadId": "t1"}, "labelIds": ["UNREAD"]}]}
            ],
            "historyId": "110", "nextPageToken": "n"
        })))
        .mount(&server)
        .await;
    let page = client(&server, Tokens::new())
        .list_history("100", None)
        .await
        .unwrap();
    assert_eq!(page.changed_thread_ids(), ["t1", "t3", "t2"]);
    assert_eq!(page.history_id.as_deref(), Some("110"));
    assert_eq!(page.next_page_token.as_deref(), Some("n"));
}

#[tokio::test]
async fn attachment_is_decoded() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/gmail/v1/users/me/messages/m1/attachments/a1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"size": 5, "data": "aGVsbG8_"})),
        )
        .mount(&server)
        .await;
    let c = client(&server, Tokens::new());
    assert_eq!(c.get_attachment("m1", "a1").await.unwrap(), b"hello?");
}

#[tokio::test]
async fn delete_draft_leaves_a_sent_draft_alone() {
    let server = MockServer::start().await;
    let draft = |id: &str, label: &str| serde_json::json!({"id": id, "message": {"id": "m", "threadId": "t", "labelIds": [label]}});
    for (id, label) in [("sent", "SENT"), ("open", "DRAFT")] {
        Mock::given(method("GET"))
            .and(path(format!("/gmail/v1/users/me/drafts/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(draft(id, label)))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/gmail/v1/users/me/drafts/gone"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/gmail/v1/users/me/drafts/open"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let c = client(&server, Tokens::new());
    for id in ["sent", "gone", "open"] {
        c.delete_draft(id).await.unwrap();
    }
    let deletes: Vec<_> = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.method.as_str() == "DELETE")
        .map(|r| r.url.path().to_string())
        .collect();
    assert_eq!(deletes, ["/gmail/v1/users/me/drafts/open"]);
}
