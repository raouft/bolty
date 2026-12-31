//! Which sent mail reports views, and the views reported.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bolty_model::trackers::own_token;
use bolty_model::{Message, MessageViews, Timestamp};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use super::db::StoreResult;

/// What the relay knows a token by.
pub fn token_hash(token: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(token.as_bytes()))
}

/// Notes the tracked mail among a thread's messages. Read from the mail itself, so every device
/// signed in to the account shows its views.
pub(super) fn index(conn: &Connection, messages: &[Message]) -> StoreResult<()> {
    for m in messages {
        if !m.label_ids.iter().any(|l| l == "SENT") {
            continue;
        }
        if let Some(token) = own_token(&m.body_html) {
            conn.prepare_cached(
                "INSERT OR REPLACE INTO tracked_mail (account_id, token_hash, thread_id, message_id)
                 VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![m.account_id, token_hash(token), m.thread_id, m.id])?;
        }
    }
    Ok(())
}

pub(super) fn forget_thread(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
) -> StoreResult<()> {
    conn.prepare_cached("DELETE FROM tracked_mail WHERE account_id = ?1 AND thread_id = ?2")?
        .execute([account_id, thread_id])?;
    Ok(())
}

/// Adds one view and returns the thread it was on, once that is known.
pub fn record(
    conn: &Connection,
    account_id: &str,
    token_hash: &str,
    at: Timestamp,
) -> StoreResult<Option<String>> {
    conn.prepare_cached(
        "INSERT OR IGNORE INTO mail_opens (account_id, token_hash, at) VALUES (?1, ?2, ?3)",
    )?
    .execute(params![account_id, token_hash, at])?;
    Ok(conn
        .prepare_cached(
            "SELECT thread_id FROM tracked_mail WHERE account_id = ?1 AND token_hash = ?2",
        )?
        .query_row([account_id, token_hash], |r| r.get(0))
        .optional()?)
}

pub fn for_thread(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
) -> StoreResult<Vec<MessageViews>> {
    let mut stmt = conn.prepare_cached(
        "SELECT t.message_id, o.at FROM tracked_mail t
         LEFT JOIN mail_opens o ON o.account_id = t.account_id AND o.token_hash = t.token_hash
         WHERE t.account_id = ?1 AND t.thread_id = ?2 ORDER BY t.message_id, o.at DESC",
    )?;
    let mut rows = stmt.query([account_id, thread_id])?;
    let mut views: Vec<MessageViews> = Vec::new();
    while let Some(row) = rows.next()? {
        let message_id: String = row.get(0)?;
        if views.last().is_none_or(|v| v.message_id != message_id) {
            views.push(MessageViews {
                message_id,
                ..Default::default()
            });
        }
        if let (Some(at), Some(v)) = (row.get::<_, Option<Timestamp>>(1)?, views.last_mut()) {
            v.count += 1;
            v.first_at = Some(at);
            v.last_at = v.last_at.or(Some(at));
            v.times.push(at);
        }
    }
    Ok(views)
}
