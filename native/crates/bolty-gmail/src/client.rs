use std::sync::Arc;
use std::time::Duration;

use bolty_model::gmail::{GmailLabel, GmailThread, decode_base64url};
use bytes::Bytes;
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderValue, RETRY_AFTER};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use url::Url;

use crate::types::DraftListResponse;
use crate::{
    GmailDraft, GmailError, GmailFullDraft, GmailLabelDetail, HistoryPage, Profile, RateLimiter,
    SentMessage, ThreadFormat, ThreadIdPage, TokenSource, UserInfo, WatchResponse, cost,
};

pub(crate) const MAX_RETRIES: u32 = 4;
const RETRY_AFTER_CAP: Duration = Duration::from_secs(60);
/// A stalled request would otherwise hold its account's sync lock forever, silently.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const LIST_PAGE_SIZE: u32 = 100;
const HISTORY_PAGE_SIZE: u32 = 500;

#[derive(Debug, Clone)]
pub struct Endpoints {
    pub api_base: String,
    pub batch_url: String,
    pub userinfo_url: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            api_base: "https://gmail.googleapis.com/gmail/v1/users/me".into(),
            batch_url: "https://gmail.googleapis.com/batch/gmail/v1".into(),
            userinfo_url: "https://www.googleapis.com/oauth2/v2/userinfo".into(),
        }
    }
}

pub(crate) struct Body {
    pub content_type: String,
    pub bytes: Bytes,
}

pub(crate) struct RawResponse {
    pub headers: HeaderMap,
    pub body: Bytes,
}

/// Gmail API client for one account. Cheap to clone via `Arc`; holds no mutable state.
pub struct GmailClient {
    http: reqwest::Client,
    tokens: Arc<dyn TokenSource>,
    pub(crate) limiter: Arc<RateLimiter>,
    pub(crate) endpoints: Endpoints,
    retry_base: Duration,
}

fn parse_retry_after(value: Option<&HeaderValue>) -> Option<u64> {
    let text = value?.to_str().ok()?.trim();
    if let Ok(secs) = text.parse::<u64>() {
        return Some(secs.saturating_mul(1000));
    }
    let at = httpdate::parse_http_date(text).ok()?;
    let at_ms = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    let now_ms = u128::try_from(chrono::Utc::now().timestamp_millis()).ok()?;
    Some(u64::try_from(at_ms.saturating_sub(now_ms)).unwrap_or(u64::MAX))
}

fn network(e: reqwest::Error) -> GmailError {
    // Browsers don't say which it was.
    #[cfg(not(target_arch = "wasm32"))]
    if e.is_connect() {
        return GmailError::Unreachable(e.to_string());
    }
    GmailError::Network(e.to_string())
}

/// Large attachments need longer than the default on a slow uplink (here, down to 50 KB/s).
fn request_timeout(body: Option<&Body>) -> Duration {
    REQUEST_TIMEOUT + Duration::from_secs(body.map_or(0, |b| b.bytes.len() as u64 / 50_000))
}

/// What to do when Gmail answers 5xx.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerError {
    Retry,
    /// Hands the error back: the request may have gone through.
    Report,
}

