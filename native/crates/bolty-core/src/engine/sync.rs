use std::sync::Arc;
use std::time::Duration;

use std::collections::HashSet;

use bolty_gmail::{GmailError, GmailThread, ThreadFormat, TokenSource as _};
use bolty_model::events::CoreEvent;
use bolty_model::gmail::{normalize_label, normalize_thread};
use bolty_model::{BootstrapPhase, BootstrapProgress, SyncStatus};
use bolty_relay_client::sse::{self, RelayEvent, SseHandle};
use bolty_relay_client::{DeviceToken, RelayError};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use super::account::{AccountCtx, device_key};
use super::{Inner, now_ms};
use crate::error::{CoreError, CoreResult};
use crate::store::{meta, threads};

/// Large enough that a new account's first page (unread + newest) is one round of batches.
const HYDRATE_CHUNK: usize = 100;
const INBOX_WINDOW: u32 = 100;
/// A new account's first sync lists this much of the inbox and fetches what fits in
/// `FIRST_SYNC_BUDGET`, unread first; backfill brings in the rest.
const FIRST_SYNC_WINDOW: u32 = 300;
/// The loading screen waits on the first sync; a chunk started before this ends about a second later.
const FIRST_SYNC_BUDGET: Duration = Duration::from_secs(4);
/// One batch, so the first threads land before anything else is fetched.
const FIRST_SYNC_CHUNK: usize = 25;
const ENSURE_MAX_HYDRATE: usize = 100;
/// Safety net for missed relay pushes; a history check costs 2 quota units, so once a minute is cheap.
/// Relay calls run inside the account loop; one that hangs would stop the account syncing.
const RELAY_TIMEOUT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_secs(60);
/// Gmail watches lapse after 7 days; renewing daily leaves room for a few missed days.
const WATCH_RENEWAL: Duration = Duration::from_secs(24 * 3600);
const METADATA_TTL_MS: i64 = 15 * 60 * 1000;
const COUNTS_MIN_INTERVAL: Duration = Duration::from_secs(30);
const BACKFILL_PAGE: u32 = 50;
const BACKFILL_PAUSE: Duration = Duration::from_millis(500);
const SYSTEM_COUNT_LABELS: &[&str] = &["INBOX", "STARRED", "SENT", "DRAFT", "SPAM", "TRASH"];

/// Gmail list parameters for a Bolty mailbox id.
fn gmail_listing(
    mailbox: &str,
    labels: &[bolty_model::Label],
) -> Option<(Vec<String>, Option<&'static str>)> {
    let label = |id: &str| Some((vec![id.to_string()], None));
    match mailbox {
        "inbox" => label("INBOX"),
        "starred" => label("STARRED"),
        "sent" => label("SENT"),
        "drafts" => label("DRAFT"),
        "spam" => label("SPAM"),
        "trash" => label("TRASH"),
        "archive" => Some((vec![], Some("-label:INBOX -label:SPAM -label:TRASH"))),
        "all" => Some((vec![], None)),
        "snoozed" => None,
        other => match other.strip_prefix(bolty_model::LABEL_MAILBOX_PREFIX) {
            Some(name) => labels
                .iter()
                .find(|l| l.name.eq_ignore_ascii_case(name))
                .map(|l| (vec![l.id.clone()], None)),
            None => Some((vec![other.to_string()], None)),
        },
    }
}

