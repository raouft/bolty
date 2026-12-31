//! The loopback HTTP listener: token check, Host and Origin rules, start and stop.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, CONNECTION, HeaderValue, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::serve::ListenerExt;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::mail::Mail;
use crate::server::MailServer;

const MAX_BODY_BYTES: usize = 1024 * 1024;
const STOP_TIMEOUT: Duration = Duration::from_secs(3);

/// What clients may do right now. Read on every request, so changes apply at once.
#[derive(Default)]
pub struct Access {
    /// None refuses everyone.
    token: RwLock<Option<String>>,
    allow_send: AtomicBool,
}

impl Access {
    pub fn set_token(&self, token: Option<String>) {
        *self.token.write().unwrap() = token;
    }

    pub fn set_allow_send(&self, allow: bool) {
        self.allow_send.store(allow, Ordering::SeqCst);
    }

    pub fn allow_send(&self) -> bool {
        self.allow_send.load(Ordering::SeqCst)
    }

    fn admits(&self, headers: &HeaderMap) -> bool {
        let mut values = headers.get_all(AUTHORIZATION).iter();
        let (Some(value), None) = (values.next(), values.next()) else {
            return false;
        };
        let Some((scheme, given)) = value.to_str().ok().and_then(|v| v.split_once(' ')) else {
            return false;
        };
        let token = self.token.read().unwrap();
        scheme.eq_ignore_ascii_case("bearer")
            && token
                .as_ref()
                .is_some_and(|t| t.as_bytes().ct_eq(given.trim().as_bytes()).into())
    }
}

pub struct Running {
    pub port: u16,
    cancel: CancellationToken,
    task: JoinHandle<()>,
}

impl Running {
    /// Lets requests in progress finish, but not for long.
    pub async fn stop(mut self) {
        self.cancel.cancel();
        if tokio::time::timeout(STOP_TIMEOUT, &mut self.task)
            .await
            .is_err()
        {
            self.task.abort();
            let _ = self.task.await;
        }
    }
}

pub fn url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

pub fn serve(listener: TcpListener, mail: Mail, access: Arc<Access>) -> io::Result<Running> {
    let port = listener.local_addr()?.port();
    let cancel = CancellationToken::new();
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_max_request_body_bytes(MAX_BODY_BYTES)
        // A page that rebinds its own name to 127.0.0.1 still sends that name as Host.
        .with_allowed_hosts([format!("127.0.0.1:{port}"), format!("localhost:{port}")])
        // Only browsers send Origin, and no web page has business here.
        .enforce_origin_validation();
    let service = {
        let access = access.clone();
        StreamableHttpService::new(
            move || Ok(MailServer::new(mail.clone(), access.clone())),
            Arc::new(NeverSessionManager::default()),
            config,
        )
    };
    let app = Router::new()
        .route_service("/mcp", service)
        .fallback(|| async { (StatusCode::NOT_FOUND, "The MCP endpoint is /mcp.\n") })
        .layer(middleware::from_fn_with_state(access, authorize));
    let listener = listener.tap_io(|stream| {
        let _ = stream.set_nodelay(true);
    });
    let stopped = cancel.clone().cancelled_owned();
    let task = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app)
            .with_graceful_shutdown(stopped)
            .await
        {
            tracing::warn!(error = %e, "MCP server failed");
        }
    });
    Ok(Running { port, cancel, task })
}

async fn authorize(
    State(access): State<Arc<Access>>,
    mut request: Request,
    next: Next,
) -> Response {
    // A connection whose request body goes unread is dropped after the answer. Say so, or the
    // client may send its next request on it and lose that one.
    if !access.admits(request.headers()) {
        return (
            StatusCode::UNAUTHORIZED,
            [(WWW_AUTHENTICATE, "Bearer"), (CONNECTION, "close")],
            "Missing or wrong token. Copy the current connection details from Bolty's settings.\n",
        )
            .into_response();
    }
    // rmcp hands the headers on to handlers and trace logs.
    request.headers_mut().remove(AUTHORIZATION);
    let mut response = next.run(request).await;
    if response.status() == StatusCode::PAYLOAD_TOO_LARGE {
        response
            .headers_mut()
            .insert(CONNECTION, HeaderValue::from_static("close"));
    }
    response
}
