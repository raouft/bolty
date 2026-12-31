//! Keeps Bolty's drafts and Gmail's Drafts the same, so every client sees the same drafts.
//! Edits push a few seconds after the last keystroke; drafts from elsewhere arrive with sync.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use bolty_gmail::{GmailDraft, GmailError};
use bolty_model::compose::{draft_from_gmail, draft_has_content};
use bolty_model::events::CoreEvent;
use bolty_model::gmail::{
    MessagePart, PART_ATTACHMENT_PREFIX, decode_base64url, normalize_message,
};
use bolty_model::{Draft, DraftStatus, GmailDraftRef, Timestamp};
use tracing::{info, warn};

use super::account::AccountCtx;
use super::compose::{build_message, inline_part_data};
use super::send::find_sent;
use super::{Engine, Inner, now_ms};
use crate::error::CoreResult;
use crate::mime::Purpose;
use crate::store::meta;

/// Typing pauses this long before the draft goes to Gmail.
const PUSH_DELAY_MS: i64 = 3_000;
const RETRY_MS: i64 = 60_000;

fn synced(d: &Draft) -> bool {
    d.gmail.as_ref().is_some_and(|g| g.version == d.updated_at)
}

/// Sends local edits and deletions to Gmail; returns when there's next something to push.
pub async fn push(inner: &Arc<Inner>, engine: &Engine) -> Option<Timestamp> {
    let now = now_ms();
    let retry_at = inner.draft_push_retry_at.load(Ordering::Relaxed);
    if retry_at > now {
        return Some(retry_at);
    }
    let _turn = inner.draft_sync.lock().await;
    let mut failed = false;

    for (account_id, draft_id) in inner
        .db
        .read(meta::pending_draft_deletes)
        .await
        .unwrap_or_default()
    {
        // A signed-out account's deletes wait for it to come back.
        let Ok(ctx) = inner.account(&account_id) else {
            continue;
        };
        match ctx.gmail.delete_draft(&draft_id).await {
            Ok(()) => {
                let _ = inner
                    .db
                    .write(move |tx| meta::clear_draft_delete(tx, &account_id, &draft_id))
                    .await;
            }
            Err(e) => {
                warn!(account = %account_id, error = %e, "gmail draft delete deferred");
                failed = true;
            }
        }
    }

    let mut next: Option<Timestamp> = None;
    for draft in inner
        .db
        .read(meta::unsynced_drafts)
        .await
        .unwrap_or_default()
    {
        let closed = inner.drafts_closed.lock().unwrap().contains(&draft.id);
        let ready_at = draft.updated_at + PUSH_DELAY_MS;
        if !closed && ready_at > now {
            next = Some(next.map_or(ready_at, |n| n.min(ready_at)));
            continue;
        }
        let Ok(ctx) = inner.account(&draft.account_id) else {
            continue;
        };
        let id = draft.id.clone();
        // On its way out: the send writes the Gmail copy itself.
        let turn = inner.draft_turn(&id);
        let Ok(_busy) = turn.try_lock() else {
            continue;
        };
        // Edited, sent or discarded while others were pushed: the wake-up from that handles it.
        let read = id.clone();
        let current = inner.db.read(move |c| meta::get_draft(c, &read)).await;
        if !matches!(current, Ok(Some(d)) if d == draft) {
            continue;
        }
        inner.drafts_closed.lock().unwrap().remove(&id);
        match push_one(inner, engine, &ctx, draft).await {
            Ok(()) => info!(draft = %id, "gmail draft pushed"),
            Err(e) => {
                warn!(draft = %id, error = %e, "gmail draft push deferred");
                failed = true;
            }
        }
    }

    if failed {
        let at = now_ms() + RETRY_MS;
        inner.draft_push_retry_at.store(at, Ordering::Relaxed);
        return Some(at);
    }
    next
}