pub async fn run_account(inner: Arc<Inner>, ctx: Arc<AccountCtx>) {
    let mut delay = Duration::from_secs(2);
    while let Err(e) = startup(&inner, &ctx).await {
        warn!(account = %ctx.id, error = %e, "startup sync failed");
        inner.update_live(&ctx, |l| {
            l.status = Some(SyncStatus::Error);
            l.last_error = Some(e.to_string());
            l.bootstrap = None;
        });
        tokio::select! {
            _ = bolty_rt::sleep(delay) => {}
            _ = ctx.kick.notified() => {}
        }
        delay = (delay * 2).min(Duration::from_secs(120));
    }
    pull_drafts(&inner, &ctx).await;
    let backfill = bolty_rt::spawn(backfill(inner.clone(), ctx.clone()));
    ctx.tasks.lock().unwrap().push(backfill);

    let mut events = connect_relay(&inner, &ctx).await;
    let mut renew = bolty_rt::interval(WATCH_RENEWAL);
    let mut poll = bolty_rt::interval(POLL_INTERVAL);
    poll.tick().await;
    loop {
        tokio::select! {
            event = next_event(&mut events) => match event {
                Some(RelayEvent::Connected) => inner.update_live(&ctx, |l| l.live = true),
                Some(RelayEvent::Disconnected { .. }) => inner.update_live(&ctx, |l| l.live = false),
                Some(RelayEvent::Check) => {
                    info!(account = %ctx.id, "relay check");
                    report(&inner, &ctx, catch_up(&inner, &ctx).await);
                    super::views::pull_quietly(&inner, &ctx).await;
                }
                Some(RelayEvent::Unauthorized) => {
                    inner.update_live(&ctx, |l| l.live = false);
                    forget_device(&inner, &ctx);
                    events = connect_relay(&inner, &ctx).await;
                }
                None => {
                    inner.update_live(&ctx, |l| l.live = false);
                    events = connect_relay(&inner, &ctx).await;
                }
            },
            _ = renew.tick() => {
                match bolty_rt::timeout(RELAY_TIMEOUT, renew_watch(&inner, &ctx)).await {
                    Ok(Err(e)) => warn!(account = %ctx.id, error = %e, "watch renewal failed"),
                    Err(_) => warn!(account = %ctx.id, "watch renewal timed out"),
                    Ok(Ok(())) => {}
                }
            }
            _ = poll.tick() => {
                if events.is_none() {
                    events = connect_relay(&inner, &ctx).await;
                }
                report(&inner, &ctx, catch_up(&inner, &ctx).await);
                if let Err(e) = freshen_inbox(&inner, &ctx).await {
                    warn!(account = %ctx.id, error = %e, "inbox refresh failed");
                }
                pull_drafts(&inner, &ctx).await;
                refresh_quietly(&inner, &ctx).await;
                super::views::pull_quietly(&inner, &ctx).await;
            }
            _ = ctx.kick.notified() => {
                match &events {
                    Some(handle) => handle.kick(),
                    None => events = connect_relay(&inner, &ctx).await,
                }
                report(&inner, &ctx, catch_up(&inner, &ctx).await);
                if let Err(e) = freshen_inbox(&inner, &ctx).await {
                    warn!(account = %ctx.id, error = %e, "inbox refresh failed");
                }
                pull_drafts(&inner, &ctx).await;
                refresh_quietly(&inner, &ctx).await;
                super::views::pull_quietly(&inner, &ctx).await;
            }
        }
    }
}

async fn refresh_quietly(inner: &Arc<Inner>, ctx: &Arc<AccountCtx>) {
    if let Err(e) = refresh_metadata(inner, ctx, false).await {
        warn!(account = %ctx.id, error = %e, "metadata refresh failed");
    }
}

async fn next_event(events: &mut Option<SseHandle>) -> Option<RelayEvent> {
    match events {
        Some(handle) => handle.recv().await,
        None => std::future::pending().await,
    }
}

async fn connect_relay(inner: &Arc<Inner>, ctx: &Arc<AccountCtx>) -> Option<SseHandle> {
    let relay = inner.relay.as_ref()?;
    match bolty_rt::timeout(RELAY_TIMEOUT, ensure_device(inner, ctx)).await {
        Ok(Ok(device)) => Some(sse::subscribe(relay.clone(), device)),
        Ok(Err(e)) => {
            warn!(account = %ctx.id, error = %e, "relay registration failed");
            None
        }
        Err(_) => {
            warn!(account = %ctx.id, "relay registration timed out");
            None
        }
    }
}

