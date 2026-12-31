use std::collections::HashMap;
use std::sync::Arc;

use bolty_gmail::ThreadFormat;
use bolty_model::actions::ThreadAction;
use bolty_model::compose::{
    ComposeMode, CopiedMail, append_signature, build_reply, copy_messages, draft_has_content,
    draft_listed, draft_recipient, fill_from_mailto, quoted_attachments, seed_draft,
};
use bolty_model::events::CoreEvent;
use bolty_model::gmail::{
    BLOB_ATTACHMENT_PREFIX, MessagePart, PART_ATTACHMENT_PREFIX, decode_base64url, split_recipients,
};
use bolty_model::snooze::{SnoozePreset, has_reply_since_follow_up, snooze_presets};
use bolty_model::when::{When, parse_when};
use bolty_model::{
    Attachment, Draft, DraftAttachment, DraftStatus, Snippet, Snooze, SnoozeKind, Timestamp,
};
use chrono::TimeZone;
use tracing::warn;

use super::account::AccountCtx;
use super::{Engine, Inner, now_ms};
use crate::error::{CoreError, CoreResult};
use crate::mime::{self, Purpose};
use crate::store::{meta, threads};

pub(super) fn inline_part_data<'a>(part: &'a MessagePart, part_id: &str) -> Option<&'a str> {
    // An empty file has a part but no data.
    if part.part_id.as_deref() == Some(part_id) {
        let data = part.body.as_ref().and_then(|b| b.data.as_deref());
        return Some(data.unwrap_or_default());
    }
    part.parts.iter().find_map(|p| inline_part_data(p, part_id))
}

fn format_quote_date(ms: Timestamp) -> String {
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|d| d.format("%a, %b %-d, %Y at %-I:%M %p").to_string())
        .unwrap_or_default()
}

fn format_copy_date(ms: Timestamp) -> String {
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|d| d.format("%A, %B %-d %Y at %-I:%M %p").to_string())
        .unwrap_or_default()
}

/// The draft as a raw message from its account, for sending or for Gmail's Drafts.
pub(super) async fn build_message(
    inner: &Arc<Inner>,
    draft: &Draft,
    purpose: Purpose<'_>,
) -> CoreResult<(Arc<AccountCtx>, String)> {
    let ctx = inner.account(&draft.account_id)?;
    let account_id = draft.account_id.clone();
    let account = inner
        .db
        .read(move |c| meta::get_account(c, &account_id))
        .await?
        .ok_or_else(|| CoreError::UnknownAccount(draft.account_id.clone()))?;
    let domain = account
        .email
        .split('@')
        .nth(1)
        .unwrap_or("bolty.app")
        .to_string();
    let blob_ids: Vec<String> = draft
        .attachments
        .iter()
        .filter_map(|a| a.blob_id.clone())
        .collect();
    let blobs = inner
        .db
        .read(move |c| {
            let mut out = HashMap::new();
            for id in blob_ids {
                if let Some(data) = meta::get_blob(c, &id)? {
                    out.insert(id, data);
                }
            }
            Ok(out)
        })
        .await?;
    let raw = mime::build_raw(
        draft,
        &account.display_name,
        &account.email,
        &domain,
        &blobs,
        purpose,
        now_ms(),
    )?;
    Ok((ctx, raw))
}

/// Drafts left with nothing written in them, as an autosave or an older close could leave.
pub async fn drop_empty_drafts(inner: &Arc<Inner>) {
    let dropped = inner
        .db
        .write(|tx| {
            let mut stmt = tx.prepare("SELECT data FROM drafts WHERE status = ?1")?;
            let rows = stmt.query_map([DraftStatus::Local.as_str()], |r| r.get::<_, String>(0))?;
            let mut empty = Vec::new();
            for raw in rows {
                let draft: Draft = serde_json::from_str(&raw?)?;
                // One in Gmail stays: it's someone's draft there, empty or not.
                if draft.gmail.is_none() && !draft_has_content(&draft) {
                    empty.push(draft);
                }
            }
            drop(stmt);
            for d in &empty {
                meta::delete_draft(tx, &d.id)?;
            }
            Ok(empty)
        })
        .await;
    match dropped {
        Ok(drafts) if !drafts.is_empty() => {
            inner.emit(CoreEvent::DraftsChanged);
            for d in drafts.into_iter().filter(|d| d.thread_id.is_some()) {
                inner.emit(CoreEvent::ThreadsChanged {
                    account_id: d.account_id,
                    thread_ids: d.thread_id.into_iter().collect(),
                });
            }
        }
        Ok(_) => {}
        Err(e) => warn!(error = %e, "could not drop empty drafts"),
    }
}

