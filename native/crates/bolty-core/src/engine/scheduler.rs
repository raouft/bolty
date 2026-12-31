use std::sync::Arc;
use std::time::Duration;

use super::{Engine, Inner, now_ms};

const MAX_SLEEP: Duration = Duration::from_secs(60);

/// Wakes for scheduled sends, snoozes and queue retries; the host also nudges it on wake from sleep.
pub async fn run(inner: Arc<Inner>) {
    let engine = Engine {
        inner: inner.clone(),
    };
    super::send::recover_interrupted_sends(&inner).await;
    super::compose::drop_empty_drafts(&inner).await;
    loop {
        let next = super::compose::run_due(&inner, &engine).await;
        let sleep = next
            .map(|t| Duration::from_millis((t - now_ms()).clamp(250, MAX_SLEEP.as_millis() as i64) as u64))
            .unwrap_or(MAX_SLEEP);
        tokio::select! {
            _ = bolty_rt::sleep(sleep) => {}
            _ = inner.scheduler_wake.notified() => {}
        }
    }
}
