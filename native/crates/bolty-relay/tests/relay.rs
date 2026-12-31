use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bolty_relay::Relay;
use bolty_relay::config::Config;
use bolty_relay::webpush::Vapid;
use futures::StreamExt;
use jsonwebtoken::jwk::{Jwk, JwkSet};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde_json::{Value, json};
use wiremock::matchers::{header_exists, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const CLIENT_ID: &str = "desktop.apps.googleusercontent.com";
const AUDIENCE: &str = "https://relay.test/pubsub";
const SERVICE_ACCOUNT: &str = "pubsub@project.iam.gserviceaccount.com";
const SIGNING_KEY: &[u8] = include_bytes!("fixtures/pubsub-signing-key.pem");

struct Harness {
    base: String,
    google: MockServer,
    http: reqwest::Client,
}

async fn start() -> Harness {
    let google = MockServer::start().await;
    let encoding = EncodingKey::from_rsa_pem(SIGNING_KEY).unwrap();
    let mut jwk = Jwk::from_encoding_key(&encoding, Algorithm::RS256).unwrap();
    jwk.common.key_id = Some("test-kid".into());
    Mock::given(method("GET"))
        .and(path("/certs"))
        .respond_with(ResponseTemplate::new(200).set_body_json(JwkSet { keys: vec![jwk] }))
        .mount(&google)
        .await;
    for (token, email, aud) in [
        ("token-alice", "Alice@example.com", CLIENT_ID),
        ("token-bob", "bob@example.com", CLIENT_ID),
        (
            "token-foreign",
            "alice@example.com",
            "other.apps.googleusercontent.com",
        ),
    ] {
        Mock::given(method("GET"))
            .and(path("/tokeninfo"))
            .and(query_param("access_token", token))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "aud": aud, "azp": aud, "email": email, "email_verified": "true", "expires_in": "3599"
            })))
            .mount(&google)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/tokeninfo"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "error": "invalid_token" })))
        .with_priority(10)
        .mount(&google)
        .await;

    let (vapid_key, _) = Vapid::generate();
    let config = Config {
        addr: "127.0.0.1:0".parse().unwrap(),
        database: ":memory:".into(),
        secret: b"0123456789abcdef0123456789abcdef".to_vec(),
        google_client_ids: vec![CLIENT_ID.into()],
        gmail_topic: "projects/p/topics/gmail".into(),
        pubsub_audience: AUDIENCE.into(),
        pubsub_service_account: SERVICE_ACCOUNT.into(),
        vapid: Some(Vapid::from_private_key(&vapid_key, "mailto:ops@example.com".into()).unwrap()),
        tokeninfo_url: format!("{}/tokeninfo", google.uri()),
        certs_url: format!("{}/certs", google.uri()),
        push_hosts: vec!["127.0.0.1".into()],
    };
    let relay = Relay::new(config).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, relay.router()).await.unwrap() });
    Harness {
        base,
        google,
        http: reqwest::Client::new(),
    }
}

fn pubsub_jwt(aud: &str, email: &str) -> String {
    let exp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 600;
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some("test-kid".into());
    let claims = json!({
        "iss": "https://accounts.google.com", "aud": aud, "email": email, "email_verified": true, "exp": exp
    });
    encode(
        &header,
        &claims,
        &EncodingKey::from_rsa_pem(SIGNING_KEY).unwrap(),
    )
    .unwrap()
}

impl Harness {
    async fn register(&self, access_token: &str, push_endpoint: Option<&str>) -> reqwest::Response {
        self.http
            .post(format!("{}/devices", self.base))
            .json(&json!({ "accessToken": access_token, "pushEndpoint": push_endpoint }))
            .send()
            .await
            .unwrap()
    }

