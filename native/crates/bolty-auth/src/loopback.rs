//! Native sign-in redirect: a one-shot HTTP listener on 127.0.0.1.

use std::net::Ipv4Addr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::google::{Callback, classify};
use crate::{AuthError, GoogleAuth, Grant};

const REDIRECT_PATH: &str = "/bolty-oauth2";

const MAX_REQUEST_HEAD: usize = 16 * 1024;
const CONNECTION_READ_TIMEOUT: Duration = Duration::from_secs(5);

/// Signs in with the system browser. `open_url` must launch it at the given URL.
pub async fn run_loopback_login(
    auth: &GoogleAuth,
    login_hint: Option<&str>,
    open_url: impl FnOnce(Url) -> Result<(), String>,
    timeout: Duration,
    cancel: CancellationToken,
) -> Result<Grant, AuthError> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|e| AuthError::OAuth(format!("cannot bind loopback listener: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| AuthError::OAuth(e.to_string()))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}{REDIRECT_PATH}");
    let authorize = |url: Url| async move {
        let state = url
            .query_pairs()
            .find(|(k, _)| k == "state")
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default();
        open_url(url).map_err(AuthError::OAuth)?;
        wait_for_callback(&listener, &format!("http://127.0.0.1:{port}"), &state).await
    };
    auth.sign_in_with_code(&redirect_uri, login_hint, authorize, timeout, cancel)
        .await
}

async fn wait_for_callback(
    listener: &TcpListener,
    base: &str,
    state: &str,
) -> Result<Url, AuthError> {
    let (tx, mut rx) = mpsc::channel(1);
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _) = accepted
                    .map_err(|e| AuthError::OAuth(format!("loopback accept failed: {e}")))?;
                let tx = tx.clone();
                let (base, state) = (base.to_owned(), state.to_owned());
                connections.spawn(async move {
                    if let Some(callback) = handle_connection(stream, &base, &state).await {
                        let _ = tx.send(callback).await;
                    }
                });
            }
            Some(callback) = rx.recv() => return Ok(callback),
        }
    }
}

/// `Some` once the callback is conclusive; `None` for stray requests that keep the wait going.
async fn handle_connection(mut stream: TcpStream, base: &str, state: &str) -> Option<Url> {
    let head = tokio::time::timeout(CONNECTION_READ_TIMEOUT, read_request_head(&mut stream))
        .await
        .ok()
        .flatten()?;
    let Some(callback) = callback_url(&head, base) else {
        let _ = write_response(&mut stream, 404, None).await;
        return None;
    };
    let (status, page, conclusive) = match classify(&callback, state) {
        Callback::Invalid => (400, Page::Failure, false),
        Callback::Failed(_) => (400, Page::Failure, true),
        Callback::Params(_) => (200, Page::Success, true),
    };
    let _ = write_response(&mut stream, status, Some(page)).await;
    conclusive.then_some(callback)
}

fn callback_url(request_line: &str, base: &str) -> Option<Url> {
    let mut parts = request_line.split_whitespace();
    let (Some("GET"), Some(target)) = (parts.next(), parts.next()) else {
        return None;
    };
    let url = Url::parse(&format!("{base}{target}")).ok()?;
    (url.path() == REDIRECT_PATH).then_some(url)
}

async fn read_request_head(stream: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    while !buf.windows(2).any(|w| w == b"\r\n") {
        if buf.len() > MAX_REQUEST_HEAD {
            return None;
        }
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let line_end = buf.windows(2).position(|w| w == b"\r\n")?;
    String::from_utf8(buf[..line_end].to_vec()).ok()
}

#[derive(Clone, Copy)]
enum Page {
    Success,
    Failure,
}

async fn write_response(
    stream: &mut TcpStream,
    status: u16,
    page: Option<Page>,
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        _ => "Not Found",
    };
    let body = match page {
        Some(Page::Success) => page_html(
            "Signed in to Bolty",
            "You can close this tab and return to the app.",
        ),
        Some(Page::Failure) => page_html("Sign-in failed", "Return to Bolty and try again."),
        None => String::new(),
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await
}

fn page_html(title: &str, detail: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Bolty</title>\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><style>\
:root{{color-scheme:light dark}}\
body{{margin:0;min-height:100vh;display:grid;place-items:center;font:16px/1.5 -apple-system,BlinkMacSystemFont,\"Segoe UI\",system-ui,sans-serif;background:#f6f6f4;color:#1c1c1a}}\
main{{text-align:center;padding:2rem}}h1{{font-size:1.25rem;font-weight:600;margin:0 0 .5rem}}p{{margin:0;color:#6b6b66}}\
@media(prefers-color-scheme:dark){{body{{background:#161615;color:#f1f1ee}}p{{color:#9a9a94}}}}\
</style></head><body><main><h1>{title}</h1><p>{detail}</p></main></body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_url_filters_requests() {
        let base = "http://127.0.0.1:5000";
        let ok = callback_url("GET /bolty-oauth2?code=4%2Fabc&state=s1 HTTP/1.1", base).unwrap();
        assert!(matches!(classify(&ok, "s1"), Callback::Params(_)));
        assert!(callback_url("GET /favicon.ico HTTP/1.1", base).is_none());
        assert!(callback_url("POST /bolty-oauth2?code=x&state=s1 HTTP/1.1", base).is_none());
    }
}
