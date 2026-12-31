use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use futures::{Stream, StreamExt as _};
use rand::Rng as _;
use reqwest::header::ACCEPT;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use crate::error::from_error_response;
use crate::{DeviceToken, RelayClient, RelayError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayEvent {
    Connected,
    /// Something changed in the mailbox (also sent on every connect): sync with Gmail.
    Check,
    Disconnected {
        error: Option<String>,
    },
    /// Terminal: the device token was rejected; the stream ends after this event.
    Unauthorized,
}

#[derive(Debug, Clone)]
pub struct SseConfig {
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
    /// Server keepalive is 25 s; silence beyond this means a dead connection.
    pub idle_timeout: Duration,
}

impl Default for SseConfig {
    fn default() -> Self {
        Self {
            initial_backoff: Duration::from_secs(1),
            max_backoff: Duration::from_secs(60),
            idle_timeout: Duration::from_secs(75),
        }
    }
}

/// Live `/events` subscription for one device. Dropping the handle stops it.
pub struct SseHandle {
    rx: mpsc::Receiver<RelayEvent>,
    kick: Arc<Notify>,
    cancel: CancellationToken,
}

impl SseHandle {
    pub async fn recv(&mut self) -> Option<RelayEvent> {
        self.rx.recv().await
    }

    /// Drops the current connection and reconnects immediately with reset backoff.
    pub fn kick(&self) {
        self.kick.notify_one();
    }
}

impl Stream for SseHandle {
    type Item = RelayEvent;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<RelayEvent>> {
        self.rx.poll_recv(cx)
    }
}

impl Drop for SseHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub fn subscribe(client: RelayClient, device: DeviceToken) -> SseHandle {
    subscribe_with_config(client, device, SseConfig::default())
}

pub fn subscribe_with_config(
    client: RelayClient,
    device: DeviceToken,
    config: SseConfig,
) -> SseHandle {
    let (tx, rx) = mpsc::channel(64);
    let kick = Arc::new(Notify::new());
    let cancel = CancellationToken::new();
    let task = Task {
        client,
        device,
        config,
        tx,
        kick: kick.clone(),
        cancel: cancel.clone(),
    };
    bolty_rt::spawn(task.run());
    SseHandle { rx, kick, cancel }
}

struct Task {
    client: RelayClient,
    device: DeviceToken,
    config: SseConfig,
    tx: mpsc::Sender<RelayEvent>,
    kick: Arc<Notify>,
    cancel: CancellationToken,
}

enum Outcome {
    Ended {
        error: Option<String>,
        connected: bool,
    },
    Unauthorized,
}

impl Task {
    async fn run(self) {
        let mut backoff = self.config.initial_backoff;
        loop {
            let outcome = tokio::select! {
                biased;
                () = self.cancel.cancelled() => return,
                () = self.kick.notified() => {
                    backoff = self.config.initial_backoff;
                    self.emit(RelayEvent::Disconnected { error: None }).await;
                    continue;
                }
                outcome = self.connect_and_read() => outcome,
            };

            let error = match outcome {
                Outcome::Unauthorized => {
                    self.emit(RelayEvent::Unauthorized).await;
                    return;
                }
                Outcome::Ended { error, connected } => {
                    if connected {
                        backoff = self.config.initial_backoff;
                    }
                    error
                }
            };
            tracing::debug!(?error, "relay stream disconnected");
            self.emit(RelayEvent::Disconnected { error }).await;

            let delay = backoff.mul_f64(rand::rng().random_range(0.85..1.15));
            backoff = (backoff * 2).min(self.config.max_backoff);
            tokio::select! {
                biased;
                () = self.cancel.cancelled() => return,
                () = self.kick.notified() => backoff = self.config.initial_backoff,
                () = bolty_rt::sleep(delay) => {}
            }
        }
    }

    async fn emit(&self, event: RelayEvent) {
        tokio::select! {
            () = self.cancel.cancelled() => {}
            _ = self.tx.send(event) => {}
        }
    }

    async fn connect_and_read(&self) -> Outcome {
        let idle = self.config.idle_timeout;
        let request = self
            .client
            .http()
            .get(self.client.endpoint("/events"))
            .bearer_auth(self.device.expose())
            .header(ACCEPT, "text/event-stream");

        let response = match bolty_rt::timeout(idle, request.send()).await {
            Err(_) => return ended("timed out waiting for response headers", false),
            Ok(Err(e)) => return ended(e.to_string(), false),
            Ok(Ok(response)) => response,
        };
        if !response.status().is_success() {
            return match from_error_response(response).await {
                RelayError::Unauthorized => Outcome::Unauthorized,
                error => ended(error.to_string(), false),
            };
        }

        self.emit(RelayEvent::Connected).await;
        let mut body = response.bytes_stream();
        let mut parser = SseParser::default();
        loop {
            match bolty_rt::timeout(idle, body.next()).await {
                Err(_) => return ended("no data received before idle timeout", true),
                Ok(None) => {
                    return Outcome::Ended {
                        error: None,
                        connected: true,
                    };
                }
                Ok(Some(Err(e))) => return ended(e.to_string(), true),
                Ok(Some(Ok(chunk))) => {
                    for raw in parser.push(&chunk) {
                        if raw.event.as_deref() == Some("check") {
                            self.emit(RelayEvent::Check).await;
                        }
                    }
                }
            }
        }
    }
}

fn ended(error: impl Into<String>, connected: bool) -> Outcome {
    Outcome::Ended {
        error: Some(error.into()),
        connected,
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RawEvent {
    pub event: Option<String>,
    pub data: String,
}

/// Incremental parser for the `text/event-stream` wire format.
#[derive(Default)]
pub(crate) struct SseParser {
    buf: Vec<u8>,
    event: Option<String>,
    data: Vec<String>,
    skip_lf: bool,
}

impl SseParser {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<RawEvent> {
        let mut events = Vec::new();
        for &byte in chunk {
            match byte {
                b'\n' if self.skip_lf => self.skip_lf = false,
                b'\n' | b'\r' => {
                    self.skip_lf = byte == b'\r';
                    let line = std::mem::take(&mut self.buf);
                    if let Some(event) = self.line(&String::from_utf8_lossy(&line)) {
                        events.push(event);
                    }
                }
                _ => {
                    self.skip_lf = false;
                    self.buf.push(byte);
                }
            }
        }
        events
    }

    fn line(&mut self, line: &str) -> Option<RawEvent> {
        if line.is_empty() {
            let event = self.event.take();
            if self.data.is_empty() {
                return None;
            }
            return Some(RawEvent {
                event,
                data: std::mem::take(&mut self.data).join("\n"),
            });
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.event = Some(value.to_owned()),
            "data" => self.data.push(value.to_owned()),
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(input: &str) -> Vec<RawEvent> {
        SseParser::default().push(input.as_bytes())
    }

    #[test]
    fn multi_line_data_comments_and_crlf() {
        let events =
            parse(": keepalive\r\n\r\nevent: sync.changes\r\ndata: {\"a\":\r\ndata: 1}\r\n\r\n");
        assert_eq!(
            events,
            vec![RawEvent {
                event: Some("sync.changes".into()),
                data: "{\"a\":\n1}".into()
            }]
        );
    }

    #[test]
    fn lone_cr_and_no_space_after_colon() {
        let events = parse("data:x\rdata:y\r\r");
        assert_eq!(events[0].data, "x\ny");
    }

    #[test]
    fn split_across_chunks_including_crlf_boundary() {
        let mut parser = SseParser::default();
        let mut events = Vec::new();
        for byte in "event: check\r\ndata: {}\r\n\r\n".as_bytes() {
            events.extend(parser.push(std::slice::from_ref(byte)));
        }
        assert_eq!(
            events,
            vec![RawEvent {
                event: Some("check".into()),
                data: "{}".into()
            }]
        );
    }

    #[test]
    fn blank_lines_without_data_emit_nothing_and_clear_event_name() {
        let events = parse("event: x\n\n\n\ndata: 1\n\n");
        assert_eq!(
            events,
            vec![RawEvent {
                event: None,
                data: "1".into()
            }]
        );
    }
}