/// Blobs added in the last hour may belong to a draft the host hasn't saved yet.
pub async fn delete_orphan_blobs(inner: &Inner) {
    let before = now_ms() - 3_600_000;
    if let Err(e) = inner
        .db
        .write(move |tx| meta::delete_orphan_blobs(tx, before))
        .await
    {
        warn!(error = %e, "attachment cleanup failed");
    }
}

/// Due scheduled sends, woken snoozes and follow-ups. Returns the next wake time.
pub async fn run_due(inner: &Arc<Inner>, engine: &Engine) -> Option<Timestamp> {
    let now = now_ms();
    super::send::send_due(inner, now).await;

    if let Ok(follow_ups) = inner.db.read(meta::follow_ups).await {
        for f in follow_ups {
            let Ok(ctx) = inner.account(&f.account_id) else {
                continue;
            };
            let (a, t) = (f.account_id.clone(), f.thread_id.clone());
            let Ok(Some(detail)) = inner.db.read(move |c| threads::get_thread(c, &a, &t)).await
            else {
                continue;
            };
            if has_reply_since_follow_up(
                &detail.messages,
                &ctx.email,
                f.created_at,
                f.last_message_id_at_creation.as_deref(),
            ) {
                let (a, t) = (f.account_id.clone(), f.thread_id.clone());
                let _ = inner
                    .db
                    .write(move |tx| meta::cancel_snooze(tx, &a, &t))
                    .await;
                inner.emit(CoreEvent::ThreadsChanged {
                    account_id: f.account_id.clone(),
                    thread_ids: vec![f.thread_id],
                });
            }
        }
    }

    let now = now_ms();
    let mut blocked = false;
    if let Ok(due) = inner.db.read(move |c| meta::due_snoozes(c, now)).await {
        for s in due {
            let (a, t) = (s.account_id.clone(), s.thread_id.clone());
            let discarded = inner
                .db
                .read(move |c| threads::is_discarded(c, &a, &t))
                .await;
            if discarded.unwrap_or(false) {
                let (a, t) = (s.account_id, s.thread_id);
                let _ = inner
                    .db
                    .write(move |tx| meta::cancel_snooze(tx, &a, &t))
                    .await;
                continue;
            }
            let mut actions = vec![ThreadAction::MarkUnread];
            if s.kind == SnoozeKind::FollowUp {
                actions.push(ThreadAction::MoveToInbox);
            }
            let mut woke = true;
            for action in actions {
                if let Err(e) = engine
                    .perform(&s.account_id, vec![s.thread_id.clone()], action)
                    .await
                {
                    warn!(account = %s.account_id, error = %e, "snooze wake deferred");
                    woke = false;
                    break;
                }
            }
            if !woke {
                blocked = true;
                continue;
            }
            let subject = {
                let (a, t) = (s.account_id.clone(), s.thread_id.clone());
                inner
                    .db
                    .read(move |c| threads::get_summary(c, &a, &t))
                    .await
                    .ok()
                    .flatten()
                    .map(|t| t.subject)
            };
            let (a, t) = (s.account_id.clone(), s.thread_id.clone());
            let _ = inner
                .db
                .write(move |tx| meta::cancel_snooze(tx, &a, &t))
                .await;
            inner.emit(CoreEvent::SnoozeWoke {
                account_id: s.account_id,
                thread_id: s.thread_id,
                subject: subject.unwrap_or_default(),
            });
        }
    }

    super::actions::process_queue(inner).await;
    let drafts_due = super::draft_sync::push(inner, engine).await;

    let active: Vec<String> = inner.account_list().iter().map(|c| c.id.clone()).collect();
    let next = inner
        .db
        .read(move |c| {
            let drafts: Option<Timestamp> = c.query_row(
                "SELECT MIN(scheduled_at) FROM drafts WHERE status = 'scheduled'",
                [],
                |r| r.get(0),
            )?;
            // Ops of signed-out accounts stay paused, so they must not wake the scheduler.
            let mut ops: Option<Timestamp> = None;
            for id in &active {
                let at: Option<Timestamp> = c.query_row(
                    "SELECT MIN(next_attempt_at) FROM pending_ops WHERE account_id = ?1",
                    [id],
                    |r| r.get(0),
                )?;
                ops = ops.into_iter().chain(at).min();
            }
            let candidates = [drafts, meta::next_snooze_wake(c)?, ops];
            Ok(candidates.into_iter().flatten().min())
        })
        .await
        .ok()
        .flatten();
    let next = if blocked {
        next.map(|t| t.max(now_ms() + 30_000))
    } else {
        next
    };
    next.into_iter().chain(drafts_due).min()
}