/// Registers this device for the account's change pings, once.
async fn ensure_device(inner: &Arc<Inner>, ctx: &Arc<AccountCtx>) -> CoreResult<DeviceToken> {
    if let Some(device) = ctx.device() {
        return Ok(device);
    }
    let relay = inner
        .relay
        .as_ref()
        .ok_or_else(|| CoreError::Invalid("no relay configured".into()))?;
    let token = ctx.tokens.token(false).await?;
    let push_endpoint = inner.push_endpoint().await?;
    let device = relay.register(&token, push_endpoint.as_deref()).await?;
    inner
        .secrets
        .set(&device_key(&ctx.id), device.expose())
        .map_err(CoreError::Secrets)?;
    *ctx.device.lock().unwrap() = Some(device.clone());
    Ok(device)
}

fn forget_device(inner: &Inner, ctx: &AccountCtx) {
    ctx.device.lock().unwrap().take();
    if let Err(e) = inner.secrets.delete(&device_key(&ctx.id)) {
        warn!(account = %ctx.id, error = %e, "could not delete relay device key");
    }
}

/// Re-points Gmail's watch at the relay's topic and tells the relay this device is alive.
pub async fn renew_watch(inner: &Arc<Inner>, ctx: &Arc<AccountCtx>) -> CoreResult<()> {
    let Some(relay) = &inner.relay else {
        return Ok(());
    };
    let config = inner.relay_config().await?;
    ctx.gmail.watch(&config.gmail_topic).await?;
    if let Some(device) = ctx.device() {
        let push_endpoint = inner.push_endpoint().await?;
        match relay.update(&device, push_endpoint.as_deref()).await {
            Err(RelayError::Unauthorized) => forget_device(inner, ctx),
            result => result?,
        }
    }
    Ok(())
}

fn report(inner: &Inner, ctx: &AccountCtx, result: CoreResult<()>) {
    let error = result.err().map(|e| e.to_string());
    if let Some(error) = &error {
        warn!(account = %ctx.id, error, "sync failed");
    }
    inner.update_live(ctx, |l| {
        l.status = Some(if error.is_some() {
            SyncStatus::Error
        } else {
            SyncStatus::Idle
        });
        l.last_error = error;
    });
}

async fn startup(inner: &Arc<Inner>, ctx: &Arc<AccountCtx>) -> CoreResult<()> {
    info!(account = %ctx.id, "startup sync");
    let id = ctx.id.clone();
    let first_run = inner
        .db
        .read(move |c| Ok(threads::count_threads(c, &id)? == 0))
        .await?;
    let progress = |phase, completed| {
        first_run.then_some(BootstrapProgress {
            phase,
            completed,
            total: 3,
            detail: None,
        })
    };
    inner.update_live(ctx, |l| {
        l.status = Some(SyncStatus::Syncing);
        l.bootstrap = progress(BootstrapPhase::LoadingInbox, 2);
    });
    let id = ctx.id.clone();
    let has_cursor = inner
        .db
        .read(move |c| Ok(meta::get_sync(c, &id)?.history_id))
        .await?
        .is_some();
    let started = bolty_rt::Instant::now();
    // Mail doesn't need labels or counts to show, so it doesn't wait for them.
    let inbox = async {
        if has_cursor {
            freshen_inbox(inner, ctx).await
        } else {
            let _guard = ctx.sync_lock.lock().await;
            if first_run {
                resync(
                    inner,
                    ctx,
                    FIRST_SYNC_WINDOW,
                    Some(started + FIRST_SYNC_BUDGET),
                )
                .await
            } else {
                resync(inner, ctx, INBOX_WINDOW, None).await
            }
        }
    };
    let metadata = async {
        refresh_metadata(inner, ctx, first_run).await?;
        info!(account = %ctx.id, ms = started.elapsed().as_millis() as u64, "metadata synced");
        Ok(())
    };
    futures::future::try_join(metadata, inbox).await?;
    info!(account = %ctx.id, first_run, ms = started.elapsed().as_millis() as u64, "inbox ready");
    inner.update_live(ctx, |l| l.bootstrap = None);
    catch_up(inner, ctx).await
}

