use std::collections::HashMap;
use std::fmt;
use std::fmt::Write as _;
use std::future::Future;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bolty_rt::BoxFuture;
use rand::Rng as _;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use url::Url;
use uuid::Uuid;

use crate::AuthError;

pub const SCOPES: &str = "https://www.googleapis.com/auth/gmail.modify \
https://www.googleapis.com/auth/userinfo.email https://www.googleapis.com/auth/userinfo.profile";
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone)]
pub struct Endpoints {
    pub authorize: String,
    pub token: String,
    pub userinfo: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            authorize: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            userinfo: "https://www.googleapis.com/oauth2/v2/userinfo".into(),
        }
    }
}

/// A Google OAuth client. Desktop clients have a `client_secret` that Google requires but
/// does not treat as confidential; extension (web) clients use the implicit grant and have none.
#[derive(Debug, Clone)]
pub struct OAuthClient {
    pub client_id: String,
    pub client_secret: Option<String>,
    pub endpoints: Endpoints,
}

#[derive(Clone, PartialEq, Eq)]
pub struct AccessToken {
    pub token: String,
    pub expires_at_ms: i64,
}

impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessToken")
            .field("expires_at_ms", &self.expires_at_ms)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct Grant {
    pub email: String,
    pub name: Option<String>,
    pub access: AccessToken,
    /// Only the code flow (desktop) yields one.
    pub refresh_token: Option<String>,
}

/// Browser primitive for the implicit flow (`chrome.identity.launchWebAuthFlow`). Resolves with
/// the URL Google redirected to; `interactive: false` must fail rather than show UI.
pub trait Authorizer: Send + Sync {
    fn redirect_uri(&self) -> String;
    fn authorize(&self, url: Url, interactive: bool) -> BoxFuture<'_, Result<Url, AuthError>>;
}

#[derive(Debug, Clone)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl Pkce {
    pub fn generate() -> Self {
        let mut bytes = [0u8; 48];
        rand::rng().fill(&mut bytes);
        let verifier = bytes.iter().fold(String::with_capacity(96), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        });
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        Self {
            verifier,
            challenge,
        }
    }
}

enum ResponseType<'a> {
    Code {
        challenge: &'a str,
        login_hint: Option<&'a str>,
    },
    Token {
        login_hint: Option<&'a str>,
        silent: bool,
    },
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: i64,
    refresh_token: Option<String>,
}

#[derive(Deserialize)]
struct TokenErrorResponse {
    error: String,
}

#[derive(Deserialize)]
struct UserInfo {
    email: String,
    name: Option<String>,
}

fn expires_at(expires_in: i64) -> i64 {
    chrono::Utc::now().timestamp_millis() + expires_in * 1000
}

fn network(error: reqwest::Error) -> AuthError {
    if error.is_timeout() {
        AuthError::Timeout
    } else {
        AuthError::Network(error.to_string())
    }
}

pub struct GoogleAuth {
    http: reqwest::Client,
    client: OAuthClient,
}

impl GoogleAuth {
    pub fn new(http: reqwest::Client, client: OAuthClient) -> Self {
        Self { http, client }
    }