impl Engine {
    pub async fn compose(
        &self,
        account_id: &str,
        mode: ComposeMode,
        thread_id: Option<String>,
    ) -> CoreResult<Draft> {
        let inner = self.inner();
        let ctx = inner.account(account_id)?;
        let now = now_ms();
        let mut draft = Draft {
            id: uuid::Uuid::new_v4().to_string(),
            account_id: account_id.to_string(),
            thread_id: None,
            to: vec![],
            cc: vec![],
            bcc: vec![],
            subject: String::new(),
            body_html: String::new(),
            body_text: String::new(),
            quoted_html: None,
            quoted_text: None,
            in_reply_to: None,
            references: None,
            attachments: vec![],
            status: DraftStatus::Local,
            last_error: None,
            scheduled_at: None,
            remind_at: None,
            gmail: None,
            created_at: now,
            updated_at: now,
        };
        if let (Some(thread_id), true) = (thread_id, mode != ComposeMode::New) {
            let (a, t) = (account_id.to_string(), thread_id.clone());
            let detail = inner
                .db
                .read(move |c| threads::get_thread(c, &a, &t))
                .await?
                .ok_or_else(|| CoreError::NotFound(format!("thread {thread_id}")))?;
            let source = detail
                .messages
                .iter()
                .rev()
                .find(|m| !m.label_ids.iter().any(|l| l == "DRAFT"))
                .or(detail.messages.last())
                .ok_or_else(|| CoreError::NotFound("message".into()))?;
            let reply = build_reply(
                source,
                mode,
                &ctx.email,
                &format_quote_date(source.received_at),
            );
            // Replying again picks up the reply already started there, addressed per this mode.
            if matches!(mode, ComposeMode::Reply | ComposeMode::ReplyAll) {
                let (a, t) = (account_id.to_string(), thread_id.clone());
                if let Some(mut existing) = inner
                    .db
                    .read(move |c| meta::thread_draft(c, &a, &t))
                    .await?
                {
                    existing.to = reply.to;
                    existing.cc = reply.cc;
                    return Ok(existing);
                }
            }
            draft.to = reply.to;
            draft.cc = reply.cc;
            draft.subject = reply.subject;
            draft.attachments = quoted_attachments(source, mode, &reply.quoted_html);
            draft.quoted_html = Some(reply.quoted_html);
            draft.quoted_text = Some(reply.quoted_text);
            draft.in_reply_to = reply.in_reply_to;
            draft.references = reply.references;
            if mode != ComposeMode::Forward {
                draft.thread_id = Some(detail.thread.id.clone());
            }
        }
        if mode == ComposeMode::New {
            let id = account_id.to_string();
            let signature = inner.db.read(move |c| meta::signature(c, &id)).await?;
            append_signature(&mut draft, &signature);
        }
        Ok(draft)
    }