/// Labels, Gmail's authoritative counts and the profile.
pub async fn refresh_metadata(
    inner: &Arc<Inner>,
    ctx: &Arc<AccountCtx>,
    force: bool,
) -> CoreResult<()> {
    let key = meta::metadata_key(&ctx.id);
    let last: Option<i64> = inner
        .db
        .read({
            let key = key.clone();
            move |c| meta::kv_get(c, &key)
        })
        .await?;
    if !force && last.is_some_and(|t| now_ms() - t < METADATA_TTL_MS) {
        return Ok(());
    }
    let labels: Vec<_> = ctx
        .gmail
        .list_labels()
        .await?
        .iter()
        .map(|l| normalize_label(&ctx.id, l))
        .collect();
    let counts = fetch_counts(ctx).await;
    let profile = ctx.gmail.userinfo().await.ok();
    let account_id = ctx.id.clone();
    let now = now_ms();
    inner
        .db
        .write(move |tx| {
            meta::replace_labels(tx, &account_id, &labels)?;
            meta::set_label_counts(tx, &account_id, &counts)?;
            if let Some(p) = profile {
                meta::update_profile(
                    tx,
                    &account_id,
                    p.name.as_deref().unwrap_or(&p.email),
                    p.picture.as_deref(),
                )?;
            }
            meta::kv_set(tx, &key, &now)
        })
        .await?;
    inner.emit(CoreEvent::MailboxesChanged);
    inner.emit(CoreEvent::AccountsChanged);
    Ok(())
}

/// Gmail's authoritative counts; labels that fail to load are left out so their cached counts stay.
async fn fetch_counts(ctx: &Arc<AccountCtx>) -> Vec<meta::LabelCounts> {
    let details =
        futures::future::join_all(SYSTEM_COUNT_LABELS.iter().map(|id| ctx.gmail.get_label(id)))
            .await;
    let mut counts = Vec::new();
    for (id, detail) in SYSTEM_COUNT_LABELS.iter().zip(details) {
        match detail {
            Ok(detail) => counts.push(meta::LabelCounts {
                label_id: detail.id,
                unread: detail
                    .threads_unread
                    .or(detail.messages_unread)
                    .unwrap_or(0) as u32,
                total: detail.threads_total.or(detail.messages_total).unwrap_or(0) as u32,
            }),
            Err(e) => warn!(account = %ctx.id, label = id, error = %e, "label count fetch failed"),
        }
    }
    counts
}

/// Counts only, throttled: history changes can arrive in bursts.
async fn refresh_counts(inner: &Arc<Inner>, ctx: &Arc<AccountCtx>) {
    {
        let mut last = ctx.counts_at.lock().unwrap();
        if last.is_some_and(|t| t.elapsed() < COUNTS_MIN_INTERVAL) {
            return;
        }
        *last = Some(bolty_rt::Instant::now());
    }
    let counts = fetch_counts(ctx).await;
    let account_id = ctx.id.clone();
    match inner
        .db
        .write(move |tx| meta::set_label_counts(tx, &account_id, &counts))
        .await
    {
        Ok(()) => inner.emit(CoreEvent::MailboxesChanged),
        Err(e) => warn!(account = %ctx.id, error = %e, "could not store label counts"),
    }
}

async fn pull_drafts(inner: &Arc<Inner>, ctx: &Arc<AccountCtx>) {
    if let Err(e) = super::draft_sync::pull(inner, ctx).await {
        warn!(account = %ctx.id, error = %e, "draft pull failed");
    }
}

