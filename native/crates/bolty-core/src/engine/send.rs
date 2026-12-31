//! Gets a scheduled draft out once. Every send goes through a Gmail draft, which Gmail turns into
//! the sent mail: a draft that's gone was sent, one still there wasn't, so a send whose answer
//! got lost is checked instead of repeated.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use bolty_gmail::{GmailError, SentMessage};
use bolty_model::compose::sending_message;
use bolty_model::events::CoreEvent;
use bolty_model::settings::UndoSend;
use bolty_model::snippets::parse_recipient;
use bolty_model::{
    Draft, DraftStatus, GmailDraftRef, Message, SendAttempt, Snooze, SnoozeKind, ThreadDetail,
    Timestamp,
};
use rusqlite::Connection;
use tracing::{info, warn};

use super::account::AccountCtx;
use super::compose::{build_message, delete_orphan_blobs};
use super::{Engine, Inner, now_ms};
use crate::error::{CoreError, CoreResult};
use crate::mime::Purpose;
use crate::store::{StoreResult, meta, threads};

const RETRY_BASE_MS: i64 = 5_000;
const RETRY_MAX_MS: i64 = 5 * 60_000;
/// Offline costs nothing to check, and a reconnect the host doesn't report still gets noticed.
const OFFLINE_RETRY_MAX_MS: i64 = 60_000;
/// Gives up on a Gmail that keeps answering with errors (about 40 minutes).
const MAX_REFUSALS: u32 = 12;
/// How far Gmail's clock and this one may disagree when looking a sent message up.
const CLOCK_SKEW_MS: i64 = 10 * 60_000;

struct Delivered {
    ctx: Arc<AccountCtx>,
    sent: SentMessage,
    gmail_draft_id: String,
}

/// A thread as the reader shows it: its mail, then replies on their way out, which can still be undone.
pub(super) fn thread_with_sending(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
) -> StoreResult<Option<ThreadDetail>> {
    let Some(detail) = threads::get_thread(conn, account_id, thread_id)? else {
        return Ok(None);
    };
    let until = now_ms() + i64::from(UndoSend::Thirty.ms());
    let mut sending = meta::sending_replies(conn, account_id, thread_id, until)?;
    // One whose answer got lost may be in the thread already.
    sending.retain(|d| {
        let attempt = d.gmail.as_ref().and_then(|g| g.attempt.as_ref());
        !attempt.is_some_and(|a| {
            detail
                .messages
                .iter()
                .any(|m| m.received_at >= a.at - CLOCK_SKEW_MS && is_copy(m, d))
        })
    });
    if sending.is_empty() {
        return Ok(Some(detail));
    }
    let (me, name) = meta::get_account(conn, account_id)?
        .map(|a| (a.email, a.display_name))
        .unwrap_or_default();
    let from = if name.is_empty() {
        me.clone()
    } else {
        format!("{name} <{me}>")
    };
    let mut messages = detail.messages;
    messages.extend(sending.iter().map(|d| sending_message(d, from.clone())));
    let mut shown = ThreadDetail::new(detail.thread, messages, &me);
    shown.views = detail.views;
    Ok(Some(shown))
}

/// Sends every draft that is due, without holding up the scheduler. Replies on one thread keep
/// their order; a large attachment doesn't delay other mail.
pub async fn send_due(inner: &Arc<Inner>, now: Timestamp) {
    let drafts = match inner
        .db
        .read(move |c| meta::due_scheduled_drafts(c, now))
        .await
    {
        Ok(drafts) => drafts,
        Err(e) => {
            warn!(error = %e, "could not read scheduled sends");
            return;
        }
    };
    let mut groups: Vec<Vec<Draft>> = Vec::new();
    let mut by_thread: HashMap<String, usize> = HashMap::new();
    for draft in drafts {
        // Claimed here, before the scheduler works out its next wake-up.
        let id = draft.id.clone();
        let claimed = inner
            .db
            .write(move |tx| meta::claim_draft_for_send(tx, &id))
            .await;
        let Ok(Some(draft)) = claimed else { continue };
        match &draft.thread_id {
            Some(t) => {
                let at = *by_thread.entry(t.clone()).or_insert_with(|| {
                    groups.push(Vec::new());
                    groups.len() - 1
                });
                groups[at].push(draft);
            }
            None => groups.push(vec![draft]),
        }
    }
    if groups.is_empty() {
        return;
    }
    inner.emit(CoreEvent::DraftsChanged);
    for group in groups {
        let inner = inner.clone();
        bolty_rt::spawn(async move {
            for draft in group {
                if let Err(e) = send_claimed(&inner, draft).await {
                    warn!(error = %e, "scheduled send failed");
                }
            }
            inner.scheduler_wake.notify_one();
        });
    }
}

