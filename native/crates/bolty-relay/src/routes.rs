use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use futures::{Stream, StreamExt};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::webpush::Outcome;
use crate::{AppState, now};

const PUSH_CONCURRENCY: usize = 8;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/config", get(config))
        .route("/devices", post(register))
        .route("/devices/current", put(update).delete(unregister))
        .route("/events", get(events))
        .route("/pubsub", post(pubsub))
        .route("/pixels", post(add_pixel))
        .route("/opens", get(opens))
        .route("/o/bolty/{file}", get(pixel))
        .with_state(state)
}

enum ApiError {
    Unauthorized,
    BadRequest(&'static str),
    Upstream(anyhow::Error),
    Internal(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(err: E) -> Self {
        Self::Internal(err.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            Self::Unauthorized => StatusCode::UNAUTHORIZED.into_response(),
            Self::BadRequest(reason) => (StatusCode::BAD_REQUEST, reason).into_response(),
            Self::Upstream(err) => {
                tracing::warn!(err = format!("{err:#}"), "upstream request failed");
                StatusCode::SERVICE_UNAVAILABLE.into_response()
            }
            Self::Internal(err) => {
                tracing::error!(err = format!("{err:#}"), "request failed");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }
}

fn bearer(parts: &Parts) -> Option<&str> {
    parts
        .headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

fn sha256(value: &str) -> Vec<u8> {
    Sha256::digest(value.as_bytes()).to_vec()
}

/// A request authenticated with a device token (`<id>.<secret>`).
struct Device(String);

impl FromRequestParts<AppState> for Device {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let (id, secret) = bearer(parts)
            .and_then(|t| t.split_once('.'))
            .ok_or(ApiError::Unauthorized)?;
        let stored = state
            .store
            .secret_hash(id.to_owned())
            .await?
            .ok_or(ApiError::Unauthorized)?;
        if !bool::from(stored.ct_eq(&sha256(secret))) {
            return Err(ApiError::Unauthorized);
        }
        Ok(Device(id.to_owned()))
    }
}

/// Only known push services, so the relay can't be pointed at arbitrary hosts.
fn valid_push_endpoint(state: &AppState, endpoint: &Option<String>) -> Result<(), ApiError> {
    let Some(endpoint) = endpoint else {
        return Ok(());
    };
    let url =
        url::Url::parse(endpoint).map_err(|_| ApiError::BadRequest("invalid push endpoint"))?;
    let host = url.host_str().unwrap_or_default();
    let known = state.push_hosts.iter().any(|allowed| {
        host == allowed || (allowed.starts_with('.') && host.ends_with(allowed.as_str()))
    });
    let secure = url.scheme() == "https"
        || url
            .host()
            .is_some_and(|h| matches!(h, url::Host::Ipv4(ip) if ip.is_loopback()));
    if !known || !secure {
        return Err(ApiError::BadRequest("unsupported push service"));
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConfigResponse {
    gmail_topic: String,
    vapid_public_key: Option<String>,
}

async fn config(State(state): State<AppState>) -> Json<ConfigResponse> {
    Json(ConfigResponse {
        gmail_topic: state.gmail_topic.clone(),
        vapid_public_key: state.vapid.as_ref().map(|v| v.public_key.clone()),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegisterRequest {
    access_token: String,
    push_endpoint: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RegisterResponse {
    device_token: String,
}

async fn register(
    State(state): State<AppState>,
    Json(body): Json<RegisterRequest>,
) -> Result<(StatusCode, Json<RegisterResponse>), ApiError> {
    valid_push_endpoint(&state, &body.push_endpoint)?;
    let email = crate::google::verify_access_token(
        &state.http,
        &state.tokeninfo_url,
        &state.google_client_ids,
        &body.access_token,
    )
    .await
    .map_err(ApiError::Upstream)?
    .ok_or(ApiError::Unauthorized)?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let secret = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
    state
        .store
        .insert(
            id.clone(),
            state.email_hash(&email),
            sha256(&secret),
            body.push_endpoint,
            now(),
        )
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(RegisterResponse {
            device_token: format!("{id}.{secret}"),
        }),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateRequest {
    push_endpoint: Option<String>,
}

/// Clients call this whenever they renew their Gmail watch, which also keeps the device from being pruned.
async fn update(
    State(state): State<AppState>,
    Device(id): Device,
    Json(body): Json<UpdateRequest>,
) -> Result<StatusCode, ApiError> {
    valid_push_endpoint(&state, &body.push_endpoint)?;
    state
        .store
        .set_push_endpoint(id, body.push_endpoint, now())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unregister(
    State(state): State<AppState>,
    Device(id): Device,
) -> Result<StatusCode, ApiError> {
    state.store.delete(id.clone()).await?;
    state.hub.disconnect(&id);
    Ok(StatusCode::NO_CONTENT)
}

/// Emits `check` once on connect and after every change notification for the device.
async fn events(
    State(state): State<AppState>,
    Device(id): Device,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    state.store.touch(id.clone(), now()).await?;
    let subscription = state.hub.subscribe(&id);
    let stream = futures::stream::unfold((subscription, true), |(mut sub, first)| async move {
        if first {
            sub.rx.borrow_and_update();
        } else if sub.rx.changed().await.is_err() {
            return None;
        }
        Some((Ok(Event::default().event("check").data("{}")), (sub, false)))
    });
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(25))))
}

#[derive(Deserialize)]
struct PushEnvelope {
    message: PushMessage,
}

#[derive(Deserialize)]
struct PushMessage {
    data: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GmailNotification {
    email_address: String,
}

/// Malformed messages are acknowledged so Pub/Sub doesn't redeliver them forever.
async fn pubsub(
    State(state): State<AppState>,
    parts: Parts,
    body: axum::body::Bytes,
) -> Result<StatusCode, ApiError> {
    let token = bearer(&parts).ok_or(ApiError::Unauthorized)?;
    if !state.pubsub.verify(token).await? {
        return Err(ApiError::Unauthorized);
    }
    let Some(notification) = serde_json::from_slice::<PushEnvelope>(&body)
        .ok()
        .and_then(|envelope| STANDARD.decode(envelope.message.data).ok())
        .and_then(|data| serde_json::from_slice::<GmailNotification>(&data).ok())
    else {
        tracing::warn!("ignoring malformed pubsub message");
        return Ok(StatusCode::NO_CONTENT);
    };
    ping_devices(&state, state.email_hash(&notification.email_address)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Tells an account's devices to check for changes, over their live stream or web push.
async fn ping_devices(state: &AppState, email_hash: Vec<u8>) -> Result<(), ApiError> {
    let pushes: Vec<_> = state
        .store
        .devices_for(email_hash)
        .await?
        .into_iter()
        .filter(|device| !state.hub.notify(&device.id))
        .filter_map(|device| Some((device.id, device.push_endpoint?)))
        .filter(|_| state.vapid.is_some())
        .collect();
    // Bounded per request; the per-account device cap bounds the fan-out.
    futures::stream::iter(pushes)
        .for_each_concurrent(PUSH_CONCURRENCY, |(id, endpoint)| {
            web_push(state, id, endpoint)
        })
        .await;
    Ok(())
}

async fn owner(state: &AppState, device: String) -> Result<Vec<u8>, ApiError> {
    state
        .store
        .email_hash(device)
        .await?
        .ok_or(ApiError::Unauthorized)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PixelRequest {
    /// base64url SHA-256 of the token in the picture's address, which only the sender knows.
    token_hash: String,
}

/// Starts counting opens for a message about to be sent.
async fn add_pixel(
    State(state): State<AppState>,
    Device(id): Device,
    Json(body): Json<PixelRequest>,
) -> Result<StatusCode, ApiError> {
    if URL_SAFE_NO_PAD
        .decode(&body.token_hash)
        .map_or(true, |hash| hash.len() != 32)
    {
        return Err(ApiError::BadRequest("invalid token hash"));
    }
    let email_hash = owner(&state, id).await?;
    state
        .store
        .insert_pixel(body.token_hash, email_hash, now())
        .await?;
    Ok(StatusCode::CREATED)
}

/// A transparent 1x1 GIF.
const PIXEL: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff\x21\xf9\x04\x01\x00\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x3b";

/// Answers the same for every address, and keeps nothing about who asked.
async fn pixel(State(state): State<AppState>, Path(file): Path<String>) -> Response {
    let token = file.strip_suffix(".gif").unwrap_or(&file);
    let hash = URL_SAFE_NO_PAD.encode(sha256(token));
    match state.store.record_open(hash, now()).await {
        // The reader's mail client shouldn't wait on push services.
        Ok(Some(email_hash)) => {
            tokio::spawn(async move { ping_devices(&state, email_hash).await.map_err(drop) });
        }
        Ok(None) => {}
        Err(err) => tracing::error!(err = format!("{err:#}"), "open not recorded"),
    }
    (
        [
            (header::CONTENT_TYPE, "image/gif"),
            (
                header::CACHE_CONTROL,
                "no-store, no-cache, must-revalidate, private, max-age=0",
            ),
        ],
        PIXEL,
    )
        .into_response()
}

#[derive(Deserialize)]
struct OpensQuery {
    #[serde(default)]
    after: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Open {
    token_hash: String,
    /// Epoch seconds.
    at: i64,
}

#[derive(Serialize)]
struct OpensResponse {
    opens: Vec<Open>,
    /// Pass as `after` for the next page.
    cursor: i64,
}

async fn opens(
    State(state): State<AppState>,
    Device(id): Device,
    Query(query): Query<OpensQuery>,
) -> Result<Json<OpensResponse>, ApiError> {
    let email_hash = owner(&state, id).await?;
    let rows = state.store.opens_after(email_hash, query.after).await?;
    Ok(Json(OpensResponse {
        cursor: rows.last().map_or(query.after, |r| r.id),
        opens: rows
            .into_iter()
            .map(|r| Open {
                token_hash: r.token_hash,
                at: r.at,
            })
            .collect(),
    }))
}

async fn web_push(state: &AppState, id: String, endpoint: String) {
    let Some(vapid) = &state.vapid else { return };
    match vapid.send(&state.http, &endpoint).await {
        Ok(Outcome::Delivered) => {}
        Ok(Outcome::Gone) => {
            if let Err(err) = state.store.drop_push_endpoint(id, endpoint).await {
                tracing::error!(%err, "failed to drop push endpoint");
            }
        }
        Err(err) => tracing::warn!(err = format!("{err:#}"), "web push failed"),
    }
}