/// Fetches threads from Gmail and writes them; ids Gmail no longer has are deleted.
pub async fn hydrate(
    inner: &Arc<Inner>,
    ctx: &Arc<AccountCtx>,
    ids: &[String],
) -> CoreResult<Vec<String>> {
    let mut written = Vec::new();
    for chunk in ids.chunks(HYDRATE_CHUNK) {
        let started = bolty_rt::Instant::now();
        let fetched = ctx
            .gmail
            .batch_get_threads(chunk, ThreadFormat::Full)
            .await?;
        let fetched_at = bolty_rt::Instant::now();
        let account_id = ctx.id.clone();
        let now = now_ms();
        let ids = inner
            .db
            .write(move |tx| {
                let mut ids = Vec::with_capacity(fetched.len());
                let mut gone = Vec::new();
                let mut drafts_only = Vec::new();
                for (id, thread) in fetched {
                    let draft_only = |t: &GmailThread| {
                        t.messages
                            .iter()
                            .all(|m| m.label_ids.iter().any(|l| l == "DRAFT"))
                    };
                    match thread {
                        // Kept as a local draft (draft_sync), not a thread.
                        Some(t) if !t.messages.is_empty() && draft_only(&t) => {
                            drafts_only.push(id.clone())
                        }
                        Some(t) if !t.messages.is_empty() => {
                            let n = normalize_thread(&account_id, &t, now);
                            threads::upsert_thread(tx, &n.thread, &n.messages, now)?;
                            threads::set_thread_history_id(
                                tx,
                                &account_id,
                                &id,
                                n.history_id.as_deref(),
                            )?;
                        }
                        _ => gone.push(id.clone()),
                    }
                    ids.push(id);
                }
                if !gone.is_empty() {
                    warn!(account = %account_id, threads = ?gone, "listed threads gone from Gmail");
                }
                threads::delete_threads(tx, &account_id, &gone)?;
                threads::delete_threads(tx, &account_id, &drafts_only)?;
                Ok(ids)
            })
            .await?;
        info!(
            account = %ctx.id,
            threads = ids.len(),
            gmail_ms = (fetched_at - started).as_millis() as u64,
            store_ms = fetched_at.elapsed().as_millis() as u64,
            "hydrated"
        );
        inner.emit(CoreEvent::ThreadsChanged {
            account_id: ctx.id.clone(),
            thread_ids: ids.clone(),
        });
        written.extend(ids);
    }
    Ok(written)
}

/// Brings the newest inbox window in line with Gmail: fetch missing threads, and re-fetch
/// local inbox threads that fell out of the window (they were archived elsewhere).
pub async fn freshen_inbox(inner: &Arc<Inner>, ctx: &Arc<AccountCtx>) -> CoreResult<()> {
    let _guard = ctx.sync_lock.lock().await;
    freshen_inbox_locked(inner, ctx, false, INBOX_WINDOW, None).await
}

async fn freshen_inbox_locked(
    inner: &Arc<Inner>,
    ctx: &Arc<AccountCtx>,
    refetch_window: bool,
    window_size: u32,
    deadline: Option<bolty_rt::Instant>,
) -> CoreResult<()> {
    let inbox = ctx
        .gmail
        .list_thread_ids(&["INBOX"], None, window_size, None);
    let (inbox, unread) = if refetch_window {
        let unread = ctx
            .gmail
            .list_thread_ids(&["INBOX", "UNREAD"], None, window_size, None);
        let (inbox, unread) = futures::future::try_join(inbox, unread).await?;
        (inbox, unread.ids)
    } else {
        (inbox.await?, Vec::new())
    };
    let window = inbox.ids;
    let account_id = ctx.id.clone();
    let lookup = window.clone();
    let fetch = if refetch_window {
        // Unread first, including any older than the window: they're what the user is waiting on.
        let unread_set: HashSet<&String> = unread.iter().collect();
        let mut ids = unread.clone();
        ids.extend(lookup.into_iter().filter(|id| !unread_set.contains(id)));
        ids
    } else {
        // Anything Gmail changed that history didn't deliver (or we missed) is refetched here.
        let history_ids = inbox.history_ids;
        inner
            .db
            .read(move |c| threads::outdated_thread_ids(c, &account_id, &lookup, &history_ids))
            .await?
    };
    match deadline {
        Some(deadline) => hydrate_until(inner, ctx, &fetch, deadline).await?,
        None => {
            hydrate(inner, ctx, &fetch).await?;
        }
    }

    if window.len() < window_size as usize {
        // Gmail's whole inbox fits in the window: anything else local is stale.
        let account_id = ctx.id.clone();
        let stale: Vec<String> = inner
            .db
            .read(move |c| threads::thread_ids_with_label_since(c, &account_id, "INBOX", i64::MIN))
            .await?
            .into_iter()
            .filter(|id| !window.contains(id))
            .collect();
        hydrate(inner, ctx, &stale).await?;
    } else if let Some(oldest) = window.last().cloned() {
        let account_id = ctx.id.clone();
        let since = inner
            .db
            .read(move |c| {
                Ok(threads::get_summary(c, &account_id, &oldest)?.map(|t| t.last_message_at))
            })
            .await?;
        if let Some(since) = since {
            let account_id = ctx.id.clone();
            let stale: Vec<String> = inner
                .db
                .read(move |c| threads::thread_ids_with_label_since(c, &account_id, "INBOX", since))
                .await?
                .into_iter()
                .filter(|id| !window.contains(id))
                .collect();
            hydrate(inner, ctx, &stale).await?;
        }
    }
    let account_id = ctx.id.clone();
    let now = now_ms();
    inner
        .db
        .write(move |tx| meta::mark_synced(tx, &account_id, None, now))
        .await?;
    Ok(())
}