    /// The newest message for the clipboard, or with `whole` every message in the thread.
    pub async fn copy_thread(
        &self,
        account_id: &str,
        thread_id: &str,
        whole: bool,
    ) -> CoreResult<CopiedMail> {
        let (a, t) = (account_id.to_string(), thread_id.to_string());
        let detail = self
            .inner()
            .db
            .read(move |c| super::send::thread_with_sending(c, &a, &t))
            .await?
            .ok_or_else(|| CoreError::NotFound(format!("thread {thread_id}")))?;
        let live: Vec<_> = detail
            .messages
            .iter()
            .filter(|m| !detail.trashed_message_ids.contains(&m.id))
            .collect();
        let messages = match (whole, live.last()) {
            (_, None) => return Err(CoreError::NotFound("message".into())),
            (false, Some(&last)) => vec![last],
            (true, _) => live,
        };
        let dates: Vec<String> = messages
            .iter()
            .map(|m| format_copy_date(m.received_at))
            .collect();
        Ok(copy_messages(&messages, &dates))
    }

    /// A new draft holding pasted mail above the signature.
    pub async fn compose_pasted(
        &self,
        account_id: &str,
        subject: String,
        text: String,
    ) -> CoreResult<Draft> {
        let mut draft = self.compose(account_id, ComposeMode::New, None).await?;
        seed_draft(&mut draft, &subject, &text);
        Ok(draft)
    }

    /// A new draft addressed by a clicked `mailto:` link.
    pub async fn compose_mailto(&self, account_id: &str, url: &str) -> CoreResult<Draft> {
        let mut draft = self.compose(account_id, ComposeMode::New, None).await?;
        fill_from_mailto(&mut draft, url);
        Ok(draft)
    }

    pub async fn save_draft(&self, mut draft: Draft) -> CoreResult<Draft> {
        normalize_recipients(&mut draft);
        draft.updated_at = now_ms();
        if draft.status == DraftStatus::Error {
            draft.status = DraftStatus::Local;
        }
        let (previous, saved) = self
            .inner()
            .db
            .write(move |tx| {
                let previous = meta::save_client_draft(tx, &mut draft)?;
                Ok((previous, draft))
            })
            .await?;
        let draft = saved;
        self.inner().emit(CoreEvent::DraftsChanged);
        self.inner().scheduler_wake.notify_one();
        // The row says "Draft to …", so it changes when the reply appears or its addressee does.
        if previous.is_none_or(|p| draft_recipient(&p) != draft_recipient(&draft)) {
            self.reply_draft_changed(&draft);
        }
        Ok(draft)
    }

    /// Leaving the composer: keeps a draft with something in it, drops one without.
    /// `edited`: typed in since its last save. If not, what's stored stands, so closing an
    /// untouched composer can't undo an edit pulled in from another client meanwhile.
    pub async fn close_draft(&self, draft: Draft, edited: bool) -> CoreResult<Option<Draft>> {
        let editable = matches!(draft.status, DraftStatus::Local | DraftStatus::Error);
        if !edited && editable {
            let id = draft.id.clone();
            match self
                .inner()
                .db
                .read(move |c| meta::get_draft(c, &id))
                .await?
            {
                Some(stored) if draft_has_content(&stored) => return Ok(Some(stored)),
                Some(_) => {
                    self.delete_draft(&draft.id).await?;
                    return Ok(None);
                }
                // Gone (sent or discarded elsewhere): an untouched copy doesn't bring it back.
                None => return Ok(None),
            }
        }
        if draft_has_content(&draft) || !editable {
            self.inner()
                .drafts_closed
                .lock()
                .unwrap()
                .insert(draft.id.clone());
            return Ok(Some(self.save_draft(draft).await?));
        }
        self.delete_draft(&draft.id).await?;
        Ok(None)
    }

    /// New mail being written, for the top of the inbox; replies show on their threads.
    pub async fn loose_drafts(&self, account_ids: Vec<String>) -> CoreResult<Vec<Draft>> {
        let mut drafts = self.drafts(account_ids).await?;
        drafts.retain(|d| {
            d.thread_id.is_none()
                && matches!(d.status, DraftStatus::Local | DraftStatus::Error)
                && draft_listed(d)
        });
        drafts.sort_by_key(|d| std::cmp::Reverse(d.updated_at));
        Ok(drafts)
    }