async fn send_claimed(inner: &Arc<Inner>, draft: Draft) -> CoreResult<()> {
    let turn = inner.draft_turn(&draft.id);
    let _turn = turn.lock().await;
    // Re-read: a push that was finishing may have linked it to a Gmail draft.
    let id = draft.id.clone();
    let current = inner.db.read(move |c| meta::get_draft(c, &id)).await?;
    let Some(draft) = current.filter(|d| d.status == DraftStatus::Sending) else {
        return Ok(());
    };
    // Replies count from here, since one can land before Gmail acknowledges the send.
    let started = now_ms();
    match deliver(inner, &draft).await {
        Ok(done) => {
            inner.send_tries.lock().unwrap().remove(&draft.id);
            finish(inner, &draft, done, started).await
        }
        Err(e) => match retry_plan(inner, &draft, &e) {
            Some((delay, why)) => {
                info!(draft = %draft.id, error = %e, delay, "send waits for a retry");
                hold(inner, &draft, now_ms() + delay, why).await
            }
            None => {
                inner.send_tries.lock().unwrap().remove(&draft.id);
                fail(inner, &draft, e).await
            }
        },
    }
}

/// When to try again and what to tell the user, or None for an error only they can fix.
fn retry_plan(inner: &Inner, draft: &Draft, e: &CoreError) -> Option<(i64, &'static str)> {
    if matches!(e, CoreError::UnknownAccount(_)) || inner.account(&draft.account_id).is_err() {
        return Some((OFFLINE_RETRY_MAX_MS, "Sign in again to send this."));
    }
    if !e.is_transient() {
        return None;
    }
    let mut all = inner.send_tries.lock().unwrap();
    let tries = all.entry(draft.id.clone()).or_default();
    let delay = RETRY_BASE_MS << (*tries).min(8);
    *tries += 1;
    if e.is_unanswered() {
        return Some((
            delay.min(OFFLINE_RETRY_MAX_MS),
            "You're offline. This sends when you're back.",
        ));
    }
    if *tries >= MAX_REFUSALS {
        return None;
    }
    let asked = match e {
        CoreError::Gmail(GmailError::RateLimited {
            retry_after_ms: Some(ms),
        }) => *ms as i64,
        _ => 0,
    };
    Some((
        delay.min(RETRY_MAX_MS).max(asked),
        "Gmail isn't taking this right now. Trying again soon.",
    ))
}