/// Takes the cursor before refetching so changes made meanwhile are replayed, not lost. The
/// inbox window is refetched whole since any of it may have changed; refetching every cached
/// thread would pull full bodies for the entire cache at once. The caller holds `sync_lock`.
/// Fetches in small chunks and waits on none past `deadline`; backfill fetches the rest.
async fn hydrate_until(
    inner: &Arc<Inner>,
    ctx: &Arc<AccountCtx>,
    ids: &[String],
    deadline: bolty_rt::Instant,
) -> CoreResult<()> {
    let mut fetched = 0;
    for chunk in ids.chunks(FIRST_SYNC_CHUNK) {
        if bolty_rt::Instant::now() >= deadline {
            info!(account = %ctx.id, fetched, deferred = ids.len() - fetched, "first sync budget reached");
            break;
        }
        // The first chunk always completes so the inbox never opens empty; a later one that is
        // slow or throttled is cut off at the deadline and left to backfill.
        if fetched == 0 {
            hydrate(inner, ctx, chunk).await?;
        } else {
            let left = deadline.saturating_duration_since(bolty_rt::Instant::now());
            match bolty_rt::timeout(left, hydrate(inner, ctx, chunk)).await {
                Ok(result) => result.map(|_| ())?,
                Err(_) => {
                    info!(account = %ctx.id, fetched, deferred = ids.len() - fetched, "first sync budget reached mid-chunk");
                    break;
                }
            }
        }
        fetched += chunk.len();
    }
    Ok(())
}

async fn resync(
    inner: &Arc<Inner>,
    ctx: &Arc<AccountCtx>,
    window_size: u32,
    deadline: Option<bolty_rt::Instant>,
) -> CoreResult<()> {
    let (profile, ()) = futures::future::try_join(
        async { Ok(ctx.gmail.get_profile().await?) },
        freshen_inbox_locked(inner, ctx, true, window_size, deadline),
    )
    .await?;
    let account_id = ctx.id.clone();
    let now = now_ms();
    inner
        .db
        .write(move |tx| meta::mark_synced(tx, &account_id, Some(&profile.history_id), now))
        .await?;
    Ok(())
}

