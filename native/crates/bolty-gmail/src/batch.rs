use std::collections::BTreeMap;

use futures::StreamExt;
use reqwest::Method;
use reqwest::header::CONTENT_TYPE;
use url::Url;

use crate::client::{Body, GmailClient, MAX_RETRIES};
use crate::{GmailError, GmailThread, ThreadFormat, cost};

const BATCH_SIZE: usize = 25;
// Gmail rejects items (429) when too many run at once for one user, even within quota.
const BATCH_CONCURRENCY: usize = 2;

/// One embedded HTTP response from a Gmail batch reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchPart {
    pub status: u16,
    pub body: String,
}

fn boundary_from_content_type(content_type: &str) -> Option<&str> {
    let start = content_type.to_ascii_lowercase().find("boundary=")? + "boundary=".len();
    let value = content_type[start..]
        .split(';')
        .next()?
        .trim()
        .trim_matches('"');
    (!value.is_empty()).then_some(value)
}

/// Splits at the first blank line, accepting CRLF or bare LF.
fn split_head_body(text: &str) -> (&str, &str) {
    let crlf = text.find("\r\n\r\n").map(|i| (i, 4));
    let lf = text.find("\n\n").map(|i| (i, 2));
    match (crlf, lf) {
        (Some(a), Some(b)) => {
            let (i, n) = if a.0 <= b.0 { a } else { b };
            (&text[..i], &text[i + n..])
        }
        (Some((i, n)), None) | (None, Some((i, n))) => (&text[..i], &text[i + n..]),
        (None, None) => (text, ""),
    }
}

fn response_item_index(head: &str) -> Option<usize> {
    head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if !name.trim().eq_ignore_ascii_case("content-id") {
            return None;
        }
        let id = value.trim().trim_start_matches('<').trim_end_matches('>');
        id.strip_prefix("response-")?
            .rsplit('-')
            .next()?
            .parse()
            .ok()
    })
}

fn status_from_line(line: &str) -> Option<u16> {
    let mut it = line.split_whitespace();
    it.next()?.starts_with("HTTP/").then_some(())?;
    it.next()?.parse().ok()
}

/// Parses a `multipart/mixed` Gmail batch reply into parts keyed by request `item-N` index.
pub fn parse_batch_response(
    content_type: &str,
    body: &str,
) -> Result<BTreeMap<usize, BatchPart>, GmailError> {
    let boundary = boundary_from_content_type(content_type).ok_or_else(|| {
        GmailError::Decode("batch response is missing a multipart boundary".into())
    })?;
    let delimiter = format!("--{boundary}");
    let mut parts = BTreeMap::new();
    for segment in body.split(&delimiter) {
        let (outer_head, inner) = split_head_body(segment.trim_start());
        let Some(index) = response_item_index(outer_head) else {
            continue;
        };
        let (inner_head, inner_body) = split_head_body(inner.trim_start());
        let status = inner_head
            .lines()
            .next()
            .and_then(status_from_line)
            .unwrap_or(500);
        parts.insert(
            index,
            BatchPart {
                status,
                body: inner_body.trim().to_string(),
            },
        );
    }
    Ok(parts)
}

fn build_batch_body(boundary: &str, request_lines: &[String]) -> String {
    let mut out = String::new();
    for (i, line) in request_lines.iter().enumerate() {
        out.push_str(&format!(
            "--{boundary}\r\nContent-Type: application/http\r\nContent-ID: <item-{i}>\r\n\r\n{line}\r\n\r\n"
        ));
    }
    out.push_str(&format!("--{boundary}--\r\n"));
    out
}

fn request_line(url: &Url) -> String {
    match url.query() {
        Some(q) => format!("GET {}?{q}", url.path()),
        None => format!("GET {}", url.path()),
    }
}

impl GmailClient {
    async fn send_batch(
        &self,
        request_lines: &[String],
    ) -> Result<BTreeMap<usize, BatchPart>, GmailError> {
        let boundary = format!(
            "bolty_batch_{:016x}{:016x}",
            fastrand::u64(..),
            fastrand::u64(..)
        );
        let url = Url::parse(&self.endpoints.batch_url)
            .map_err(|e| GmailError::Decode(format!("invalid batch url: {e}")))?;
        let body = Body {
            content_type: format!("multipart/mixed; boundary={boundary}"),
            bytes: build_batch_body(&boundary, request_lines)
                .into_bytes()
                .into(),
        };
        let started = bolty_rt::Instant::now();
        let resp = self.execute(Method::POST, url, Some(body), 0).await?;
        tracing::debug!(
            items = request_lines.len(),
            kb = resp.body.len() / 1024,
            ms = started.elapsed().as_millis() as u64,
            "gmail batch"
        );
        let content_type = resp
            .headers
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        parse_batch_response(content_type, &String::from_utf8_lossy(&resp.body))
    }