async fn deliver(inner: &Arc<Inner>, draft: &Draft) -> CoreResult<Delivered> {
    let ctx = inner.account(&draft.account_id)?;
    let mut draft = draft.clone();
    let mut link = draft.gmail.clone();
    if let Some(g) = &link
        && let Some(attempt) = &g.attempt
        && !ctx.gmail.draft_exists(&g.draft_id).await?
    {
        return already_gone(inner, ctx, &draft, g, attempt).await;
    }

    Engine {
        inner: inner.clone(),
    }
    .fetch_attachments(&ctx, &mut draft)
    .await?;
    let pixel = super::views::track(inner, &ctx).await;
    let pixel = pixel.as_deref();
    let (_, raw) = build_message(inner, &draft, Purpose::Send { pixel }).await?;
    let thread = draft.thread_id.as_deref();
    let mut created = false;
    loop {
        let retried = link.as_ref().is_some_and(|g| g.attempt.is_some());
        let mut g = match link.take() {
            Some(g) => g,
            None => {
                created = true;
                create(inner, &ctx, &draft, &raw).await?
            }
        };
        let attempt = SendAttempt {
            version: draft.updated_at,
            at: now_ms(),
        };
        // Stored first: if the answer is lost, or the app quits, the next try checks.
        g.attempt = Some(attempt.clone());
        set_link(inner, &draft.id, Some(g.clone())).await?;
        // One just created already holds exactly this message.
        let body = (!created).then_some(raw.as_str());
        match ctx.gmail.send_draft(&g.draft_id, body, thread).await {
            Ok(sent) => {
                return Ok(Delivered {
                    ctx,
                    sent,
                    gmail_draft_id: g.draft_id,
                });
            }
            Err(GmailError::NotFound) if retried => {
                return already_gone(inner, ctx, &draft, &g, &attempt).await;
            }
            // Sent or deleted in another client, or the thread it answers is gone.
            Err(GmailError::NotFound) if !created => {
                let since = draft.created_at.min(attempt.at);
                set_link(inner, &draft.id, None).await?;
                if find_sent(inner, &ctx, &draft, since).await?.is_some() {
                    return Err(CoreError::Invalid(
                        "This was already sent from another app. Send again to send it anyway."
                            .into(),
                    ));
                }
                let account_id = ctx.id.clone();
                inner
                    .db
                    .write(move |tx| meta::queue_draft_delete(tx, &account_id, &g.draft_id))
                    .await?;
            }
            Err(e) if e.is_ambiguous() => return Err(e.into()),
            Err(e) => {
                g.attempt = None;
                set_link(inner, &draft.id, Some(g)).await?;
                return Err(e.into());
            }
        }
    }
}

/// The Gmail draft for a send that has none yet.
async fn create(
    inner: &Arc<Inner>,
    ctx: &AccountCtx,
    draft: &Draft,
    raw: &str,
) -> CoreResult<GmailDraftRef> {
    // Held until the link is stored, so a pull can't take it for a draft from elsewhere.
    let _turn = inner.draft_sync.lock().await;
    let thread = draft.thread_id.as_deref();
    let made = match ctx.gmail.create_draft(raw, thread).await {
        // The thread was deleted for good; the reply still goes out.
        Err(GmailError::NotFound) if thread.is_some() => ctx.gmail.create_draft(raw, None).await,
        other => other,
    }?;
    let link = GmailDraftRef {
        draft_id: made.id,
        message_id: made.message.id,
        version: draft.updated_at,
        attempt: None,
    };
    set_link(inner, &draft.id, Some(link.clone())).await?;
    Ok(link)
}

async fn set_link(
    inner: &Arc<Inner>,
    draft_id: &str,
    link: Option<GmailDraftRef>,
) -> CoreResult<()> {
    let id = draft_id.to_string();
    Ok(inner
        .db
        .write(move |tx| {
            if let Some(mut d) = meta::get_draft(tx, &id)? {
                d.gmail = link;
                meta::save_draft(tx, &d)?;
            }
            Ok(())
        })
        .await?)
}

/// An earlier try left no answer and the draft has since gone: it was sent, unless Sent says no.
async fn already_gone(
    inner: &Arc<Inner>,
    ctx: Arc<AccountCtx>,
    draft: &Draft,
    link: &GmailDraftRef,
    attempt: &SendAttempt,
) -> CoreResult<Delivered> {
    let unedited = attempt.version == draft.updated_at;
    let found = find_sent(inner, &ctx, draft, attempt.at).await?;
    if let (true, Some(sent)) = (unedited, found) {
        info!(draft = %draft.id, "an unanswered send had gone through");
        return Ok(Delivered {
            ctx,
            sent,
            gmail_draft_id: link.draft_id.clone(),
        });
    }
    set_link(inner, &draft.id, None).await?;
    Err(CoreError::Invalid(
        if unedited {
            "Sending was interrupted. Check Sent before sending again."
        } else {
            "An earlier version of this may have been sent. Check Sent before sending again."
        }
        .into(),
    ))
}