async fn push_one(
    inner: &Arc<Inner>,
    engine: &Engine,
    ctx: &Arc<AccountCtx>,
    mut draft: Draft,
) -> CoreResult<()> {
    let version = draft.updated_at;
    let pushed = if draft_has_content(&draft) {
        engine.fetch_attachments(ctx, &mut draft).await?;
        let (_, raw) = build_message(inner, &draft, Purpose::Draft).await?;
        let thread = draft.thread_id.as_deref();
        let remote = match &draft.gmail {
            Some(g) => match update_waiting(ctx, &g.draft_id, &raw, thread).await? {
                Some(updated) => updated,
                None if already_sent(inner, ctx, &draft).await? => {
                    info!(draft = %draft.id, "draft was sent from another client");
                    return drop_sent(inner, draft).await;
                }
                // Gone from Gmail while edited here: the edits win, as a new draft.
                None => ctx.gmail.create_draft(&raw, thread).await?,
            },
            None => ctx.gmail.create_draft(&raw, thread).await?,
        };
        Some(GmailDraftRef {
            draft_id: remote.id,
            message_id: remote.message.id,
            version,
            attempt: None,
        })
    } else {
        if let Some(g) = &draft.gmail {
            ctx.gmail.delete_draft(&g.draft_id).await?;
        }
        None
    };

    // Lists show only drafts Gmail holds, so gaining or losing the Gmail copy changes them.
    let relinked = draft.gmail.is_some() != pushed.is_some();
    let thread_id = draft.thread_id.clone();
    // The draft may have changed while this ran; only the link and fetched attachments land.
    let (id, fetched, account_id) = (draft.id.clone(), draft.attachments.clone(), ctx.id.clone());
    let orphan = inner
        .db
        .write(move |tx| {
            // Discarded, sent or moved to another account while it was being pushed: the copy
            // just written is queued for deletion, so a failed delete retries.
            let current = meta::get_draft(tx, &id)?.filter(|c| c.account_id == account_id);
            let Some(mut current) = current else {
                if let Some(g) = &pushed {
                    meta::queue_draft_delete(tx, &account_id, &g.draft_id)?;
                }
                return Ok(pushed);
            };
            current.gmail = pushed;
            for a in current
                .attachments
                .iter_mut()
                .filter(|a| a.blob_id.is_none())
            {
                if let Some(f) = fetched
                    .iter()
                    .find(|f| f.source.is_some() && f.source == a.source)
                {
                    a.blob_id = f.blob_id.clone();
                }
            }
            meta::save_draft(tx, &current)?;
            Ok(None)
        })
        .await?;
    if relinked {
        inner.emit(CoreEvent::DraftsChanged);
        if let Some(thread_id) = thread_id {
            inner.emit(CoreEvent::ThreadsChanged {
                account_id: ctx.id.clone(),
                thread_ids: vec![thread_id],
            });
        }
    }
    if let Some(g) = orphan {
        ctx.gmail.delete_draft(&g.draft_id).await?;
        let account_id = ctx.id.clone();
        inner
            .db
            .write(move |tx| meta::clear_draft_delete(tx, &account_id, &g.draft_id))
            .await?;
    }
    Ok(())
}