    /// A reply appearing or going away changes its thread's row.
    pub(super) fn reply_draft_changed(&self, draft: &Draft) {
        if let Some(thread_id) = &draft.thread_id {
            self.inner().emit(CoreEvent::ThreadsChanged {
                account_id: draft.account_id.clone(),
                thread_ids: vec![thread_id.clone()],
            });
        }
    }

    pub async fn draft(&self, draft_id: String) -> CoreResult<Option<Draft>> {
        Ok(self
            .inner()
            .db
            .read(move |c| meta::get_draft(c, &draft_id))
            .await?)
    }

    /// The reply being written on a thread, reopened under it when the thread opens.
    pub async fn thread_draft(
        &self,
        account_id: String,
        thread_id: String,
    ) -> CoreResult<Option<Draft>> {
        Ok(self
            .inner()
            .db
            .read(move |c| meta::thread_draft(c, &account_id, &thread_id))
            .await?)
    }

    pub async fn drafts(&self, account_ids: Vec<String>) -> CoreResult<Vec<Draft>> {
        let ids = if account_ids.is_empty() {
            self.inner().db.read(meta::account_ids).await?
        } else {
            account_ids
        };
        let mut drafts = self
            .inner()
            .db
            .read(move |c| meta::list_drafts(c, &ids))
            .await?;
        drafts.retain(draft_listed);
        Ok(drafts)
    }

    pub async fn delete_draft(&self, draft_id: &str) -> CoreResult<()> {
        let id = draft_id.to_string();
        let deleted = self
            .inner()
            .db
            .write(move |tx| {
                let draft = meta::get_draft(tx, &id)?;
                meta::delete_draft(tx, &id)?;
                Ok(draft)
            })
            .await?;
        self.inner().emit(CoreEvent::DraftsChanged);
        if let Some(draft) = deleted {
            self.reply_draft_changed(&draft);
            if draft.gmail.is_some() {
                self.inner().scheduler_wake.notify_one();
            }
        }
        delete_orphan_blobs(self.inner()).await;
        Ok(())
    }

    /// Stores a picked file; put the returned attachment on the draft and save it.
    pub async fn add_attachment(
        &self,
        filename: String,
        mime_type: String,
        data: Vec<u8>,
    ) -> CoreResult<DraftAttachment> {
        let id = uuid::Uuid::new_v4().to_string();
        let size = data.len() as u64;
        let (blob_id, now) = (id.clone(), now_ms());
        self.inner()
            .db
            .write(move |tx| meta::put_blob(tx, &blob_id, &data, now))
            .await?;
        Ok(DraftAttachment {
            filename,
            mime_type,
            size,
            blob_id: Some(id),
            source: None,
        })
    }

    /// Queues a send after `delay_ms` (undo window or send-later).
    pub async fn send_draft(&self, mut draft: Draft, delay_ms: i64) -> CoreResult<Draft> {
        normalize_recipients(&mut draft);
        if draft.to.is_empty() && draft.cc.is_empty() && draft.bcc.is_empty() {
            return Err(CoreError::Invalid("Add at least one recipient".into()));
        }
        if let Some(bad) = [&draft.to, &draft.cc, &draft.bcc]
            .into_iter()
            .flatten()
            .find(|r| !crate::mime::is_deliverable(r))
        {
            return Err(CoreError::Invalid(format!(
                "“{bad}” isn’t an email address"
            )));
        }
        // Forwarded attachments are fetched now so the send doesn't depend on the source later.
        // Offline, the send fetches them once it can go out.
        let ctx = self.inner().account(&draft.account_id)?;
        match self.fetch_attachments(&ctx, &mut draft).await {
            Err(e) if !e.is_transient() => return Err(e),
            _ => {}
        }
        let now = now_ms();
        let send_at = now + delay_ms.max(0);
        if draft.remind_at.is_some_and(|at| at <= send_at) {
            return Err(CoreError::Invalid(
                "The reminder is before this sends. Pick a later one.".into(),
            ));
        }
        draft.status = DraftStatus::Scheduled;
        draft.scheduled_at = Some(send_at);
        draft.updated_at = now;
        draft.last_error = None;
        let draft = self
            .inner()
            .db
            .write(move |tx| {
                meta::save_client_draft(tx, &mut draft)?;
                Ok(draft)
            })
            .await?;
        self.inner().emit(CoreEvent::DraftsChanged);
        self.reply_draft_changed(&draft);
        self.inner().scheduler_wake.notify_one();
        Ok(draft)
    }