/// The sent copy of a draft: same recipients, subject and text, sent since `since`.
pub(super) async fn find_sent(
    inner: &Arc<Inner>,
    ctx: &Arc<AccountCtx>,
    draft: &Draft,
    since: Timestamp,
) -> CoreResult<Option<SentMessage>> {
    let mut ids = ctx
        .gmail
        .list_thread_ids(&["SENT"], None, 10, None)
        .await?
        .ids;
    if let Some(t) = &draft.thread_id
        && !ids.contains(t)
    {
        ids.push(t.clone());
    }
    super::sync::hydrate(inner, ctx, &ids).await?;
    let account_id = ctx.id.clone();
    let messages: Vec<Message> = inner
        .db
        .read(move |c| {
            let mut out = Vec::new();
            for id in &ids {
                if let Some(d) = threads::get_thread(c, &account_id, id)? {
                    out.extend(d.messages);
                }
            }
            Ok(out)
        })
        .await?;
    Ok(messages
        .into_iter()
        .filter(|m| m.received_at >= since - CLOCK_SKEW_MS && is_copy(m, draft))
        .max_by_key(|m| m.received_at)
        .map(|m| SentMessage {
            id: m.id,
            thread_id: m.thread_id,
        }))
}

fn is_copy(m: &Message, draft: &Draft) -> bool {
    let people = |lists: [&Vec<String>; 3]| -> BTreeSet<String> {
        lists
            .into_iter()
            .flatten()
            .map(|r| parse_recipient(r).email.to_lowercase())
            .filter(|e| !e.is_empty())
            .collect()
    };
    let squeeze = |s: &str| -> String { s.chars().filter(|c| !c.is_whitespace()).collect() };
    m.label_ids.iter().any(|l| l == "SENT")
        && people([&m.to, &m.cc, &m.bcc]) == people([&draft.to, &draft.cc, &draft.bcc])
        && (squeeze(&m.subject) == squeeze(&draft.subject)
            || (draft.subject.trim().is_empty() && m.subject == bolty_model::gmail::NO_SUBJECT))
        && squeeze(&m.body_text).starts_with(&squeeze(&draft.body_text))
}

/// On success the draft is removed and the thread re-fetched.
async fn finish(
    inner: &Arc<Inner>,
    draft: &Draft,
    done: Delivered,
    started: Timestamp,
) -> CoreResult<()> {
    let Delivered {
        ctx,
        sent,
        gmail_draft_id,
    } = done;
    let id = draft.id.clone();
    // The reminder rides along with the send, as a follow-up on the thread it went to. One
    // already due (a send held up offline) wakes on the next run.
    let follow_up = draft.remind_at.map(|wake_at| Snooze {
        id: uuid::Uuid::new_v4().to_string(),
        account_id: draft.account_id.clone(),
        thread_id: sent.thread_id.clone(),
        kind: SnoozeKind::FollowUp,
        wake_at,
        created_at: started,
        note: None,
        last_message_id_at_creation: Some(sent.id.clone()),
    });
    inner
        .db
        .write(move |tx| {
            // The Gmail draft it went out as is the sent mail now; deleting it would delete that.
            // One a concurrent push made meanwhile is still a draft, and goes.
            let current = meta::get_draft(tx, &id)?.and_then(|d| d.gmail);
            if current.is_some_and(|g| g.draft_id != gmail_draft_id) {
                meta::delete_draft(tx, &id)?;
            } else {
                meta::forget_draft(tx, &id)?;
            }
            if let Some(f) = &follow_up {
                meta::set_snooze(tx, f)?;
            }
            Ok(())
        })
        .await?;
    inner.emit(CoreEvent::DraftsChanged);
    delete_orphan_blobs(inner).await;
    if let Err(e) = super::sync::hydrate(inner, &ctx, &[sent.thread_id]).await {
        // Sync brings it in; the mail itself is out.
        warn!(error = %e, "sent mail not fetched yet");
    }
    Ok(())
}

/// Puts a claimed draft back in line; it stays cancellable meanwhile.
async fn hold(inner: &Arc<Inner>, draft: &Draft, at: Timestamp, why: &str) -> CoreResult<()> {
    let why = why.to_string();
    update_claimed(inner, draft, move |d| {
        d.status = DraftStatus::Scheduled;
        d.scheduled_at = Some(at);
        d.last_error = Some(why);
    })
    .await
}

