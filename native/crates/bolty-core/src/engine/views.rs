//! View tracking: a picture in sent mail whose loads the relay counts. The relay gets a hash of
//! the picture's token, never which mail it is in.

use std::sync::Arc;
use std::time::Duration;

use bolty_model::events::CoreEvent;
use tracing::{info, warn};

use super::Inner;
use super::account::AccountCtx;
use crate::error::CoreResult;
use crate::store::{meta, views};

/// A send doesn't wait longer than this on the relay; it goes out untracked instead.
const TRACK_TIMEOUT: Duration = Duration::from_secs(4);

fn cursor_key(account_id: &str) -> String {
    format!("views_cursor:{account_id}")
}

/// The picture for a message about to go out, or None with tracking off or unavailable.
pub(super) async fn track(inner: &Arc<Inner>, ctx: &AccountCtx) -> Option<String> {
    if !inner.db.read(meta::settings).await.ok()?.track_opens {
        return None;
    }
    let (relay, device) = (inner.relay.as_ref()?, ctx.device()?);
    let token = uuid::Uuid::new_v4().simple().to_string();
    let hash = views::token_hash(&token);
    match bolty_rt::timeout(TRACK_TIMEOUT, relay.track(&device, &hash)).await {
        Ok(Ok(())) => Some(relay.pixel_url(&token)),
        Ok(Err(e)) => {
            warn!(account = %ctx.id, error = %e, "sending without view tracking");
            None
        }
        Err(_) => {
            warn!(account = %ctx.id, "relay timed out; sending without view tracking");
            None
        }
    }
}

/// Brings in views since the last check.
pub(super) async fn pull(inner: &Arc<Inner>, ctx: &AccountCtx) -> CoreResult<()> {
    let (Some(relay), Some(device)) = (&inner.relay, ctx.device()) else {
        return Ok(());
    };
    let key = cursor_key(&ctx.id);
    let (settings, stored): (_, Option<i64>) = inner
        .db
        .read({
            let key = key.clone();
            move |c| Ok((meta::settings(c)?, meta::kv_get(c, &key)?))
        })
        .await?;
    // Turned off, mail tracked before still reports.
    if !settings.track_opens && stored.is_none() {
        return Ok(());
    }
    let mut cursor = stored.unwrap_or(0);
    loop {
        let page = relay.opens(&device, cursor).await?;
        let seen = page.opens.len();
        let next = page.cursor;
        let (account_id, key) = (ctx.id.clone(), key.clone());
        let mut threads: Vec<String> = inner
            .db
            .write(move |tx| {
                let mut threads = Vec::new();
                for open in &page.opens {
                    threads.extend(views::record(
                        tx,
                        &account_id,
                        &open.token_hash,
                        open.at * 1000,
                    )?);
                }
                meta::kv_set(tx, &key, &next)?;
                Ok(threads)
            })
            .await?;
        threads.sort();
        threads.dedup();
        if !threads.is_empty() {
            info!(account = %ctx.id, threads = threads.len(), "mail viewed");
            inner.emit(CoreEvent::ThreadsChanged {
                account_id: ctx.id.clone(),
                thread_ids: threads,
            });
        }
        if seen == 0 || next <= cursor {
            return Ok(());
        }
        cursor = next;
    }
}

pub(super) async fn pull_quietly(inner: &Arc<Inner>, ctx: &AccountCtx) {
    match bolty_rt::timeout(Duration::from_secs(30), pull(inner, ctx)).await {
        Ok(Err(e)) => warn!(account = %ctx.id, error = %e, "views not fetched"),
        Err(_) => warn!(account = %ctx.id, "fetching views timed out"),
        Ok(Ok(())) => {}
    }
}