    fn authorize_url(
        &self,
        redirect_uri: &str,
        state: &str,
        response: ResponseType<'_>,
    ) -> Result<Url, AuthError> {
        let mut url = Url::parse(&self.client.endpoints.authorize)
            .map_err(|e| AuthError::OAuth(e.to_string()))?;
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("client_id", &self.client.client_id)
                .append_pair("redirect_uri", redirect_uri)
                .append_pair("scope", SCOPES)
                .append_pair("state", state);
            match response {
                ResponseType::Code {
                    challenge,
                    login_hint,
                } => {
                    q.append_pair("response_type", "code")
                        .append_pair("code_challenge", challenge)
                        .append_pair("code_challenge_method", "S256")
                        .append_pair("access_type", "offline")
                        // Google only returns a refresh token on consent.
                        .append_pair("prompt", "consent");
                    if let Some(hint) = login_hint {
                        q.append_pair("login_hint", hint);
                    }
                }
                ResponseType::Token { login_hint, silent } => {
                    q.append_pair("response_type", "token")
                        .append_pair("prompt", if silent { "none" } else { "select_account" });
                    if let Some(hint) = login_hint {
                        q.append_pair("login_hint", hint);
                    }
                }
            }
        }
        Ok(url)
    }

    /// Code + PKCE sign-in. `authorize` sends the user to the URL and resolves with the redirect.
    /// `login_hint` preselects the Google account, for signing an account in again.
    pub async fn sign_in_with_code<F, Fut>(
        &self,
        redirect_uri: &str,
        login_hint: Option<&str>,
        authorize: F,
        timeout: Duration,
        cancel: CancellationToken,
    ) -> Result<Grant, AuthError>
    where
        F: FnOnce(Url) -> Fut,
        Fut: Future<Output = Result<Url, AuthError>>,
    {
        let pkce = Pkce::generate();
        let state = Uuid::new_v4().to_string();
        let url = self.authorize_url(
            redirect_uri,
            &state,
            ResponseType::Code {
                challenge: &pkce.challenge,
                login_hint,
            },
        )?;
        let params = await_callback(authorize(url), &state, timeout, &cancel).await?;
        let code = params
            .get("code")
            .filter(|c| !c.is_empty())
            .ok_or_else(|| AuthError::OAuth("missing authorization code".into()))?;
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("code_verifier", pkce.verifier.as_str()),
            ("redirect_uri", redirect_uri),
        ];
        let secret = self.client.client_secret.clone().unwrap_or_default();
        if self.client.client_secret.is_some() {
            form.push(("client_secret", &secret));
        }
        let tokens = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(AuthError::Cancelled),
            tokens = self.token_request(&form) => tokens?,
        };
        let access = AccessToken {
            token: tokens.access_token,
            expires_at_ms: expires_at(tokens.expires_in),
        };
        let user = self.userinfo(&access.token).await?;
        Ok(Grant {
            email: user.email,
            name: user.name,
            access,
            refresh_token: tokens.refresh_token,
        })
    }

    /// Interactive implicit-grant sign-in through the browser.
    pub async fn sign_in_browser(
        &self,
        authorizer: &dyn Authorizer,
        login_hint: Option<&str>,
        timeout: Duration,
        cancel: CancellationToken,
    ) -> Result<Grant, AuthError> {
        let access = self
            .implicit(authorizer, login_hint, false, timeout, &cancel)
            .await?;
        let user = self.userinfo(&access.token).await?;
        Ok(Grant {
            email: user.email,
            name: user.name,
            access,
            refresh_token: None,
        })
    }

    /// Silent implicit-grant renewal; `SignInRequired` when Google needs the user.
    pub async fn renew_in_browser(
        &self,
        authorizer: &dyn Authorizer,
        email: &str,
    ) -> Result<AccessToken, AuthError> {
        self.implicit(
            authorizer,
            Some(email),
            true,
            Duration::from_secs(60),
            &CancellationToken::new(),
        )
        .await
    }

    async fn implicit(
        &self,
        authorizer: &dyn Authorizer,
        login_hint: Option<&str>,
        silent: bool,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<AccessToken, AuthError> {
        let state = Uuid::new_v4().to_string();
        let url = self.authorize_url(
            &authorizer.redirect_uri(),
            &state,
            ResponseType::Token { login_hint, silent },
        )?;
        let params =
            await_callback(authorizer.authorize(url, !silent), &state, timeout, cancel).await?;
        let token = params
            .get("access_token")
            .filter(|t| !t.is_empty())
            .ok_or_else(|| AuthError::OAuth("missing access token".into()))?;
        let expires_in = params
            .get("expires_in")
            .and_then(|s| s.parse().ok())
            .unwrap_or(3600);
        Ok(AccessToken {
            token: token.clone(),
            expires_at_ms: expires_at(expires_in),
        })
    }

    pub async fn refresh(&self, refresh_token: &str) -> Result<AccessToken, AuthError> {
        let secret = self.client.client_secret.clone().unwrap_or_default();
        let mut form = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ];
        if self.client.client_secret.is_some() {
            form.push(("client_secret", &secret));
        }
        let tokens = self.token_request(&form).await?;
        Ok(AccessToken {
            token: tokens.access_token,
            expires_at_ms: expires_at(tokens.expires_in),
        })
    }

    async fn token_request(&self, form: &[(&str, &str)]) -> Result<TokenResponse, AuthError> {
        let mut form = form.to_vec();
        form.push(("client_id", &self.client.client_id));
        let response = self
            .http
            .post(&self.client.endpoints.token)
            .form(&form)
            .send()
            .await
            .map_err(network)?;
        let status = response.status();
        let body = response.bytes().await.map_err(network)?;
        if status.is_success() {
            return serde_json::from_slice(&body).map_err(|e| AuthError::OAuth(e.to_string()));
        }
        match serde_json::from_slice::<TokenErrorResponse>(&body) {
            Ok(e) if e.error == "invalid_grant" => Err(AuthError::SignInRequired),
            Ok(e) => Err(AuthError::OAuth(e.error)),
            Err(_) if status.is_server_error() => Err(AuthError::Network(format!(
                "token endpoint returned {status}"
            ))),
            Err(_) => Err(AuthError::OAuth(format!(
                "token endpoint returned {status}"
            ))),
        }
    }

    async fn userinfo(&self, access_token: &str) -> Result<UserInfo, AuthError> {
        let response = self
            .http
            .get(&self.client.endpoints.userinfo)
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(network)?;
        if !response.status().is_success() {
            return Err(AuthError::OAuth(format!(
                "userinfo returned {}",
                response.status()
            )));
        }
        response
            .json()
            .await
            .map_err(|e| AuthError::OAuth(e.to_string()))
    }
}