    async fn device(&self, access_token: &str, push_endpoint: Option<&str>) -> String {
        let response = self.register(access_token, push_endpoint).await;
        assert_eq!(response.status(), 201);
        response.json::<Value>().await.unwrap()["deviceToken"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn notify(&self, jwt: &str, email: &str) -> u16 {
        let data = STANDARD.encode(json!({ "emailAddress": email, "historyId": "42" }).to_string());
        self.http
            .post(format!("{}/pubsub", self.base))
            .bearer_auth(jwt)
            .json(&json!({ "message": { "data": data, "messageId": "1" }, "subscription": "s" }))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    async fn events(&self, device: &str) -> reqwest::Response {
        self.http
            .get(format!("{}/events", self.base))
            .bearer_auth(device)
            .send()
            .await
            .unwrap()
    }
}

/// Reads until `count` check events arrive or the stream goes quiet.
async fn checks(
    stream: &mut (impl futures::Stream<Item = reqwest::Result<bytes::Bytes>> + Unpin),
    count: usize,
) -> usize {
    let mut seen = 0;
    while seen < count {
        match tokio::time::timeout(Duration::from_millis(500), stream.next()).await {
            Ok(Some(Ok(chunk))) => {
                seen += String::from_utf8_lossy(&chunk)
                    .matches("event: check")
                    .count()
            }
            _ => break,
        }
    }
    seen
}

#[tokio::test]
async fn registration_requires_a_verified_token_from_our_clients() {
    let h = start().await;
    assert_eq!(h.register("token-foreign", None).await.status(), 401);
    assert_eq!(h.register("garbage", None).await.status(), 401);
    assert_eq!(
        h.register("token-alice", Some("https://evil.example/push"))
            .await
            .status(),
        400
    );
    let device = h.device("token-alice", None).await;
    let config: Value = h
        .http
        .get(format!("{}/config", h.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(config["gmailTopic"], "projects/p/topics/gmail");
    assert!(
        config["vapidPublicKey"]
            .as_str()
            .is_some_and(|k| k.len() == 87)
    );
    assert_eq!(h.events("nope.nope").await.status(), 401);
    let (id, _) = device.split_once('.').unwrap();
    assert_eq!(h.events(&format!("{id}.wrong")).await.status(), 401);
    assert_eq!(h.events(&device).await.status(), 200);
}

#[tokio::test]
async fn pubsub_pings_only_the_matching_account() {
    let h = start().await;
    let alice = h.device("token-alice", None).await;
    let bob = h.device("token-bob", None).await;
    let mut alice_events = h.events(&alice).await.bytes_stream();
    let mut bob_events = h.events(&bob).await.bytes_stream();
    assert_eq!(checks(&mut alice_events, 1).await, 1);
    assert_eq!(checks(&mut bob_events, 1).await, 1);

    let jwt = pubsub_jwt(AUDIENCE, SERVICE_ACCOUNT);
    assert_eq!(h.notify(&jwt, "alice@EXAMPLE.com").await, 204);
    assert_eq!(checks(&mut alice_events, 1).await, 1);
    assert_eq!(checks(&mut bob_events, 1).await, 0);
}

#[tokio::test]
async fn pubsub_rejects_forged_requests() {
    let h = start().await;
    assert_eq!(h.notify("not-a-jwt", "alice@example.com").await, 401);
    assert_eq!(
        h.notify(
            &pubsub_jwt("https://other.test", SERVICE_ACCOUNT),
            "alice@example.com"
        )
        .await,
        401
    );
    assert_eq!(
        h.notify(
            &pubsub_jwt(AUDIENCE, "attacker@evil.iam.gserviceaccount.com"),
            "alice@example.com"
        )
        .await,
        401
    );
}

#[tokio::test]
async fn offline_devices_get_a_web_push_and_dead_endpoints_are_dropped() {
    let h = start().await;
    let endpoint = format!("http://127.0.0.1:{}/push/alice", h.google.address().port());
    Mock::given(method("POST"))
        .and(path("/push/alice"))
        .and(header_exists("authorization"))
        .respond_with(ResponseTemplate::new(410))
        .expect(1)
        .mount(&h.google)
        .await;
    h.device("token-alice", Some(&endpoint)).await;

    let jwt = pubsub_jwt(AUDIENCE, SERVICE_ACCOUNT);
    assert_eq!(h.notify(&jwt, "alice@example.com").await, 204);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(h.notify(&jwt, "alice@example.com").await, 204);
    tokio::time::sleep(Duration::from_millis(300)).await;
    h.google.verify().await;
}

#[tokio::test]
async fn unregistering_ends_the_stream_and_revokes_the_token() {
    let h = start().await;
    let device = h.device("token-alice", None).await;
    let mut events = h.events(&device).await.bytes_stream();
    assert_eq!(checks(&mut events, 1).await, 1);
    let response = h
        .http
        .delete(format!("{}/devices/current", h.base))
        .bearer_auth(&device)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 204);
    let ended = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(Ok(_)) = events.next().await {}
    })
    .await;
    assert!(ended.is_ok());
    assert_eq!(h.events(&device).await.status(), 401);
}

#[tokio::test]
async fn opens_of_tracked_mail_reach_only_its_sender() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use sha2::{Digest, Sha256};

    let h = start().await;
    let alice = h.device("token-alice", None).await;
    let bob = h.device("token-bob", None).await;
    let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(b"secret-token"));
    let add = |hash: String, device: String| {
        h.http
            .post(format!("{}/pixels", h.base))
            .bearer_auth(device)
            .json(&json!({ "tokenHash": hash }))
            .send()
    };
    assert_eq!(
        add(hash.clone(), alice.clone()).await.unwrap().status(),
        201
    );
    assert_eq!(
        add("short".into(), alice.clone()).await.unwrap().status(),
        400
    );
    assert_eq!(add(hash.clone(), "x.y".into()).await.unwrap().status(), 401);