/// Applies Gmail history since the stored cursor; an expired cursor falls back to `resync`.
pub async fn catch_up(inner: &Arc<Inner>, ctx: &Arc<AccountCtx>) -> CoreResult<()> {
    let _guard = ctx.sync_lock.lock().await;
    let id = ctx.id.clone();
    let Some(cursor) = inner
        .db
        .read(move |c| Ok(meta::get_sync(c, &id)?.history_id))
        .await?
    else {
        return resync(inner, ctx, INBOX_WINDOW, None).await;
    };
    let (mut changed, mut seen, mut arrived) = (Vec::new(), HashSet::new(), Vec::new());
    let mut latest = cursor.clone();
    let mut page_token = None;
    let mut drafts_touched = false;
    loop {
        let page = match ctx.gmail.list_history(&cursor, page_token.as_deref()).await {
            Err(GmailError::NotFound) => {
                warn!(account = %ctx.id, "history cursor expired; resyncing");
                return resync(inner, ctx, INBOX_WINDOW, None).await;
            }
            result => result?,
        };
        drafts_touched |= page.history.iter().any(|r| {
            r.messages_added
                .iter()
                .chain(&r.messages_deleted)
                .any(|m| m.message.label_ids.iter().any(|l| l == "DRAFT"))
        });
        changed.extend(
            page.changed_thread_ids()
                .into_iter()
                .filter(|id| seen.insert(id.clone())),
        );
        arrived.extend(
            page.history
                .iter()
                .flat_map(|r| &r.messages_added)
                .filter(|m| m.message.label_ids.iter().any(|l| l == "INBOX"))
                .map(|m| m.message.thread_id.clone()),
        );
        if let Some(history_id) = page.history_id {
            latest = history_id;
        }
        match page.next_page_token {
            Some(token) => page_token = Some(token),
            None => break,
        }
    }
    arrived.sort();
    arrived.dedup();
    if !changed.is_empty() {
        info!(account = %ctx.id, changed = changed.len(), arrived = arrived.len(), "applying history");
        inner.update_live(ctx, |l| l.status = Some(SyncStatus::Syncing));
        hydrate(inner, ctx, &changed).await?;
    }
    let account_id = ctx.id.clone();
    let now = now_ms();
    inner
        .db
        .write(move |tx| meta::mark_synced(tx, &account_id, Some(&latest), now))
        .await?;
    if drafts_touched {
        pull_drafts(inner, ctx).await;
    }
    if changed.is_empty() {
        return Ok(());
    }
    notify_new_mail(inner, ctx, &arrived).await;
    inner.emit(CoreEvent::MailboxesChanged);
    inner.emit(CoreEvent::AccountsChanged);
    refresh_counts(inner, ctx).await;
    Ok(())
}