    /// Copies attachments that only point at a Gmail message into local blobs.
    pub(super) async fn fetch_attachments(
        &self,
        ctx: &AccountCtx,
        draft: &mut Draft,
    ) -> CoreResult<()> {
        for a in draft.attachments.iter_mut() {
            if let (None, Some(src)) = (&a.blob_id, &a.source) {
                let data = self.source_bytes(ctx, src).await?;
                let (id, now) = (uuid::Uuid::new_v4().to_string(), now_ms());
                let blob_id = id.clone();
                self.inner()
                    .db
                    .write(move |tx| meta::put_blob(tx, &blob_id, &data, now))
                    .await?;
                a.blob_id = Some(id);
            }
        }
        Ok(())
    }

    async fn source_bytes(&self, ctx: &AccountCtx, src: &Attachment) -> CoreResult<Vec<u8>> {
        match &src.attachment_id {
            Some(id) => self.attachment_bytes(ctx, &src.message_id, id).await,
            // Drafts saved before parts had ids of their own.
            None => {
                let part_id = src
                    .id
                    .strip_prefix(&format!("{}:", src.message_id))
                    .unwrap_or(&src.id);
                self.part_bytes(ctx, &src.message_id, part_id).await
            }
        }
    }

    pub(super) async fn attachment_bytes(
        &self,
        ctx: &AccountCtx,
        message_id: &str,
        attachment_id: &str,
    ) -> CoreResult<Vec<u8>> {
        if let Some(id) = attachment_id.strip_prefix(BLOB_ATTACHMENT_PREFIX) {
            let id = id.to_string();
            let blob = self
                .inner()
                .db
                .read(move |c| meta::get_blob(c, &id))
                .await?;
            return blob.ok_or_else(|| CoreError::NotFound("attachment".into()));
        }
        match attachment_id.strip_prefix(PART_ATTACHMENT_PREFIX) {
            Some(part_id) => self.part_bytes(ctx, message_id, part_id).await,
            None => Ok(ctx.gmail.get_attachment(message_id, attachment_id).await?),
        }
    }