    // Known or not, the picture looks the same to whoever loads it.
    let load = |token: &str| h.http.get(format!("{}/o/bolty/{token}.gif", h.base)).send();
    let mut bodies = Vec::new();
    for token in ["secret-token", "secret-token", "someone-elses"] {
        let response = load(token).await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "image/gif");
        assert!(
            response.headers()["cache-control"]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        bodies.push(response.bytes().await.unwrap());
    }
    assert_eq!(bodies[0], bodies[2]);

    let opens = async |device: &str, after: i64| -> Value {
        h.http
            .get(format!("{}/opens?after={after}", h.base))
            .bearer_auth(device)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    };
    let seen = opens(&alice, 0).await;
    assert_eq!(
        seen["opens"].as_array().unwrap().len(),
        1,
        "two loads at once are one open"
    );
    assert_eq!(seen["opens"][0]["tokenHash"], hash);
    let after = opens(&alice, seen["cursor"].as_i64().unwrap()).await;
    assert!(after["opens"].as_array().unwrap().is_empty());
    assert_eq!(after["cursor"], seen["cursor"]);
    assert!(opens(&bob, 0).await["opens"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn an_open_pings_the_sender() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use sha2::{Digest, Sha256};

    let h = start().await;
    let alice = h.device("token-alice", None).await;
    h.http
        .post(format!("{}/pixels", h.base))
        .bearer_auth(&alice)
        .json(&json!({ "tokenHash": URL_SAFE_NO_PAD.encode(Sha256::digest(b"t")) }))
        .send()
        .await
        .unwrap();
    let mut stream = h.events(&alice).await.bytes_stream();
    let mut seen = String::new();
    while seen.matches("event: check").count() < 1 {
        seen += &String::from_utf8_lossy(&stream.next().await.unwrap().unwrap());
    }
    h.http
        .get(format!("{}/o/bolty/t.gif", h.base))
        .send()
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while seen.matches("event: check").count() < 2 {
            seen += &String::from_utf8_lossy(&stream.next().await.unwrap().unwrap());
        }
    })
    .await
    .expect("pinged");
}

/// The apps' own client against the real server, so the two can't drift apart.
#[tokio::test]
async fn the_apps_client_tracks_an_open() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use bolty_relay_client::RelayClient;
    use sha2::{Digest, Sha256};

    let h = start().await;
    let client = RelayClient::new(h.http.clone(), h.base.parse().unwrap());
    assert_eq!(
        client.config().await.unwrap().gmail_topic,
        "projects/p/topics/gmail"
    );
    let device = client.register("token-alice", None).await.unwrap();
    client.update(&device, None).await.unwrap();

    let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(b"token"));
    client.track(&device, &hash).await.unwrap();
    let none = client.opens(&device, 0).await.unwrap();
    assert!(none.opens.is_empty());

    let loaded = h.http.get(client.pixel_url("token")).send().await.unwrap();
    assert_eq!(loaded.headers()["content-type"], "image/gif");
    let seen = client.opens(&device, none.cursor).await.unwrap();
    assert_eq!(seen.opens.len(), 1);
    assert_eq!(seen.opens[0].token_hash, hash);
    assert!(
        client
            .opens(&device, seen.cursor)
            .await
            .unwrap()
            .opens
            .is_empty()
    );

    client.unregister(&device).await.unwrap();
    assert!(client.opens(&device, 0).await.is_err());
}