async fn notify_new_mail(inner: &Arc<Inner>, ctx: &Arc<AccountCtx>, ids: &[String]) {
    let account_id = ctx.id.clone();
    let ids = ids.to_vec();
    let since = now_ms() - 10 * 60 * 1000;
    let fresh = match inner
        .db
        .read(move |c| {
            let mut out = Vec::new();
            for id in &ids {
                if let Some(t) = threads::get_summary(c, &account_id, id)?
                    && t.unread
                    && !t.archived
                    && !t.muted
                    && !t.spam
                    && t.last_message_at > since
                {
                    out.push(t);
                }
            }
            Ok(out)
        })
        .await
    {
        Ok(fresh) => fresh,
        Err(e) => {
            warn!(account = %ctx.id, error = %e, "could not read new mail for notifications");
            return;
        }
    };
    for t in fresh {
        inner.emit(CoreEvent::NewMail {
            account_id: t.account_id,
            thread_id: t.id,
            from: t.participants.last().cloned().unwrap_or_default(),
            subject: t.subject,
            snippet: t.snippet,
        });
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct BackfillState {
    mailbox_index: usize,
    page_token: Option<String>,
    hydrated: u32,
    done: bool,
}

const BACKFILL_ORDER: &[&str] = &["inbox", "sent", "starred", "all"];

/// Slowly fills the local cache so search and browsing work offline.
/// Fetches mail stored by an older version of Bolty again, so fixes to how it's read reach it.
async fn refresh_stale(inner: &Arc<Inner>, ctx: &Arc<AccountCtx>) {
    let account_id = ctx.id.clone();
    let stale = inner
        .db
        .read(move |c| threads::stale_thread_ids(c, &account_id))
        .await
        .unwrap_or_default();
    for chunk in stale.chunks(BACKFILL_PAGE as usize) {
        while let Err(e) = {
            let _guard = ctx.sync_lock.lock().await;
            hydrate(inner, ctx, chunk).await
        } {
            warn!(account = %ctx.id, error = %e, "refreshing stored mail failed");
            bolty_rt::sleep(Duration::from_secs(60)).await;
        }
        bolty_rt::sleep(BACKFILL_PAUSE).await;
    }
}

async fn backfill(inner: Arc<Inner>, ctx: Arc<AccountCtx>) {
    bolty_rt::sleep(Duration::from_secs(10)).await;
    refresh_stale(&inner, &ctx).await;
    let id = ctx.id.clone();
    let mut state: BackfillState = inner
        .db
        .read(move |c| meta::get_backfill(c, &id))
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    while !state.done && state.hydrated < inner.backfill_target {
        let Some(mailbox) = BACKFILL_ORDER.get(state.mailbox_index) else {
            state.done = true;
            break;
        };
        let Some((labels, q)) = gmail_listing(mailbox, &[]) else {
            break;
        };
        let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let page = match ctx
            .gmail
            .list_thread_ids(&label_refs, q, BACKFILL_PAGE, state.page_token.as_deref())
            .await
        {
            Ok(p) => p,
            Err(e) => {
                warn!(account = %ctx.id, error = %e, "backfill listing failed");
                bolty_rt::sleep(Duration::from_secs(60)).await;
                continue;
            }
        };
        let account_id = ctx.id.clone();
        let ids = page.ids.clone();
        let missing = inner
            .db
            .read(move |c| threads::missing_thread_ids(c, &account_id, &ids))
            .await
            .unwrap_or_default();
        {
            let _guard = ctx.sync_lock.lock().await;
            if let Err(e) = hydrate(&inner, &ctx, &missing).await {
                warn!(account = %ctx.id, error = %e, "backfill hydrate failed");
                bolty_rt::sleep(Duration::from_secs(60)).await;
                continue;
            }
        }
        state.hydrated += missing.len() as u32;
        match page.next_page_token {
            Some(token) => state.page_token = Some(token),
            None => {
                state.mailbox_index += 1;
                state.page_token = None;
            }
        }
        let account_id = ctx.id.clone();
        let snapshot = state.clone();
        let _ = inner
            .db
            .write(move |tx| meta::set_backfill(tx, &account_id, &snapshot))
            .await;
        bolty_rt::sleep(BACKFILL_PAUSE).await;
    }
}

/// Fills a mailbox view from Gmail when the local cache is short: `wanted` threads from the
/// top, or with `before`, the next `wanted` older than the end of the list (Gmail's `before:`
/// takes epoch seconds). Deduplicated per mailbox and position.
pub fn ensure_mailbox(
    inner: Arc<Inner>,
    ctx: Arc<AccountCtx>,
    mailbox: String,
    wanted: u32,
    before: Option<bolty_model::Timestamp>,
) {
    let key = match before {
        Some(ms) => format!("{mailbox}@{ms}"),
        None => mailbox.clone(),
    };
    {
        let mut ensuring = ctx.ensuring.lock().unwrap();
        if let Some((covered, at)) = ensuring.get(&key)
            && *covered >= wanted
            && at.elapsed() < Duration::from_secs(120)
        {
            return;
        }
        ensuring.insert(key.clone(), (wanted, bolty_rt::Instant::now()));
    }
    bolty_rt::spawn(async move {
        let result: CoreResult<()> = async {
            let account_id = ctx.id.clone();
            let labels = inner
                .db
                .read(move |c| meta::list_labels(c, &account_id))
                .await?;
            let Some((label_ids, q)) = gmail_listing(&mailbox, &labels) else {
                return Ok(());
            };
            let refs: Vec<&str> = label_ids.iter().map(String::as_str).collect();
            let q = match before {
                Some(ms) => Some(
                    format!("{} before:{}", q.unwrap_or_default(), ms / 1000 + 1)
                        .trim()
                        .to_owned(),
                ),
                None => q.map(str::to_owned),
            };
            let page = ctx
                .gmail
                .list_thread_ids(&refs, q.as_deref(), wanted, None)
                .await?;
            let account_id = ctx.id.clone();
            let mut missing = inner
                .db
                .read(move |c| threads::missing_thread_ids(c, &account_id, &page.ids))
                .await?;
            // The local cache isn't a prefix of every mailbox (e.g. All Mail), so bound each pass.
            missing.truncate(ENSURE_MAX_HYDRATE);
            if !missing.is_empty() {
                let _guard = ctx.sync_lock.lock().await;
                hydrate(&inner, &ctx, &missing).await?;
            }
            Ok(())
        }
        .await;
        let result_is_err = result.is_err();
        if let Err(e) = result {
            warn!(account = %ctx.id, mailbox = %mailbox, error = %e, "ensure mailbox failed");
        }
        if result_is_err {
            ctx.ensuring.lock().unwrap().remove(&key);
        }
    });
}