async fn fail(inner: &Arc<Inner>, draft: &Draft, e: CoreError) -> CoreResult<()> {
    let error = e.to_string();
    let message = error.clone();
    update_claimed(inner, draft, move |d| {
        d.status = DraftStatus::Error;
        d.scheduled_at = None;
        d.last_error = Some(message);
    })
    .await?;
    inner.emit(CoreEvent::SendFailed {
        account_id: draft.account_id.clone(),
        draft_id: draft.id.clone(),
        error,
    });
    Err(e)
}

async fn update_claimed(
    inner: &Arc<Inner>,
    draft: &Draft,
    change: impl FnOnce(&mut Draft) + Send + 'static,
) -> CoreResult<()> {
    let id = draft.id.clone();
    inner
        .db
        .write(move |tx| {
            // Re-read: the link to Gmail's copy changed while sending.
            if let Some(mut d) = meta::get_draft(tx, &id)?
                && d.status == DraftStatus::Sending
            {
                change(&mut d);
                meta::save_draft(tx, &d)?;
            }
            Ok(())
        })
        .await?;
    inner.emit(CoreEvent::DraftsChanged);
    if let Some(thread_id) = &draft.thread_id {
        inner.emit(CoreEvent::ThreadsChanged {
            account_id: draft.account_id.clone(),
            thread_ids: vec![thread_id.clone()],
        });
    }
    Ok(())
}

/// Sends cut off by a quit or crash go back in line; `deliver` checks whether they went out.
pub async fn recover_interrupted_sends(inner: &Arc<Inner>) {
    let recovered = inner
        .db
        .write(|tx| {
            let drafts = meta::drafts_with_status(tx, DraftStatus::Sending)?;
            for mut d in drafts.iter().cloned() {
                d.status = DraftStatus::Scheduled;
                d.scheduled_at = Some(now_ms());
                meta::save_draft(tx, &d)?;
            }
            Ok(drafts.len())
        })
        .await;
    match recovered {
        Ok(0) => {}
        Ok(_) => inner.emit(CoreEvent::DraftsChanged),
        Err(e) => warn!(error = %e, "could not recover interrupted sends"),
    }
}

/// Makes everything that waited for a connection due now.
pub async fn retry_waiting(inner: &Arc<Inner>) {
    let now = now_ms();
    let result = inner
        .db
        .write(move |tx| {
            for mut d in meta::drafts_with_status(tx, DraftStatus::Scheduled)? {
                if d.last_error.is_some() && d.scheduled_at.is_some_and(|at| at > now) {
                    d.scheduled_at = Some(now);
                    meta::save_draft(tx, &d)?;
                }
            }
            meta::expedite_unanswered_ops(tx, now)
        })
        .await;
    if let Err(e) = result {
        warn!(error = %e, "could not expedite waiting work");
    }
    inner.scheduler_wake.notify_one();
}

impl Engine {
    /// Undo: pulls a scheduled send back to an editable draft. Returns None if it already went out.
    pub async fn cancel_send(&self, draft_id: &str) -> CoreResult<Option<Draft>> {
        let inner = self.inner();
        let id = draft_id.to_string();
        let stored = inner.db.read(move |c| meta::get_draft(c, &id)).await?;
        // A send that got no answer may have gone out; its next retry finds out and wraps up.
        if let Some(d) = &stored
            && d.status == DraftStatus::Scheduled
            && let Some(g) = d.gmail.as_ref().filter(|g| g.attempt.is_some())
            && let Ok(ctx) = inner.account(&d.account_id)
            && let Ok(false) = ctx.gmail.draft_exists(&g.draft_id).await
        {
            retry_waiting(inner).await;
            return Ok(None);
        }
        let id = draft_id.to_string();
        let draft = inner
            .db
            .write(move |tx| {
                let Some(mut d) = meta::get_draft(tx, &id)? else {
                    return Ok(None);
                };
                if d.status != DraftStatus::Scheduled {
                    return Ok(None);
                }
                d.status = DraftStatus::Local;
                d.scheduled_at = None;
                d.last_error = None;
                meta::save_draft(tx, &d)?;
                Ok(Some(d))
            })
            .await?;
        inner.send_tries.lock().unwrap().remove(draft_id);
        inner.emit(CoreEvent::DraftsChanged);
        if let Some(d) = &draft {
            self.reply_draft_changed(d);
        }
        Ok(draft)
    }
}