/// Updates a draft still waiting in Gmail; None once it was sent or deleted there. Gmail accepts
/// an update to a sent draft's id and makes it a draft again, so that's checked first.
async fn update_waiting(
    ctx: &AccountCtx,
    gmail_draft_id: &str,
    raw: &str,
    thread: Option<&str>,
) -> CoreResult<Option<GmailDraft>> {
    if !ctx.gmail.draft_exists(gmail_draft_id).await? {
        return Ok(None);
    }
    match ctx.gmail.update_draft(gmail_draft_id, raw, thread).await {
        Ok(updated) => Ok(Some(updated)),
        Err(GmailError::NotFound) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Whether a draft gone from Gmail went out from another client with everything written here.
async fn already_sent(
    inner: &Arc<Inner>,
    ctx: &Arc<AccountCtx>,
    draft: &Draft,
) -> CoreResult<bool> {
    Ok(find_sent(inner, ctx, draft, draft.created_at)
        .await?
        .is_some())
}

/// Forgets a draft that was sent elsewhere, unless it changed since it was read.
async fn drop_sent(inner: &Arc<Inner>, draft: Draft) -> CoreResult<()> {
    let (account_id, thread_id) = (draft.account_id.clone(), draft.thread_id.clone());
    inner
        .db
        .write(move |tx| {
            if meta::get_draft(tx, &draft.id)?.is_some_and(|d| d.updated_at == draft.updated_at) {
                meta::forget_draft(tx, &draft.id)?;
            }
            Ok(())
        })
        .await?;
    inner.emit(CoreEvent::DraftsChanged);
    if let Some(thread_id) = thread_id {
        inner.emit(CoreEvent::ThreadsChanged {
            account_id,
            thread_ids: vec![thread_id],
        });
    }
    Ok(())
}

/// Brings in drafts written or changed in other clients, and drops ones sent or deleted there.
pub async fn pull(inner: &Arc<Inner>, ctx: &Arc<AccountCtx>) -> CoreResult<()> {
    let _turn = inner.draft_sync.lock().await;
    let remote = ctx.gmail.list_drafts().await?;
    let account_id = ctx.id.clone();
    let local = inner
        .db
        .read(move |c| meta::list_drafts(c, &[account_id]))
        .await?;
    let editable = |d: &Draft| matches!(d.status, DraftStatus::Local | DraftStatus::Error);
    // Discarded or sent here, and waiting to be deleted there: not new drafts.
    let account_id = ctx.id.clone();
    let deleting: HashSet<String> = inner
        .db
        .read(meta::pending_draft_deletes)
        .await?
        .into_iter()
        .filter(|(a, _)| *a == account_id)
        .map(|(_, id)| id)
        .collect();
    let remote_ids: HashSet<&str> = remote.iter().map(|r| r.id.as_str()).collect();
    let by_gmail: HashMap<&str, &Draft> = local
        .iter()
        .filter_map(|d| d.gmail.as_ref().map(|g| (g.draft_id.as_str(), d)))
        .collect();

    // Each with the version it was read as; one edited or sent here meanwhile is left alone.
    let mut touched: Vec<(Draft, Option<Draft>)> = Vec::new();
    let mut gone: Vec<Draft> = Vec::new();
    // A scheduled one sent or discarded elsewhere must not go out again from here.
    for d in local
        .iter()
        .filter(|d| editable(d) || d.status == DraftStatus::Scheduled)
    {
        let Some(g) = &d.gmail else { continue };
        if remote_ids.contains(g.draft_id.as_str()) {
            continue;
        }
        // Being sent from here: the send works out where it went.
        if d.status == DraftStatus::Scheduled && g.attempt.is_some() {
            continue;
        }
        if synced(d) || already_sent(inner, ctx, d).await? {
            gone.push(d.clone());
        } else {
            // Edited here since: kept, and pushed again as a new Gmail draft.
            let mut kept = d.clone();
            kept.gmail = None;
            touched.push((kept, Some(d.clone())));
        }
    }

    let engine = Engine {
        inner: inner.clone(),
    };
    for r in remote.iter().filter(|r| !deleting.contains(&r.id)) {
        let existing = by_gmail.get(r.id.as_str()).copied();
        if let Some(d) = existing
            && (d
                .gmail
                .as_ref()
                .is_some_and(|g| g.message_id == r.message.id)
                || !synced(d)
                || !editable(d))
        {
            continue;
        }
        // One that can't be read is skipped this round, not the whole pull.
        match fetch_remote(inner, &engine, ctx, &r.id, existing).await {
            Ok(Some(draft)) => touched.push((draft, existing.cloned())),
            Ok(None) => {}
            Err(e) => warn!(draft = %r.id, error = %e, "gmail draft not pulled"),
        }
    }

    if touched.is_empty() && gone.is_empty() {
        return Ok(());
    }
    let threads: Vec<String> = touched
        .iter()
        .map(|(d, _)| d)
        .chain(&gone)
        .filter_map(|d| d.thread_id.clone())
        .collect();
    inner
        .db
        .write(move |tx| {
            let unchanged = |id: &str, seen: Option<&Draft>| -> crate::store::StoreResult<bool> {
                Ok(meta::get_draft(tx, id)?.as_ref() == seen)
            };
            for (d, seen) in &touched {
                if unchanged(&d.id, seen.as_ref())? {
                    meta::save_draft(tx, d)?;
                }
            }
            // Sent or deleted there: deleting its Gmail id now could delete the sent mail.
            for d in &gone {
                if unchanged(&d.id, Some(d))? {
                    meta::forget_draft(tx, &d.id)?;
                }
            }
            Ok(())
        })
        .await?;
    inner.emit(CoreEvent::DraftsChanged);
    if !threads.is_empty() {
        inner.emit(CoreEvent::ThreadsChanged {
            account_id: ctx.id.clone(),
            thread_ids: threads,
        });
    }
    Ok(())
}

async fn fetch_remote(
    inner: &Arc<Inner>,
    engine: &Engine,
    ctx: &AccountCtx,
    gmail_draft_id: &str,
    existing: Option<&Draft>,
) -> CoreResult<Option<Draft>> {
    let Some(full) = ctx.gmail.get_draft(gmail_draft_id).await? else {
        return Ok(None);
    };
    // Sent since it was listed: its id can still reach the sent mail.
    if full.message.label_ids.iter().any(|l| l == "SENT") {
        return Ok(None);
    }
    let message = normalize_message(&ctx.id, &full.message, now_ms());
    let id = existing.map_or_else(|| uuid::Uuid::new_v4().to_string(), |d| d.id.clone());
    let mut draft = draft_from_gmail(id, gmail_draft_id.to_string(), &message);
    if let Some(d) = existing {
        draft.created_at = d.created_at;
        draft.remind_at = d.remind_at;
    }
    // Each edit there replaces the message these point at, so keep the bytes now. Small parts
    // come inline in the draft itself, and draft messages aren't stored locally to look up.
    let empty = MessagePart::default();
    let payload = full.message.payload.as_ref().unwrap_or(&empty);
    for a in draft.attachments.iter_mut().filter(|a| a.blob_id.is_none()) {
        let Some(part_id) = a.source.as_ref().and_then(|s| {
            s.attachment_id
                .as_deref()?
                .strip_prefix(PART_ATTACHMENT_PREFIX)
        }) else {
            continue;
        };
        let Some(data) = inline_part_data(payload, part_id).and_then(decode_base64url) else {
            continue;
        };
        let (blob_id, now) = (uuid::Uuid::new_v4().to_string(), now_ms());
        let stored = blob_id.clone();
        inner
            .db
            .write(move |tx| meta::put_blob(tx, &stored, &data, now))
            .await?;
        a.blob_id = Some(blob_id);
    }
    engine.fetch_attachments(ctx, &mut draft).await?;
    Ok(Some(draft))
}
