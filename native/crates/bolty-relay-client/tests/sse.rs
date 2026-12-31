use std::time::Duration;

use bolty_relay_client::sse::{RelayEvent, SseConfig, SseHandle, subscribe_with_config};
use bolty_relay_client::{DeviceToken, RelayClient};
use url::Url;
use wiremock::matchers::{header, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn setup() -> (MockServer, RelayClient) {
    let server = MockServer::start().await;
    let client = RelayClient::new(reqwest::Client::new(), Url::parse(&server.uri()).unwrap());
    (server, client)
}

fn fast() -> SseConfig {
    SseConfig {
        initial_backoff: Duration::from_millis(20),
        max_backoff: Duration::from_millis(80),
        idle_timeout: Duration::from_millis(300),
    }
}

async fn next(handle: &mut SseHandle) -> RelayEvent {
    tokio::time::timeout(Duration::from_secs(5), handle.recv())
        .await
        .expect("event within 5s")
        .expect("stream open")
}

const STREAM: &str = "retry: 3000\r\nevent: check\r\ndata: {}\r\n\r\n: keepalive\r\n\r\nevent: other\r\ndata: {}\r\n\r\nevent: check\r\ndata: {}\r\n\r\n";

#[tokio::test]
async fn parses_events_and_reconnects_after_close() {
    let (server, client) = setup().await;
    Mock::given(path("/events"))
        .and(header("authorization", "Bearer tok"))
        .and(header("accept", "text/event-stream"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(STREAM, "text/event-stream"))
        .mount(&server)
        .await;

    let mut handle = subscribe_with_config(client, DeviceToken::new("tok"), fast());
    for _ in 0..2 {
        assert_eq!(next(&mut handle).await, RelayEvent::Connected);
        assert_eq!(next(&mut handle).await, RelayEvent::Check);
        assert_eq!(next(&mut handle).await, RelayEvent::Check);
        assert_eq!(
            next(&mut handle).await,
            RelayEvent::Disconnected { error: None }
        );
    }
}

#[tokio::test]
async fn unauthorized_is_terminal() {
    let (server, client) = setup().await;
    Mock::given(path("/events"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(serde_json::json!({"error": "Invalid session"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let mut handle = subscribe_with_config(client, DeviceToken::new("tok"), fast());
    assert_eq!(next(&mut handle).await, RelayEvent::Unauthorized);
    assert_eq!(handle.recv().await, None);
}

#[tokio::test]
async fn server_errors_back_off_and_retry() {
    let (server, client) = setup().await;
    Mock::given(path("/events"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let mut handle = subscribe_with_config(client, DeviceToken::new("tok"), fast());
    for _ in 0..2 {
        assert!(matches!(
            next(&mut handle).await,
            RelayEvent::Disconnected { error: Some(_) }
        ));
    }
}

#[tokio::test]
async fn silent_connection_is_treated_as_dead() {
    let (server, client) = setup().await;
    Mock::given(path("/events"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw("event: check\ndata: {}\n\n", "text/event-stream")
                .set_delay(Duration::from_secs(2)),
        )
        .mount(&server)
        .await;
    let mut handle = subscribe_with_config(client, DeviceToken::new("tok"), fast());
    assert!(matches!(
        next(&mut handle).await,
        RelayEvent::Disconnected { error: Some(_) }
    ));
}

#[tokio::test]
async fn kick_reconnects_immediately_and_drop_stops() {
    let (server, client) = setup().await;
    Mock::given(path("/events"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(STREAM, "text/event-stream"))
        .mount(&server)
        .await;
    let config = SseConfig {
        initial_backoff: Duration::from_secs(30),
        max_backoff: Duration::from_secs(60),
        idle_timeout: Duration::from_secs(5),
    };
    let mut handle = subscribe_with_config(client, DeviceToken::new("tok"), config);
    assert_eq!(next(&mut handle).await, RelayEvent::Connected);
    // Stream closes right after the body; without a kick the next connect is ~30 s away.
    loop {
        if next(&mut handle).await == (RelayEvent::Disconnected { error: None }) {
            break;
        }
    }
    handle.kick();
    assert_eq!(next(&mut handle).await, RelayEvent::Connected);

    drop(handle);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let hits = server.received_requests().await.unwrap().len();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(server.received_requests().await.unwrap().len(), hits);
}