    /// Batched GETs of API-relative URLs, aligned with `urls`. Rate-limited and 5xx items are
    /// retried in later rounds; the outer error covers failures of the batch request itself.
    pub(crate) async fn batch_get(
        &self,
        urls: &[Url],
        units_per_item: u32,
    ) -> Result<Vec<Result<String, GmailError>>, GmailError> {
        let lines: Vec<String> = urls.iter().map(request_line).collect();
        let mut results: Vec<Option<Result<String, GmailError>>> =
            (0..urls.len()).map(|_| None).collect();
        let mut pending: Vec<usize> = (0..urls.len()).collect();

        for attempt in 0..=MAX_RETRIES {
            if pending.is_empty() {
                break;
            }
            if attempt > 0 {
                bolty_rt::sleep(self.backoff(attempt - 1)).await;
            }
            let chunks: Vec<Vec<usize>> =
                pending.chunks(BATCH_SIZE).map(<[usize]>::to_vec).collect();
            let lines = &lines;
            let outcomes: Vec<_> = futures::stream::iter(chunks)
                .map(|chunk| async move {
                    let units = u32::try_from(chunk.len())
                        .unwrap_or(u32::MAX)
                        .saturating_mul(units_per_item);
                    self.limiter.acquire(units).await;
                    let chunk_lines: Vec<String> =
                        chunk.iter().map(|&i| lines[i].clone()).collect();
                    let parts = self.send_batch(&chunk_lines).await?;
                    Ok::<_, GmailError>((chunk, parts))
                })
                .buffer_unordered(BATCH_CONCURRENCY)
                .collect()
                .await;

            let mut retry = Vec::new();
            for outcome in outcomes {
                let (chunk, parts) = outcome?;
                for (item, &idx) in chunk.iter().enumerate() {
                    let result = match parts.get(&item) {
                        Some(p) if (200..300).contains(&p.status) => Ok(p.body.clone()),
                        Some(p) => {
                            Err(GmailError::from_response(p.status, None, p.body.as_bytes()))
                        }
                        None => Err(GmailError::Http {
                            status: 500,
                            reason: None,
                            message: "missing batch item".into(),
                        }),
                    };
                    if result.as_ref().is_err_and(GmailError::is_retryable) && attempt < MAX_RETRIES
                    {
                        retry.push(idx);
                    }
                    results[idx] = Some(result);
                }
            }
            if !retry.is_empty() {
                let statuses: BTreeMap<String, usize> =
                    retry.iter().fold(BTreeMap::new(), |mut acc, &i| {
                        if let Some(Err(e)) = &results[i] {
                            *acc.entry(e.to_string()).or_default() += 1;
                        }
                        acc
                    });
                tracing::warn!(attempt, items = retry.len(), ?statuses, "retrying batch items");
            }
            pending = retry;
            pending.sort_unstable();
        }

        Ok(results
            .into_iter()
            .map(|r| {
                r.unwrap_or_else(|| Err(GmailError::Decode("batch item not processed".into())))
            })
            .collect())
    }

    /// Fetches threads through the batch endpoint; `None` means Gmail returned 404.
    pub async fn batch_get_threads(
        &self,
        ids: &[String],
        format: ThreadFormat,
    ) -> Result<Vec<(String, Option<GmailThread>)>, GmailError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let urls = ids
            .iter()
            .map(|id| self.api_url(&["threads", id], &[("format", format.as_str())]))
            .collect::<Result<Vec<_>, _>>()?;
        let bodies = self.batch_get(&urls, cost::THREADS_GET).await?;
        let mut threads = Vec::with_capacity(ids.len());
        for (id, body) in ids.iter().zip(bodies) {
            match body {
                Ok(text) => match serde_json::from_str(&text) {
                    Ok(thread) => threads.push((id.clone(), Some(thread))),
                    // One thread we can't parse mustn't block the rest; it's left out, not deleted.
                    Err(e) => {
                        tracing::warn!(thread = %id, error = %e, "skipping undecodable thread")
                    }
                },
                Err(GmailError::NotFound) => threads.push((id.clone(), None)),
                Err(e) => return Err(e),
            }
        }
        Ok(threads)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CT: &str = "multipart/mixed; boundary=batch_8xYk2LmQ-pAAA";

    fn crlf(s: &str) -> String {
        s.replace('\n', "\r\n")
    }