async fn await_callback(
    redirect: impl Future<Output = Result<Url, AuthError>>,
    state: &str,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<HashMap<String, String>, AuthError> {
    let callback = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(AuthError::Cancelled),
        result = bolty_rt::timeout(timeout, redirect) => result.map_err(|_| AuthError::Timeout)??,
    };
    match classify(&callback, state) {
        Callback::Params(params) => Ok(params),
        Callback::Failed(error) => Err(error),
        Callback::Invalid => Err(AuthError::OAuth("unexpected redirect".into())),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Callback {
    /// Wrong state or malformed; a loopback ignores it so a stray hit cannot abort the login.
    Invalid,
    Failed(AuthError),
    Params(HashMap<String, String>),
}

/// The code flow answers in the query, the implicit flow in the fragment.
pub(crate) fn classify(callback: &Url, state: &str) -> Callback {
    let mut params: HashMap<String, String> = callback.query_pairs().into_owned().collect();
    if let Some(fragment) = callback.fragment() {
        params.extend(url::form_urlencoded::parse(fragment.as_bytes()).into_owned());
    }
    if params.get("state").map(String::as_str) != Some(state) {
        return Callback::Invalid;
    }
    match params.get("error").map(String::as_str) {
        None => Callback::Params(params),
        Some("access_denied") => Callback::Failed(AuthError::Cancelled),
        Some(
            "interaction_required"
            | "login_required"
            | "consent_required"
            | "account_selection_required",
        ) => Callback::Failed(AuthError::SignInRequired),
        Some(error) => Callback::Failed(AuthError::OAuth(error.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_shape_and_challenge() {
        let pkce = Pkce::generate();
        assert_eq!(pkce.verifier.len(), 96);
        assert_eq!(
            pkce.challenge,
            URL_SAFE_NO_PAD.encode(Sha256::digest(pkce.verifier.as_bytes()))
        );
        assert_ne!(Pkce::generate().verifier, pkce.verifier);
    }

    #[test]
    fn classify_code_and_fragment_callbacks() {
        let url = |s: &str| Url::parse(&format!("https://ext.chromiumapp.org/oauth2{s}")).unwrap();
        let Callback::Params(p) = classify(&url("?code=4%2Fabc&state=s1"), "s1") else {
            panic!()
        };
        assert_eq!(p["code"], "4/abc");
        let Callback::Params(p) =
            classify(&url("#access_token=ya29.x&expires_in=3599&state=s1"), "s1")
        else {
            panic!()
        };
        assert_eq!(p["access_token"], "ya29.x");
        assert_eq!(
            classify(&url("?code=x&state=other"), "s1"),
            Callback::Invalid
        );
        assert_eq!(
            classify(&url("#error=interaction_required&state=s1"), "s1"),
            Callback::Failed(AuthError::SignInRequired)
        );
        assert_eq!(
            classify(&url("?error=access_denied&state=s1"), "s1"),
            Callback::Failed(AuthError::Cancelled)
        );
    }
}
