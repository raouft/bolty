use std::sync::Mutex;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bolty_auth::{AuthError, Authorizer, Endpoints, GoogleAuth, OAuthClient, run_loopback_login};
use bolty_rt::BoxFuture;
use serde_json::json;
use sha2::Digest as _;
use tokio_util::sync::CancellationToken;
use url::Url;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn param(url: &Url, name: &str) -> String {
    url.query_pairs()
        .find(|(k, _)| k == name)
        .unwrap()
        .1
        .into_owned()
}

async fn setup(secret: Option<&str>) -> (MockServer, GoogleAuth) {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/userinfo"))
        .and(header("authorization", "Bearer ya29.access"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id": "1", "email": "rania@example.com", "name": "Rania H"})),
        )
        .mount(&server)
        .await;
    let auth = GoogleAuth::new(
        reqwest::Client::new(),
        OAuthClient {
            client_id: "client-1".into(),
            client_secret: secret.map(str::to_owned),
            endpoints: Endpoints {
                authorize: format!("{}/auth", server.uri()),
                token: format!("{}/token", server.uri()),
                userinfo: format!("{}/userinfo", server.uri()),
            },
        },
    );
    (server, auth)
}

#[tokio::test]
async fn loopback_login_end_to_end() {
    let (server, auth) = setup(Some("desktop-secret")).await;
    let (probe_tx, probe_rx) = tokio::sync::oneshot::channel::<(String, String)>();

    let open_url = move |url: Url| {
        assert_eq!(url.path(), "/auth");
        assert_eq!(param(&url, "response_type"), "code");
        assert_eq!(param(&url, "access_type"), "offline");
        let redirect = param(&url, "redirect_uri");
        let state = param(&url, "state");
        let _ = probe_tx.send((redirect.clone(), param(&url, "code_challenge")));
        tokio::spawn(async move {
            let http = reqwest::Client::new();
            // Stray requests must not end the wait.
            let stray = http
                .get(redirect.replace("bolty-oauth2", "favicon.ico"))
                .send()
                .await
                .unwrap();
            assert_eq!(stray.status(), 404);
            let wrong = http
                .get(format!("{redirect}?code=evil&state=wrong"))
                .send()
                .await
                .unwrap();
            assert_eq!(wrong.status(), 400);
            let ok = http
                .get(format!("{redirect}?code=4%2Fauth-code&state={state}"))
                .send()
                .await
                .unwrap();
            assert_eq!(ok.status(), 200);
            assert!(ok.text().await.unwrap().contains("Signed in to Bolty"));
        });
        Ok(())
    };

    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("code=4%2Fauth-code"))
        .and(body_string_contains("client_secret=desktop-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "ya29.access", "expires_in": 3599, "refresh_token": "1//refresh", "token_type": "Bearer"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let grant = run_loopback_login(
        &auth,
        None,
        open_url,
        Duration::from_secs(10),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(grant.email, "rania@example.com");
    assert_eq!(grant.name.as_deref(), Some("Rania H"));
    assert_eq!(grant.refresh_token.as_deref(), Some("1//refresh"));
    assert_eq!(grant.access.token, "ya29.access");

    let (redirect, challenge) = probe_rx.await.unwrap();
    let token_request = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.url.path() == "/token")
        .unwrap();
    let form: std::collections::HashMap<String, String> =
        url::form_urlencoded::parse(&token_request.body)
            .into_owned()
            .collect();
    assert_eq!(form["redirect_uri"], redirect);
    assert_eq!(
        URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(form["code_verifier"].as_bytes())),
        challenge
    );
}