    fn fixture() -> String {
        crlf(
            r#"
--batch_8xYk2LmQ-pAAA
Content-Type: application/http
Content-ID: <response-item-1>

HTTP/1.1 404 Not Found
Vary: Origin
Vary: X-Origin
Vary: Referer
Content-Type: application/json; charset=UTF-8

{
  "error": {
    "code": 404,
    "message": "Requested entity was not found.",
    "errors": [
      {
        "message": "Requested entity was not found.",
        "domain": "global",
        "reason": "notFound"
      }
    ],
    "status": "NOT_FOUND"
  }
}

--batch_8xYk2LmQ-pAAA
Content-Type: application/http
Content-ID: <response-item-0>

HTTP/1.1 200 OK
Content-Type: application/json; charset=UTF-8
Vary: Origin
Vary: X-Origin
Vary: Referer

{
  "id": "18c1f0a2b3d4e5f6",
  "historyId": "4821",
  "messages": [
    {
      "id": "18c1f0a2b3d4e5f6",
      "threadId": "18c1f0a2b3d4e5f6",
      "labelIds": ["INBOX", "UNREAD"],
      "snippet": "Hello\n\nworld"
    }
  ]
}

--batch_8xYk2LmQ-pAAA
Content-Type: application/http
Content-ID: <response-item-2>

HTTP/1.1 429 Too Many Requests
Content-Type: application/json; charset=UTF-8

{"error":{"code":429,"message":"Rate Limit Exceeded","errors":[{"reason":"rateLimitExceeded"}]}}

--batch_8xYk2LmQ-pAAA--
"#
            .trim_start(),
        )
    }

    #[test]
    fn parses_crlf_out_of_order_parts() {
        let parts = parse_batch_response(CT, &fixture()).unwrap();
        assert_eq!(parts.keys().copied().collect::<Vec<_>>(), vec![0, 1, 2]);
        assert_eq!(parts[&0].status, 200);
        let thread: GmailThread = serde_json::from_str(&parts[&0].body).unwrap();
        assert_eq!(thread.id, "18c1f0a2b3d4e5f6");
        assert_eq!(
            thread.messages[0].snippet.as_deref(),
            Some("Hello\n\nworld")
        );
        assert_eq!(parts[&1].status, 404);
        assert!(parts[&1].body.starts_with('{') && parts[&1].body.ends_with('}'));
        assert_eq!(parts[&2].status, 429);
    }

    #[test]
    fn parses_bare_lf_and_quoted_boundary() {
        let body = fixture().replace("\r\n", "\n");
        let parts =
            parse_batch_response("multipart/mixed; boundary=\"batch_8xYk2LmQ-pAAA\"", &body)
                .unwrap();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[&0].status, 200);
        assert!(parts[&0].body.contains("\"historyId\": \"4821\""));
    }

    #[test]
    fn body_with_blank_lines_is_preserved() {
        let body = crlf(
            "--b\nContent-Type: application/http\nContent-ID: <response-item-0>\n\nHTTP/1.1 200 OK\nContent-Type: text/plain\n\nline1\n\nline2\n--b--\n",
        );
        let parts = parse_batch_response("multipart/mixed; boundary=b", &body).unwrap();
        assert_eq!(parts[&0].body, "line1\r\n\r\nline2");
    }

    #[test]
    fn empty_body_and_missing_status_line() {
        let body = crlf(
            "--b\nContent-ID: <response-item-3>\n\nHTTP/1.1 204 No Content\n\n\n--b\nContent-ID: <response-item-4>\n\ngarbage\n--b--\n",
        );
        let parts = parse_batch_response("multipart/mixed; boundary=b", &body).unwrap();
        assert_eq!(
            parts[&3],
            BatchPart {
                status: 204,
                body: String::new()
            }
        );
        assert_eq!(parts[&4].status, 500);
    }

    #[test]
    fn missing_boundary_is_decode_error() {
        assert!(matches!(
            parse_batch_response("application/json", "x"),
            Err(GmailError::Decode(_))
        ));
    }

    #[test]
    fn builds_request_body() {
        let body = build_batch_body(
            "B",
            &[
                "GET /gmail/v1/users/me/threads/a?format=full".into(),
                "GET /x".into(),
            ],
        );
        assert_eq!(
            body,
            "--B\r\nContent-Type: application/http\r\nContent-ID: <item-0>\r\n\r\nGET /gmail/v1/users/me/threads/a?format=full\r\n\r\n\
             --B\r\nContent-Type: application/http\r\nContent-ID: <item-1>\r\n\r\nGET /x\r\n\r\n--B--\r\n"
        );
    }
}
