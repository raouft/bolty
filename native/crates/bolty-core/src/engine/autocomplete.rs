use std::sync::Arc;
use std::sync::atomic::Ordering;

use bolty_model::autocomplete::{CompletionRequest, PhraseModel, ThreadWords};

use super::{Engine, Inner, now_ms};
use crate::error::CoreResult;
use crate::store::threads;
use bolty_model::Timestamp;

/// Sent messages learned from; recent ones reflect how the user writes now.
const SENT_MAIL: u32 = 3000;
const STALE_MS: i64 = 10 * 60 * 1000;

/// The model learned from sent mail and when it was built.
#[derive(Default)]
pub(crate) struct Phrases {
    model: Option<(Timestamp, Arc<PhraseModel>)>,
    /// Bumped when mail is removed, so a build that read it isn't kept.
    generation: u64,
    /// Words from the thread last replied to, until it gains or loses a message.
    thread: Option<(ThreadKey, Arc<ThreadWords>)>,
}

/// Account, thread, message count and newest message time.
type ThreadKey = (String, String, i64, Timestamp);

impl Inner {
    pub(crate) fn forget_phrases(&self) {
        let mut phrases = self.phrases.lock().unwrap();
        phrases.model = None;
        phrases.thread = None;
        phrases.generation += 1;
    }
}

async fn build(inner: &Inner) -> CoreResult<Arc<PhraseModel>> {
    let generation = inner.phrases.lock().unwrap().generation;
    let model = inner
        .db
        .read(|c| Ok(PhraseModel::build(threads::sent_mail(c, SENT_MAIL)?)))
        .await?;
    let model = Arc::new(model);
    let mut phrases = inner.phrases.lock().unwrap();
    // Mail was removed while it was read: answer nothing rather than from that mail.
    if phrases.generation != generation {
        return Ok(Arc::default());
    }
    phrases.model = Some((now_ms(), model.clone()));
    Ok(model)
}

async fn thread_words(
    inner: &Inner,
    account: String,
    thread: String,
) -> CoreResult<Arc<ThreadWords>> {
    let cached = inner.phrases.lock().unwrap().thread.clone();
    let (key, words) = inner
        .db
        .read(move |c| {
            let (count, newest) = threads::thread_version(c, &account, &thread)?;
            let key = (account, thread, count, newest);
            let words = match cached {
                Some((cached_key, words)) if cached_key == key => words,
                _ => Arc::new(ThreadWords::new(&threads::thread_mail(
                    c,
                    &key.0,
                    &key.1,
                    Timestamp::MAX,
                )?)),
            };
            Ok((key, words))
        })
        .await?;
    // A removed account's thread has no messages left, so its key never matches again.
    inner.phrases.lock().unwrap().thread = Some((key, words.clone()));
    Ok(words)
}

impl Engine {
    /// Ghost text to show after the caret in the message body, if any.
    pub async fn complete(&self, request: CompletionRequest) -> CoreResult<Option<String>> {
        let inner = self.inner();
        let cached = inner.phrases.lock().unwrap().model.clone();
        let model = match cached {
            None => build(inner).await?,
            Some((built, model)) => {
                // Serve the old model while a fresh one builds, so typing never waits on it.
                if now_ms() - built > STALE_MS
                    && !inner.phrases_building.swap(true, Ordering::AcqRel)
                {
                    let inner = inner.clone();
                    drop(bolty_rt::spawn(async move {
                        if let Err(e) = build(&inner).await {
                            tracing::warn!(error = %e, "could not refresh completions");
                        }
                        inner.phrases_building.store(false, Ordering::Release);
                    }));
                }
                model
            }
        };
        let thread = match (&request.account_id, &request.thread_id) {
            (Some(account), Some(thread)) => {
                thread_words(inner, account.clone(), thread.clone()).await?
            }
            _ => Arc::default(),
        };
        Ok(model.complete(&request, &thread))
    }
}