#[tokio::test]
async fn loopback_denied_times_out_and_cancels() {
    let (_server, auth) = setup(Some("s")).await;
    let open_url = |url: Url| {
        let (redirect, state) = (param(&url, "redirect_uri"), param(&url, "state"));
        tokio::spawn(async move {
            let _ = reqwest::get(format!("{redirect}?error=access_denied&state={state}")).await;
        });
        Ok(())
    };
    let err = run_loopback_login(
        &auth,
        None,
        open_url,
        Duration::from_secs(10),
        CancellationToken::new(),
    )
    .await;
    assert_eq!(err.unwrap_err(), AuthError::Cancelled);

    let err = run_loopback_login(
        &auth,
        None,
        |_| Ok(()),
        Duration::from_millis(100),
        CancellationToken::new(),
    )
    .await;
    assert_eq!(err.unwrap_err(), AuthError::Timeout);

    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    let open_url = move |_| {
        trigger.cancel();
        Ok(())
    };
    let err = run_loopback_login(&auth, None, open_url, Duration::from_secs(10), cancel).await;
    assert_eq!(err.unwrap_err(), AuthError::Cancelled);

    let err = run_loopback_login(
        &auth,
        None,
        |_| Err("no browser".into()),
        Duration::from_secs(1),
        CancellationToken::new(),
    )
    .await;
    assert_eq!(err.unwrap_err(), AuthError::OAuth("no browser".into()));
}

#[tokio::test]
async fn refresh_maps_invalid_grant_to_sign_in_required() {
    let (server, auth) = setup(Some("s")).await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("refresh_token=good"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"access_token": "ya29.new", "expires_in": 3599})),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("refresh_token=revoked"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant"})))
        .mount(&server)
        .await;
    let token = auth.refresh("good").await.unwrap();
    assert_eq!(token.token, "ya29.new");
    assert!(token.expires_at_ms > chrono::Utc::now().timestamp_millis() + 3_500_000);
    assert_eq!(
        auth.refresh("revoked").await.unwrap_err(),
        AuthError::SignInRequired
    );
}

/// Answers like `launchWebAuthFlow`: silent requests get `silent_reply`.
struct FakeBrowser {
    silent_reply: &'static str,
    seen: Mutex<Vec<(Url, bool)>>,
}

impl Authorizer for FakeBrowser {
    fn redirect_uri(&self) -> String {
        "https://ext-id.chromiumapp.org/oauth2".into()
    }

    fn authorize(&self, url: Url, interactive: bool) -> BoxFuture<'_, Result<Url, AuthError>> {
        self.seen.lock().unwrap().push((url.clone(), interactive));
        let state = param(&url, "state");
        let reply = if interactive {
            "access_token=ya29.access&expires_in=3599"
        } else {
            self.silent_reply
        };
        Box::pin(async move {
            Ok(Url::parse(&format!("{}#{reply}&state={state}", self.redirect_uri())).unwrap())
        })
    }
}

#[tokio::test]
async fn browser_sign_in_and_silent_renewal() {
    let (_server, auth) = setup(None).await;
    let browser = FakeBrowser {
        silent_reply: "access_token=ya29.renewed&expires_in=3599",
        seen: Mutex::default(),
    };
    let grant = auth
        .sign_in_browser(&browser, Some("rania@example.com"), Duration::from_secs(5), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        (grant.email.as_str(), grant.refresh_token),
        ("rania@example.com", None)
    );

    let renewed = auth
        .renew_in_browser(&browser, "rania@example.com")
        .await
        .unwrap();
    assert_eq!(renewed.token, "ya29.renewed");
    {
        let seen = browser.seen.lock().unwrap();
        let (first, second) = (&seen[0], &seen[1]);
        assert!(first.1 && !second.1);
        assert_eq!(param(&first.0, "response_type"), "token");
        assert_eq!(param(&first.0, "login_hint"), "rania@example.com");
        assert_eq!(param(&second.0, "prompt"), "none");
        assert_eq!(param(&second.0, "login_hint"), "rania@example.com");
    }

    let expired = FakeBrowser {
        silent_reply: "error=interaction_required",
        seen: Mutex::default(),
    };
    assert_eq!(
        auth.renew_in_browser(&expired, "rania@example.com")
            .await
            .unwrap_err(),
        AuthError::SignInRequired
    );
}
