use std::collections::HashMap;
use std::sync::Arc;

use bolty_model::Timestamp;
use bolty_model::actions::{RemoteCall, ThreadAction};
use bolty_model::events::CoreEvent;
use serde::{Deserialize, Serialize};
use tracing::warn;

use super::account::AccountCtx;
use super::{Engine, Inner, now_ms};
use crate::error::{CoreError, CoreResult};
use crate::store::{meta, threads};

const RETRY_BASE_MS: i64 = 30_000;
const OFFLINE_RETRY_MS: i64 = 60_000;
const MAX_ATTEMPTS: u32 = 10;
const RETRY_MAX_MS: i64 = 10 * 60_000;
pub const OP_THREAD_ACTION: &str = "thread-action";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadActionOp {
    pub mutation_id: String,
    pub thread_ids: Vec<String>,
    pub action: ThreadAction,
}

pub fn retry_delay_ms(retry_count: u32) -> i64 {
    (RETRY_BASE_MS << retry_count.min(8)).min(RETRY_MAX_MS)
}

async fn apply_remote(ctx: &AccountCtx, op: &ThreadActionOp) -> CoreResult<()> {
    let call = op.action.remote_call();
    for id in &op.thread_ids {
        let result = match &call {
            RemoteCall::Modify(change) => {
                ctx.gmail
                    .modify_thread(id, &change.add, &change.remove)
                    .await
            }
            RemoteCall::Trash => ctx.gmail.trash_thread(id).await,
            RemoteCall::Untrash(change) => match ctx.gmail.untrash_thread(id).await {
                Ok(()) => {
                    ctx.gmail
                        .modify_thread(id, &change.add, &change.remove)
                        .await
                }
                Err(e) => Err(e),
            },
            RemoteCall::None => Ok(()),
        };
        match result {
            Ok(()) => {}
            // Already gone remotely: nothing left to apply.
            Err(e) if e.is_not_found() => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Drains the account's queued actions in FIFO order. An op waits for any earlier op on the same
/// thread, so a retrying older action can't be overtaken by a newer one.
/// Returns whether any queued op was attempted, so callers only report state that changed.
pub async fn drain(inner: &Arc<Inner>, ctx: &Arc<AccountCtx>) -> bool {
    let _guard = ctx.queue_lock.lock().await;
    let account_id = ctx.id.clone();
    let Ok(ops) = inner
        .db
        .read(move |c| meta::queued_ops(c, &account_id))
        .await
    else {
        return false;
    };
    let mut attempted = false;
    let mut waiting: HashMap<String, Timestamp> = HashMap::new();
    for (op, next_attempt) in ops {
        let id = op.id.clone();
        let payload = if op.kind == OP_THREAD_ACTION {
            serde_json::from_str::<ThreadActionOp>(&op.payload).ok()
        } else {
            None
        };
        let Some(payload) = payload else {
            let _ = inner.db.write(move |tx| meta::remove_op(tx, &id)).await;
            continue;
        };
        let after = payload
            .thread_ids
            .iter()
            .filter_map(|t| waiting.get(t))
            .copied()
            .max();
        let due_at = after.map_or(next_attempt, |t| t.max(next_attempt));
        if due_at > now_ms() {
            if due_at > next_attempt {
                let id = id.clone();
                let _ = inner
                    .db
                    .write(move |tx| meta::defer_op(tx, &id, due_at))
                    .await;
            }
            hold(&mut waiting, &payload, due_at);
            continue;
        }
        attempted = true;
        match apply_remote(ctx, &payload).await {
            Ok(()) => {
                let (account_id, mutation_id, now) =
                    (ctx.id.clone(), payload.mutation_id.clone(), now_ms());
                let _ = inner
                    .db
                    .write(move |tx| {
                        threads::settle_mutation(tx, &account_id, &mutation_id, now)?;
                        meta::remove_op(tx, &id)
                    })
                    .await;
            }
            // Signed out: the op stays queued until the account is active again.
            Err(_) if inner.account(&ctx.id).is_err() => return true,
            // Offline: no try counted, so a long flight doesn't undo what was done on it.
            Err(e) if e.is_unanswered() => {
                let next = now_ms() + OFFLINE_RETRY_MS;
                let _ = inner
                    .db
                    .write(move |tx| meta::defer_op(tx, &id, next))
                    .await;
                hold(&mut waiting, &payload, next);
            }
            Err(e) if e.is_transient() && op.retry_count + 1 < MAX_ATTEMPTS => {
                let next = now_ms() + retry_delay_ms(op.retry_count);
                let msg = e.to_string();
                let _ = inner
                    .db
                    .write(move |tx| meta::fail_op(tx, &id, &msg, next))
                    .await;
                hold(&mut waiting, &payload, next);
            }
            Err(e) => {
                warn!(account = %ctx.id, error = %e, "action failed; rolling back");
                let (account_id, mutation_id) = (ctx.id.clone(), payload.mutation_id.clone());
                let _ = inner
                    .db
                    .write(move |tx| {
                        threads::discard_mutation(tx, &account_id, &mutation_id)?;
                        meta::remove_op(tx, &id)
                    })
                    .await;
                ctx.live.lock().unwrap().last_error = Some(format!("Couldn't apply change: {e}"));
                let _ = super::sync::hydrate(inner, ctx, &payload.thread_ids).await;
            }
        }
    }
    if attempted && let Ok(state) = inner.sync_state(ctx) {
        inner.emit(CoreEvent::SyncStateChanged { state });
    }
    attempted
}

fn hold(waiting: &mut HashMap<String, Timestamp>, op: &ThreadActionOp, until: Timestamp) {
    for t in &op.thread_ids {
        let slot = waiting.entry(t.clone()).or_insert(until);
        *slot = (*slot).max(until);
    }
}

/// Retries queued operations that are due.
pub async fn process_queue(inner: &Arc<Inner>) {
    for ctx in inner.account_list() {
        drain(inner, &ctx).await;
    }
}

impl Engine {
    /// Applies an action optimistically and returns once the local store reflects it.
    pub async fn perform(
        &self,
        account_id: &str,
        thread_ids: Vec<String>,
        action: ThreadAction,
    ) -> CoreResult<()> {
        // Draft rows in the list aren't threads: trashing one discards it (Undo restores it),
        // other actions pass it by.
        let mut thread_ids = thread_ids;
        let mut draft_ids = Vec::new();
        for id in std::mem::take(&mut thread_ids) {
            let lookup = id.clone();
            let stored = self
                .inner()
                .db
                .read(move |c| {
                    Ok(meta::get_draft(c, &lookup)?.is_some_and(|d| d.thread_id.is_none()))
                })
                .await?;
            let trashed = self
                .inner()
                .trashed_drafts
                .lock()
                .unwrap()
                .contains_key(&id);
            if stored || trashed {
                draft_ids.push(id)
            } else {
                thread_ids.push(id)
            }
        }
        match action {
            ThreadAction::Trash => {
                for id in &draft_ids {
                    let lookup = id.clone();
                    if let Some(d) = self
                        .inner()
                        .db
                        .read(move |c| meta::get_draft(c, &lookup))
                        .await?
                    {
                        self.inner()
                            .trashed_drafts
                            .lock()
                            .unwrap()
                            .insert(id.clone(), d);
                    }
                    self.delete_draft(id).await?;
                }
            }
            ThreadAction::Restore | ThreadAction::MoveToInbox => {
                // Not while a push is deleting its Gmail copy: either that delete is still queued
                // (and gets cancelled) or it's done (and the draft goes back up).
                let _turn = self.inner().draft_sync.lock().await;
                for id in &draft_ids {
                    let Some(mut d) = self.inner().trashed_drafts.lock().unwrap().remove(id) else {
                        continue;
                    };
                    // Undo shouldn't wait on a typing pause to go back up.
                    self.inner()
                        .drafts_closed
                        .lock()
                        .unwrap()
                        .insert(d.id.clone());
                    self.inner()
                        .db
                        .write(move |tx| {
                            // Still queued for deletion in Gmail: cancel that and keep the copy.
                            // Otherwise it goes back up as a new one.
                            if let Some(g) = &d.gmail {
                                let queued = meta::pending_draft_deletes(tx)?
                                    .contains(&(d.account_id.clone(), g.draft_id.clone()));
                                if queued {
                                    meta::clear_draft_delete(tx, &d.account_id, &g.draft_id)?;
                                } else {
                                    d.gmail = None;
                                }
                            }
                            meta::save_draft(tx, &d)
                        })
                        .await?;
                    self.inner().emit(CoreEvent::DraftsChanged);
                    self.inner().scheduler_wake.notify_one();
                }
            }
            _ => {}
        }
        if thread_ids.is_empty() {
            return Ok(());
        }
        let inner = self.inner().clone();
        let ctx = inner.account(account_id)?;
        let mutation_id = uuid::Uuid::new_v4().to_string();
        let change = action.local_change();
        let mute = action.mute();
        let op = ThreadActionOp {
            mutation_id: mutation_id.clone(),
            thread_ids: thread_ids.clone(),
            action,
        };
        let pending = meta::PendingOp {
            id: mutation_id.clone(),
            account_id: account_id.to_string(),
            kind: OP_THREAD_ACTION.into(),
            payload: serde_json::to_string(&op).map_err(|e| CoreError::Invalid(e.to_string()))?,
            retry_count: 0,
        };
        let (aid, ids, mid, now) = (account_id.to_string(), thread_ids, mutation_id, now_ms());
        let touched = inner
            .db
            .write(move |tx| {
                let touched =
                    threads::apply_local_mutation(tx, &aid, &ids, &mid, &change, mute, now)?;
                meta::enqueue_op(tx, &pending, now, now)?;
                Ok(touched)
            })
            .await?;
        inner.emit(CoreEvent::ThreadsChanged {
            account_id: account_id.to_string(),
            thread_ids: touched,
        });
        inner.emit(CoreEvent::AccountsChanged);

        bolty_rt::spawn(async move {
            drain(&inner, &ctx).await;
            // Picks up a retry time the drain may have set; the scheduler must not wake itself.
            inner.scheduler_wake.notify_one();
        });
        Ok(())
    }
}