fn timed_out() -> GmailError {
    GmailError::Network("request timed out".into())
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, GmailError> {
    serde_json::from_slice(bytes).map_err(|e| GmailError::Decode(e.to_string()))
}

#[derive(Deserialize)]
struct ThreadListResponse {
    #[serde(default)]
    threads: Vec<IdOnly>,
    #[serde(rename = "nextPageToken")]
    next_page_token: Option<String>,
    #[serde(rename = "resultSizeEstimate")]
    result_size_estimate: Option<u32>,
}

#[derive(Deserialize)]
struct IdOnly {
    id: String,
    #[serde(rename = "historyId")]
    history_id: Option<String>,
}

#[derive(Deserialize)]
struct LabelListResponse {
    #[serde(default)]
    labels: Vec<GmailLabel>,
}

#[derive(Deserialize)]
struct DraftLabels {
    message: LabelsOnly,
}

#[derive(Deserialize)]
struct LabelsOnly {
    #[serde(default, rename = "labelIds")]
    label_ids: Vec<String>,
}

#[derive(Deserialize)]
struct AttachmentResponse {
    data: Option<String>,
}

fn message_body(raw: &str, thread_id: Option<&str>) -> Value {
    match thread_id {
        Some(t) => json!({ "raw": raw, "threadId": t }),
        None => json!({ "raw": raw }),
    }
}

impl GmailClient {
    pub fn new(
        http: reqwest::Client,
        tokens: Arc<dyn TokenSource>,
        limiter: Arc<RateLimiter>,
    ) -> Self {
        Self {
            http,
            tokens,
            limiter,
            endpoints: Endpoints::default(),
            retry_base: Duration::from_millis(750),
        }
    }

    pub fn with_endpoints(mut self, endpoints: Endpoints) -> Self {
        self.endpoints = endpoints;
        self
    }

    pub fn with_retry_base(mut self, base: Duration) -> Self {
        self.retry_base = base;
        self
    }

    pub(crate) fn backoff(&self, attempt: u32) -> Duration {
        let base = self.retry_base.saturating_mul(1 << attempt.min(16));
        base + base.mul_f64(fastrand::f64() * 0.2)
    }

    pub(crate) fn api_url(
        &self,
        segments: &[&str],
        query: &[(&str, &str)],
    ) -> Result<Url, GmailError> {
        let mut url = Url::parse(&self.endpoints.api_base)
            .map_err(|e| GmailError::Decode(format!("invalid api base url: {e}")))?;
        url.path_segments_mut()
            .map_err(|()| GmailError::Decode("api base url cannot be a base".into()))?
            .pop_if_empty()
            .extend(segments);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url)
    }

    /// Sends one request with 401 refresh-once and 429/5xx retry. `units` are billed per attempt.
    pub(crate) async fn execute(
        &self,
        method: Method,
        url: Url,
        body: Option<Body>,
        units: u32,
    ) -> Result<RawResponse, GmailError> {
        self.execute_with(method, url, body, units, ServerError::Retry)
            .await
    }

    async fn execute_with(
        &self,
        method: Method,
        url: Url,
        body: Option<Body>,
        units: u32,
        on_server_error: ServerError,
    ) -> Result<RawResponse, GmailError> {
        let timeout = request_timeout(body.as_ref());
        let mut force_refresh = false;
        let mut refreshed = false;
        let mut attempt = 0;
        loop {
            self.limiter.acquire(units).await;
            let token = bolty_rt::timeout(REQUEST_TIMEOUT, self.tokens.token(force_refresh))
                .await
                .map_err(|_| timed_out())??;
            force_refresh = false;

            let mut req = self
                .http
                .request(method.clone(), url.clone())
                .bearer_auth(token);
            if let Some(b) = &body {
                req = req
                    .header(CONTENT_TYPE, b.content_type.as_str())
                    .body(b.bytes.clone());
            }
            let response = async {
                let resp = req.send().await?;
                let (status, headers) = (resp.status(), resp.headers().clone());
                Ok::<_, reqwest::Error>((status, headers, resp.bytes().await?))
            };
            let (status, headers, bytes) = bolty_rt::timeout(timeout, response)
                .await
                .map_err(|_| timed_out())?
                .map_err(network)?;
            if status.is_success() {
                return Ok(RawResponse {
                    headers,
                    body: bytes,
                });
            }

            let retry_after_ms = parse_retry_after(headers.get(RETRY_AFTER));
            let err = GmailError::from_response(status.as_u16(), retry_after_ms, &bytes);
            if status == StatusCode::UNAUTHORIZED && !refreshed {
                refreshed = true;
                force_refresh = true;
                continue;
            }
            let retry = err.is_retryable()
                && (on_server_error == ServerError::Retry || !err.is_ambiguous());
            if retry && attempt < MAX_RETRIES {
                let delay = retry_after_ms.map_or_else(
                    || self.backoff(attempt),
                    |ms| Duration::from_millis(ms).min(RETRY_AFTER_CAP),
                );
                tracing::warn!(%status, attempt, ?delay, "retrying gmail request");
                bolty_rt::sleep(delay).await;
                attempt += 1;
                continue;
            }
            return Err(err);
        }
    }

    async fn json<T: DeserializeOwned>(
        &self,
        method: Method,
        url: Url,
        body: Option<Value>,
        units: u32,
    ) -> Result<T, GmailError> {
        let resp = self.execute(method, url, json_body(body)?, units).await?;
        decode(&resp.body)
    }

    async fn no_content(
        &self,
        method: Method,
        url: Url,
        body: Option<Value>,
        units: u32,
    ) -> Result<(), GmailError> {
        self.execute(method, url, json_body(body)?, units)
            .await
            .map(drop)
    }

    pub async fn list_thread_ids(
        &self,
        label_ids: &[&str],
        q: Option<&str>,
        max_results: u32,
        page_token: Option<&str>,
    ) -> Result<ThreadIdPage, GmailError> {
        let q = q.map(str::trim).filter(|q| !q.is_empty());
        let mut page = ThreadIdPage {
            next_page_token: page_token.map(str::to_owned),
            ..Default::default()
        };
        let mut seen = std::collections::HashSet::new();
        let want = max_results as usize;

        while page.ids.len() < want {
            let size = (want - page.ids.len())
                .min(LIST_PAGE_SIZE as usize)
                .to_string();
            let mut query: Vec<(&str, &str)> = vec![("maxResults", &size)];
            query.extend(label_ids.iter().map(|l| ("labelIds", *l)));
            if let Some(q) = q {
                query.push(("q", q));
            }
            if let Some(t) = page.next_page_token.as_deref() {
                query.push(("pageToken", t));
            }
            let url = self.api_url(&["threads"], &query)?;
            let resp: ThreadListResponse = self.json(Method::GET, url, None, cost::LIST).await?;

            let empty = resp.threads.is_empty();
            for t in resp.threads {
                if seen.insert(t.id.clone()) && page.ids.len() < want {
                    if let Some(history_id) = t.history_id {
                        page.history_ids.insert(t.id.clone(), history_id);
                    }
                    page.ids.push(t.id);
                }
            }
            page.result_size_estimate = resp.result_size_estimate.or(page.result_size_estimate);
            page.next_page_token = resp.next_page_token;
            if page.next_page_token.is_none() || empty {
                break;
            }
        }
        Ok(page)
    }

    pub async fn get_thread(
        &self,
        id: &str,
        format: ThreadFormat,
    ) -> Result<Option<GmailThread>, GmailError> {
        let url = self.api_url(&["threads", id], &[("format", format.as_str())])?;
        match self.json(Method::GET, url, None, cost::THREADS_GET).await {
            Ok(t) => Ok(Some(t)),
            Err(GmailError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub async fn list_labels(&self) -> Result<Vec<GmailLabel>, GmailError> {
        let url = self.api_url(&["labels"], &[])?;
        let resp: LabelListResponse = self.json(Method::GET, url, None, cost::OTHER).await?;
        Ok(resp.labels)
    }

    /// Gmail answers 409 when a label with that name already exists.
    pub async fn create_label(&self, name: &str) -> Result<GmailLabel, GmailError> {
        let url = self.api_url(&["labels"], &[])?;
        let body = json!({ "name": name, "labelListVisibility": "labelShow", "messageListVisibility": "show" });
        self.json(Method::POST, url, Some(body), cost::OTHER).await
    }

    pub async fn get_label(&self, id: &str) -> Result<GmailLabelDetail, GmailError> {
        let url = self.api_url(&["labels", id], &[])?;
        self.json(Method::GET, url, None, cost::OTHER).await
    }

    pub async fn modify_thread(
        &self,
        id: &str,
        add: &[String],
        remove: &[String],
    ) -> Result<(), GmailError> {
        let url = self.api_url(&["threads", id, "modify"], &[])?;
        let body = json!({ "addLabelIds": add, "removeLabelIds": remove });
        self.no_content(Method::POST, url, Some(body), cost::MODIFY)
            .await
    }

    pub async fn trash_thread(&self, id: &str) -> Result<(), GmailError> {
        let url = self.api_url(&["threads", id, "trash"], &[])?;
        self.no_content(Method::POST, url, None, cost::MODIFY).await
    }

    pub async fn untrash_thread(&self, id: &str) -> Result<(), GmailError> {
        let url = self.api_url(&["threads", id, "untrash"], &[])?;
        self.no_content(Method::POST, url, None, cost::MODIFY).await
    }

    /// Every draft's id and current message, across pages.
    pub async fn list_drafts(&self) -> Result<Vec<GmailDraft>, GmailError> {
        let mut drafts = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut query = vec![("maxResults", "500".to_string())];
            if let Some(t) = &token {
                query.push(("pageToken", t.clone()));
            }
            let query: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let url = self.api_url(&["drafts"], &query)?;
            let page: DraftListResponse = self.json(Method::GET, url, None, cost::LIST).await?;
            drafts.extend(page.drafts);
            match page.next_page_token {
                Some(t) => token = Some(t),
                None => return Ok(drafts),
            }
        }
    }

    /// `None` once it's gone (sent or deleted elsewhere).
    pub async fn get_draft(&self, id: &str) -> Result<Option<GmailFullDraft>, GmailError> {
        let url = self.api_url(&["drafts", id], &[("format", "full")])?;
        match self.json(Method::GET, url, None, cost::MESSAGES_GET).await {
            Ok(d) => Ok(Some(d)),
            Err(GmailError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub async fn create_draft(
        &self,
        raw_base64url: &str,
        thread_id: Option<&str>,
    ) -> Result<GmailDraft, GmailError> {
        let url = self.api_url(&["drafts"], &[])?;
        let body = json!({ "message": message_body(raw_base64url, thread_id) });
        self.json(Method::POST, url, Some(body), cost::DRAFT_WRITE)
            .await
    }

    /// `NotFound` when the draft was deleted. A sent one's id may be accepted and become a draft
    /// again, so check `draft_exists` first.
    pub async fn update_draft(
        &self,
        id: &str,
        raw_base64url: &str,
        thread_id: Option<&str>,
    ) -> Result<GmailDraft, GmailError> {
        let url = self.api_url(&["drafts", id], &[])?;
        let body = json!({ "id": id, "message": message_body(raw_base64url, thread_id) });
        self.json(Method::PUT, url, Some(body), cost::DRAFT_WRITE)
            .await
    }

    /// Sends a draft, as `raw` if given; Gmail turns the draft itself into the sent message.
    /// A draft goes out once: sending it again answers `NotFound`, as does one deleted elsewhere.
    /// Server errors come back at once, since the send may have gone through.
    pub async fn send_draft(
        &self,
        id: &str,
        raw_base64url: Option<&str>,
        thread_id: Option<&str>,
    ) -> Result<SentMessage, GmailError> {
        let url = self.api_url(&["drafts", "send"], &[])?;
        let body = match raw_base64url {
            Some(raw) => json!({ "id": id, "message": message_body(raw, thread_id) }),
            None => json!({ "id": id }),
        };
        let resp = self
            .execute_with(
                Method::POST,
                url,
                json_body(Some(body))?,
                cost::SEND,
                ServerError::Report,
            )
            .await?;
        decode(&resp.body)
    }

    /// Whether a draft is still waiting to be sent.
    pub async fn draft_exists(&self, id: &str) -> Result<bool, GmailError> {
        let url = self.api_url(&["drafts", id], &[("format", "minimal")])?;
        match self
            .json::<DraftLabels>(Method::GET, url, None, cost::MESSAGES_GET)
            .await
        {
            Ok(d) => Ok(!d.message.label_ids.iter().any(|l| l == "SENT")),
            Err(GmailError::NotFound) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Already gone counts as deleted. Once sent, a draft's id can still reach its message, and
    /// deleting it would delete the sent mail, so only a message still labelled DRAFT goes.
    pub async fn delete_draft(&self, id: &str) -> Result<(), GmailError> {
        let url = self.api_url(&["drafts", id], &[("format", "minimal")])?;
        let draft: DraftLabels = match self.json(Method::GET, url, None, cost::MESSAGES_GET).await {
            Ok(d) => d,
            Err(GmailError::NotFound) => return Ok(()),
            Err(e) => return Err(e),
        };
        let labels = &draft.message.label_ids;
        if !labels.iter().any(|l| l == "DRAFT") || labels.iter().any(|l| l == "SENT") {
            return Ok(());
        }
        let url = self.api_url(&["drafts", id], &[])?;
        match self
            .no_content(Method::DELETE, url, None, cost::DRAFT_WRITE)
            .await
        {
            Err(GmailError::NotFound) => Ok(()),
            other => other,
        }
    }

    pub async fn get_attachment(
        &self,
        message_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>, GmailError> {
        let url = self.api_url(&["messages", message_id, "attachments", attachment_id], &[])?;
        let resp: AttachmentResponse = self
            .json(Method::GET, url, None, cost::MESSAGES_GET)
            .await?;
        let data = resp.data.unwrap_or_default();
        decode_base64url(&data)
            .ok_or_else(|| GmailError::Decode("attachment data is not valid base64url".into()))
    }

    /// `GmailError::NotFound` means the start history id is too old; do a full resync.
    pub async fn list_history(
        &self,
        start_history_id: &str,
        page_token: Option<&str>,
    ) -> Result<HistoryPage, GmailError> {
        let size = HISTORY_PAGE_SIZE.to_string();
        let mut query = vec![
            ("startHistoryId", start_history_id),
            ("maxResults", size.as_str()),
        ];
        if let Some(t) = page_token {
            query.push(("pageToken", t));
        }
        let url = self.api_url(&["history"], &query)?;
        self.json(Method::GET, url, None, cost::OTHER).await
    }

    /// Points mailbox change notifications at a Pub/Sub topic. Gmail keeps one watch per user
    /// and app, so every device renewing it is harmless; it lapses 7 days after the last call.
    pub async fn watch(&self, topic: &str) -> Result<WatchResponse, GmailError> {
        let url = self.api_url(&["watch"], &[])?;
        self.json(
            Method::POST,
            url,
            Some(json!({ "topicName": topic })),
            cost::OTHER,
        )
        .await
    }

    pub async fn get_profile(&self) -> Result<Profile, GmailError> {
        let url = self.api_url(&["profile"], &[])?;
        self.json(Method::GET, url, None, cost::OTHER).await
    }

    pub async fn userinfo(&self) -> Result<UserInfo, GmailError> {
        let url = Url::parse(&self.endpoints.userinfo_url)
            .map_err(|e| GmailError::Decode(format!("invalid userinfo url: {e}")))?;
        self.json(Method::GET, url, None, 0).await
    }
}

fn json_body(body: Option<Value>) -> Result<Option<Body>, GmailError> {
    body.map(|v| {
        serde_json::to_vec(&v)
            .map(|b| Body {
                content_type: "application/json".into(),
                bytes: b.into(),
            })
            .map_err(|e| GmailError::Decode(e.to_string()))
    })
    .transpose()
}