    /// Bytes Gmail put in the message itself instead of behind an attachment id.
    async fn part_bytes(
        &self,
        ctx: &AccountCtx,
        message_id: &str,
        part_id: &str,
    ) -> CoreResult<Vec<u8>> {
        let missing = || CoreError::NotFound("attachment".into());
        let (a, m) = (ctx.id.clone(), message_id.to_string());
        let thread_id: String = self
            .inner()
            .db
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT thread_id FROM messages WHERE account_id = ?1 AND id = ?2",
                    [a, m],
                    |r| r.get(0),
                )?)
            })
            .await?;
        let thread = ctx
            .gmail
            .get_thread(&thread_id, ThreadFormat::Full)
            .await?
            .ok_or_else(missing)?;
        let data = thread
            .messages
            .iter()
            .filter(|m| m.id == message_id)
            .filter_map(|m| m.payload.as_ref())
            .find_map(|p| inline_part_data(p, part_id))
            .ok_or_else(missing)?;
        decode_base64url(data).ok_or_else(missing)
    }

    // ---- snippets ----

    pub async fn snippets(&self, account_ids: Vec<String>) -> CoreResult<Vec<Snippet>> {
        let ids = if account_ids.is_empty() {
            self.inner().db.read(meta::account_ids).await?
        } else {
            account_ids
        };
        Ok(self
            .inner()
            .db
            .read(move |c| meta::list_snippets(c, &ids))
            .await?)
    }

    /// Creates the snippet when `id` is None, otherwise updates it.
    pub async fn save_snippet(
        &self,
        id: Option<String>,
        account_id: String,
        name: String,
        body: String,
    ) -> CoreResult<Snippet> {
        let now = now_ms();
        let snippet = Snippet {
            id: id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            account_id,
            name,
            body,
            created_at: now,
            updated_at: now,
        };
        let saved = snippet.clone();
        self.inner()
            .db
            .write(move |tx| meta::save_snippet(tx, &saved))
            .await?;
        Ok(snippet)
    }

    pub async fn delete_snippet(&self, id: &str) -> CoreResult<()> {
        let id = id.to_string();
        Ok(self
            .inner()
            .db
            .write(move |tx| meta::delete_snippet(tx, &id))
            .await?)
    }

    // ---- snooze ----

    /// A typed time ("8 am", "3 days", "aug 7") as a timestamp, or None.
    pub fn parse_when(&self, text: &str) -> Option<Timestamp> {
        let now = now_ms();
        match parse_when(text, chrono::Local::now().naive_local(), |at| {
            future_instant(at, now).is_some()
        })? {
            When::In(span) => Some(now + span.num_milliseconds()),
            When::At(at) => future_instant(at, now),
        }
    }

    pub fn snooze_presets(&self) -> Vec<(SnoozePreset, Timestamp)> {
        let now = chrono::Local::now();
        snooze_presets(now.naive_local())
            .into_iter()
            .filter_map(|p| {
                let naive = chrono::DateTime::from_timestamp(p.wake_at_local, 0)?.naive_utc();
                let utc = chrono::Local
                    .from_local_datetime(&naive)
                    .earliest()?
                    .timestamp_millis();
                Some((p, utc))
            })
            .collect()
    }

    pub async fn snooze(
        &self,
        account_id: &str,
        thread_id: &str,
        wake_at: Timestamp,
        kind: SnoozeKind,
    ) -> CoreResult<()> {
        let (a, t) = (account_id.to_string(), thread_id.to_string());
        let last_message = self
            .inner()
            .db
            .read(move |c| {
                Ok(threads::get_thread(c, &a, &t)?
                    .and_then(|d| d.messages.last().map(|m| m.id.clone())))
            })
            .await?;
        let snooze = Snooze {
            id: uuid::Uuid::new_v4().to_string(),
            account_id: account_id.to_string(),
            thread_id: thread_id.to_string(),
            kind,
            wake_at,
            created_at: now_ms(),
            note: None,
            last_message_id_at_creation: last_message,
        };
        self.inner()
            .db
            .write(move |tx| meta::set_snooze(tx, &snooze))
            .await?;
        self.inner().emit(CoreEvent::ThreadsChanged {
            account_id: account_id.to_string(),
            thread_ids: vec![thread_id.to_string()],
        });
        self.inner().emit(CoreEvent::AccountsChanged);
        self.inner().scheduler_wake.notify_one();
        Ok(())
    }

    pub async fn unsnooze(&self, account_id: &str, thread_id: &str) -> CoreResult<()> {
        let (a, t) = (account_id.to_string(), thread_id.to_string());
        self.inner()
            .db
            .write(move |tx| meta::cancel_snooze(tx, &a, &t))
            .await?;
        self.inner().emit(CoreEvent::ThreadsChanged {
            account_id: account_id.to_string(),
            thread_ids: vec![thread_id.to_string()],
        });
        Ok(())
    }
}

/// The first instant after `now` showing local time `at`. A repeated hour has two, the first
/// maybe past; a skipped hour has none, so it moves an hour on. The browser's resolver never
/// reports a gap, so each instant is checked by converting back.
fn future_instant(at: chrono::NaiveDateTime, now: Timestamp) -> Option<Timestamp> {
    let instants = |local: chrono::NaiveDateTime| {
        let resolved = chrono::Local.from_local_datetime(&local);
        [resolved.earliest(), resolved.latest()]
            .into_iter()
            .flatten()
            .filter(move |i| i.naive_local() == local)
            .map(|i| i.timestamp_millis())
            .collect::<Vec<_>>()
    };
    let mut found = instants(at);
    if found.is_empty() {
        found = instants(at + chrono::Duration::hours(1));
    }
    found.into_iter().find(|i| *i > now)
}

/// UIs pass recipient fields as typed; the core owns splitting them into addresses.
fn normalize_recipients(draft: &mut Draft) {
    for field in [&mut draft.to, &mut draft.cc, &mut draft.bcc] {
        *field = field.iter().flat_map(|v| split_recipients(v)).collect();
    }
}
