use std::collections::BTreeMap;

use bolty_model::settings::Settings;
use bolty_model::{
    Account, AccountSummary, Draft, DraftStatus, Label, LabelRef, Mailbox, Snippet, Snooze,
    SnoozeKind, SyncStatus, SystemMailbox, Timestamp,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};

use super::db::StoreResult;

// ---- accounts ----

pub fn upsert_account(conn: &Connection, a: &Account) -> StoreResult<()> {
    conn.execute(
        "INSERT INTO accounts (id, email, display_name, avatar_url, scopes, last_active_at, connected_at, sort_order)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, (SELECT COALESCE(MAX(sort_order), -1) + 1 FROM accounts))
         ON CONFLICT (id) DO UPDATE SET email = excluded.email, display_name = excluded.display_name,
           avatar_url = COALESCE(excluded.avatar_url, accounts.avatar_url), scopes = excluded.scopes,
           last_active_at = excluded.last_active_at, needs_sign_in = 0",
        params![a.id, a.email, a.display_name, a.avatar_url, serde_json::to_string(&a.scopes)?, a.last_active_at, a.connected_at],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO sync_state (account_id) VALUES (?1)",
        [&a.id],
    )?;
    Ok(())
}

pub fn mark_needs_sign_in(conn: &Connection, account_id: &str) -> StoreResult<()> {
    conn.execute(
        "UPDATE accounts SET needs_sign_in = 1 WHERE id = ?1",
        [account_id],
    )?;
    Ok(())
}

pub fn update_profile(
    conn: &Connection,
    account_id: &str,
    display_name: &str,
    avatar_url: Option<&str>,
) -> StoreResult<()> {
    conn.execute(
        "UPDATE accounts SET display_name = ?2, avatar_url = ?3 WHERE id = ?1",
        params![account_id, display_name, avatar_url],
    )?;
    Ok(())
}

pub fn account_ids(conn: &Connection) -> StoreResult<Vec<String>> {
    let mut stmt = conn.prepare_cached("SELECT id FROM accounts ORDER BY sort_order")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The order `requested` implies: unknown and repeated ids dropped, missing ones kept in current order.
pub fn normalized_account_order(current: &[String], requested: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(current.len());
    for id in requested {
        if current.contains(id) && !out.contains(id) {
            out.push(id.clone());
        }
    }
    let missing: Vec<String> = current
        .iter()
        .filter(|id| !out.contains(id))
        .cloned()
        .collect();
    out.extend(missing);
    out
}

pub fn set_account_order(conn: &Connection, requested: &[String]) -> StoreResult<()> {
    let ordered = normalized_account_order(&account_ids(conn)?, requested);
    let mut stmt = conn.prepare_cached("UPDATE accounts SET sort_order = ?2 WHERE id = ?1")?;
    for (i, id) in ordered.iter().enumerate() {
        stmt.execute(params![id, i as i64])?;
    }
    Ok(())
}

pub fn get_account(conn: &Connection, id: &str) -> StoreResult<Option<Account>> {
    Ok(conn
        .query_row(
            "SELECT id, email, display_name, avatar_url, scopes, last_active_at, connected_at FROM accounts WHERE id = ?1",
            [id],
            |r| {
                let scopes: String = r.get(4)?;
                Ok(Account {
                    id: r.get(0)?,
                    email: r.get(1)?,
                    display_name: r.get(2)?,
                    avatar_url: r.get(3)?,
                    scopes: serde_json::from_str(&scopes).unwrap_or_default(),
                    last_active_at: r.get(5)?,
                    connected_at: r.get(6)?,
                })
            },
        )
        .optional()?)
}

pub fn list_accounts(conn: &Connection, now: Timestamp) -> StoreResult<Vec<AccountSummary>> {
    let mut stmt = conn.prepare_cached(
        "SELECT a.id, a.email, a.display_name, a.avatar_url, a.last_active_at, a.needs_sign_in,
           (SELECT COUNT(*) FROM threads t WHERE t.account_id = a.id AND t.inbox = 1
              AND t.unread = 1 AND (t.snoozed_until IS NULL OR t.snoozed_until <= ?1))
         FROM accounts a ORDER BY a.sort_order",
    )?;
    let rows = stmt.query_map([now], |r| {
        Ok(AccountSummary {
            id: r.get(0)?,
            email: r.get(1)?,
            display_name: r.get(2)?,
            avatar_url: r.get(3)?,
            last_active_at: r.get(4)?,
            needs_sign_in: r.get(5)?,
            unread_count: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn delete_account(conn: &Connection, account_id: &str) -> StoreResult<()> {
    conn.execute(
        "DELETE FROM threads_fts WHERE rowid IN (SELECT rowid FROM threads WHERE account_id = ?1)",
        [account_id],
    )?;
    for table in ["thread_labels", "local_mutations", "draft_deletes"] {
        conn.execute(
            &format!("DELETE FROM {table} WHERE account_id = ?1"),
            [account_id],
        )?;
    }
    conn.execute(
        "DELETE FROM attachment_blobs WHERE id IN (
           SELECT a.value ->> '$.blob_id' FROM drafts, json_each(drafts.data, '$.attachments') AS a
           WHERE drafts.account_id = ?1 AND a.value ->> '$.blob_id' IS NOT NULL)",
        [account_id],
    )?;
    conn.execute("DELETE FROM signatures WHERE account_id = ?1", [account_id])?;
    conn.execute("DELETE FROM accounts WHERE id = ?1", [account_id])?;
    kv_delete(conn, &metadata_key(account_id))?;
    kv_delete(conn, &format!("views_cursor:{account_id}"))
}

pub fn metadata_key(account_id: &str) -> String {
    format!("metadata_refreshed_at:{account_id}")
}

// ---- labels & mailboxes ----

pub struct LabelCounts {
    pub label_id: String,
    pub unread: u32,
    pub total: u32,
}

/// Upserts so Gmail's cached counts survive; labels Gmail no longer lists are dropped.
pub fn replace_labels(conn: &Connection, account_id: &str, labels: &[Label]) -> StoreResult<()> {
    for l in labels {
        upsert_label(conn, account_id, l)?;
    }
    let keep = serde_json::to_string(&labels.iter().map(|l| l.id.as_str()).collect::<Vec<_>>())?;
    conn.execute(
        "DELETE FROM labels WHERE account_id = ?1 AND id NOT IN (SELECT value FROM json_each(?2))",
        params![account_id, keep],
    )?;
    Ok(())
}

pub fn upsert_label(conn: &Connection, account_id: &str, label: &Label) -> StoreResult<()> {
    conn.prepare_cached(
        "INSERT INTO labels (account_id, id, name, system, color) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (account_id, id) DO UPDATE SET name = excluded.name, system = excluded.system, color = excluded.color",
    )?
    .execute(params![account_id, label.id, label.name, label.system, label.color])?;
    Ok(())
}

pub fn set_label_counts(
    conn: &Connection,
    account_id: &str,
    counts: &[LabelCounts],
) -> StoreResult<()> {
    let mut stmt = conn.prepare_cached(
        "UPDATE labels SET unread_count = ?3, total_count = ?4 WHERE account_id = ?1 AND id = ?2",
    )?;
    for c in counts {
        stmt.execute(params![account_id, c.label_id, c.unread, c.total])?;
    }
    Ok(())
}

pub fn list_labels(conn: &Connection, account_id: &str) -> StoreResult<Vec<Label>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, account_id, name, system, color FROM labels WHERE account_id = ?1 ORDER BY name COLLATE NOCASE",
    )?;
    let rows = stmt.query_map([account_id], |r| {
        Ok(Label {
            id: r.get(0)?,
            account_id: r.get(1)?,
            name: r.get(2)?,
            system: r.get(3)?,
            color: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn system_label(mailbox: SystemMailbox) -> Option<&'static str> {
    match mailbox {
        SystemMailbox::Inbox => Some("INBOX"),
        SystemMailbox::Starred => Some("STARRED"),
        SystemMailbox::Sent => Some("SENT"),
        SystemMailbox::Drafts => Some("DRAFT"),
        SystemMailbox::Spam => Some("SPAM"),
        SystemMailbox::Trash => Some("TRASH"),
        SystemMailbox::Archive | SystemMailbox::All => None,
    }
}

fn mailbox_name(mailbox: SystemMailbox) -> &'static str {
    match mailbox {
        SystemMailbox::Inbox => "Inbox",
        SystemMailbox::Starred => "Starred",
        SystemMailbox::Sent => "Sent",
        SystemMailbox::Drafts => "Drafts",
        SystemMailbox::Archive => "Archive",
        SystemMailbox::Spam => "Spam",
        SystemMailbox::Trash => "Trash",
        SystemMailbox::All => "All Mail",
    }
}

/// System mailboxes use Gmail's authoritative label counts (the local cache is partial);
/// user labels merge across accounts by case-insensitive name.
pub fn list_mailboxes(conn: &Connection, account_ids: &[String]) -> StoreResult<Vec<Mailbox>> {
    let mut gmail_counts: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    let mut user: BTreeMap<String, Mailbox> = BTreeMap::new();
    let mut stmt = conn.prepare_cached(
        "SELECT l.account_id, l.id, l.name, l.system, l.unread_count, l.total_count,
           (SELECT COUNT(*) FROM thread_labels tl WHERE tl.account_id = l.account_id AND tl.label_id = l.id),
           (SELECT COUNT(*) FROM thread_labels tl JOIN threads t ON t.account_id = tl.account_id AND t.id = tl.thread_id
              WHERE tl.account_id = l.account_id AND tl.label_id = l.id AND t.unread = 1)
         FROM labels l WHERE l.account_id = ?1",
    )?;
    for account_id in account_ids {
        let rows = stmt.query_map([account_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, bool>(3)?,
                r.get::<_, u32>(4)?,
                r.get::<_, u32>(5)?,
                r.get::<_, u32>(6)?,
                r.get::<_, u32>(7)?,
            ))
        })?;
        for row in rows {
            let (account_id, id, name, system, unread, total, local_total, local_unread) = row?;
            if system {
                let entry = gmail_counts.entry(id).or_default();
                entry.0 += unread;
                entry.1 += total;
                continue;
            }
            let key = name.to_lowercase();
            let mailbox = user.entry(key).or_insert_with(|| Mailbox {
                id: bolty_model::label_mailbox_id(&name),
                name: name.clone(),
                system: None,
                label_refs: Vec::new(),
                unread_count: 0,
                total_count: 0,
            });
            mailbox.label_refs.push(LabelRef {
                account_id,
                label_id: id,
            });
            mailbox.unread_count += if total > 0 { unread } else { local_unread };
            mailbox.total_count += if total > 0 { total } else { local_total };
        }
    }

    let mut out: Vec<Mailbox> = SystemMailbox::ALL
        .iter()
        .map(|&m| {
            let (unread, total) = system_label(m)
                .and_then(|l| gmail_counts.get(l))
                .copied()
                .unwrap_or_default();
            Mailbox {
                id: m.as_str().to_string(),
                name: mailbox_name(m).to_string(),
                system: Some(m),
                label_refs: Vec::new(),
                unread_count: if m == SystemMailbox::Sent || m == SystemMailbox::Drafts {
                    0
                } else {
                    unread
                },
                total_count: total,
            }
        })
        .collect();
    out.extend(user.into_values());
    Ok(out)
}

// ---- sync state ----

#[derive(Debug, Clone, Default)]
pub struct SyncRow {
    pub history_id: Option<String>,
    pub status: Option<SyncStatus>,
    pub last_error: Option<String>,
    pub last_synced_at: Option<Timestamp>,
    pub bootstrap_completed_at: Option<Timestamp>,
}

pub fn get_sync(conn: &Connection, account_id: &str) -> StoreResult<SyncRow> {
    Ok(conn
        .query_row(
            "SELECT history_id, status, last_error, last_synced_at, bootstrap_completed_at
             FROM sync_state WHERE account_id = ?1",
            [account_id],
            |r| {
                Ok(SyncRow {
                    history_id: r.get(0)?,
                    status: r
                        .get::<_, String>(1)
                        .ok()
                        .and_then(|s| SyncStatus::parse(&s)),
                    last_error: r.get(2)?,
                    last_synced_at: r.get(3)?,
                    bootstrap_completed_at: r.get(4)?,
                })
            },
        )
        .optional()?
        .unwrap_or_default())
}

pub fn mark_synced(
    conn: &Connection,
    account_id: &str,
    history_id: Option<&str>,
    now: Timestamp,
) -> StoreResult<()> {
    conn.execute(
        "UPDATE sync_state SET history_id = COALESCE(?2, history_id), last_synced_at = ?3,
           bootstrap_completed_at = COALESCE(bootstrap_completed_at, ?3)
         WHERE account_id = ?1",
        params![account_id, history_id, now],
    )?;
    Ok(())
}

pub fn get_backfill<T: DeserializeOwned>(
    conn: &Connection,
    account_id: &str,
) -> StoreResult<Option<T>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT backfill FROM sync_state WHERE account_id = ?1",
            [account_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(raw.map(|s| serde_json::from_str(&s)).transpose()?)
}

pub fn set_backfill<T: Serialize>(
    conn: &Connection,
    account_id: &str,
    value: &T,
) -> StoreResult<()> {
    conn.execute(
        "UPDATE sync_state SET backfill = ?2 WHERE account_id = ?1",
        params![account_id, serde_json::to_string(value)?],
    )?;
    Ok(())
}

// ---- kv ----

pub fn kv_get<T: DeserializeOwned>(conn: &Connection, key: &str) -> StoreResult<Option<T>> {
    let raw: Option<String> = conn
        .query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0))
        .optional()?;
    Ok(raw.map(|s| serde_json::from_str(&s)).transpose()?)
}

pub fn kv_set<T: Serialize>(conn: &Connection, key: &str, value: &T) -> StoreResult<()> {
    conn.execute(
        "INSERT INTO kv (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, serde_json::to_string(value)?],
    )?;
    Ok(())
}

pub fn kv_delete(conn: &Connection, key: &str) -> StoreResult<()> {
    conn.execute("DELETE FROM kv WHERE key = ?1", [key])?;
    Ok(())
}

// ---- settings & signatures ----

const SETTINGS_KEY: &str = "settings";

pub fn settings(conn: &Connection) -> StoreResult<Settings> {
    Ok(kv_get(conn, SETTINGS_KEY)?.unwrap_or_default())
}

pub fn set_settings(conn: &Connection, settings: &Settings) -> StoreResult<()> {
    kv_set(conn, SETTINGS_KEY, settings)
}

pub fn signature(conn: &Connection, account_id: &str) -> StoreResult<String> {
    Ok(conn
        .query_row(
            "SELECT body FROM signatures WHERE account_id = ?1",
            [account_id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_default())
}

/// A blank body removes the row.
pub fn set_signature(conn: &Connection, account_id: &str, body: &str) -> StoreResult<()> {
    if body.is_empty() {
        conn.execute("DELETE FROM signatures WHERE account_id = ?1", [account_id])?;
    } else {
        conn.execute(
            "INSERT INTO signatures (account_id, body) VALUES (?1, ?2)
             ON CONFLICT (account_id) DO UPDATE SET body = excluded.body",
            params![account_id, body],
        )?;
    }
    Ok(())
}

// ---- recent searches ----

const RECENT_SEARCHES: &str = "recent_searches";
const RECENT_SEARCH_LIMIT: usize = 8;

pub fn recent_searches(conn: &Connection) -> StoreResult<Vec<String>> {
    Ok(kv_get(conn, RECENT_SEARCHES)?.unwrap_or_default())
}

/// Moves `query` to the front, deduplicating case-insensitively.
pub fn remember_search(conn: &Connection, query: &str) -> StoreResult<()> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(());
    }
    let mut list = recent_searches(conn)?;
    list.retain(|q| !q.eq_ignore_ascii_case(query));
    list.insert(0, query.to_string());
    list.truncate(RECENT_SEARCH_LIMIT);
    kv_set(conn, RECENT_SEARCHES, &list)
}

// ---- pending operations ----

#[derive(Debug, Clone)]
pub struct PendingOp {
    pub id: String,
    pub account_id: String,
    pub kind: String,
    pub payload: String,
    pub retry_count: u32,
}

pub fn enqueue_op(
    conn: &Connection,
    op: &PendingOp,
    next_attempt_at: Timestamp,
    now: Timestamp,
) -> StoreResult<()> {
    conn.execute(
        "INSERT OR REPLACE INTO pending_ops (id, account_id, kind, payload, status, retry_count, next_attempt_at, created_at)
         VALUES (?1, ?2, ?3, ?4, 'queued', ?5, ?6, ?7)",
        params![op.id, op.account_id, op.kind, op.payload, op.retry_count, next_attempt_at, now],
    )?;
    Ok(())
}

pub fn due_ops(conn: &Connection, account_id: &str, now: Timestamp) -> StoreResult<Vec<PendingOp>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, account_id, kind, payload, retry_count FROM pending_ops
         WHERE account_id = ?1 AND next_attempt_at <= ?2 ORDER BY created_at",
    )?;
    let rows = stmt.query_map(params![account_id, now], |r| {
        Ok(PendingOp {
            id: r.get(0)?,
            account_id: r.get(1)?,
            kind: r.get(2)?,
            payload: r.get(3)?,
            retry_count: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Every queued op for the account in FIFO order, with when it may next run.
pub fn queued_ops(conn: &Connection, account_id: &str) -> StoreResult<Vec<(PendingOp, Timestamp)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, account_id, kind, payload, retry_count, next_attempt_at FROM pending_ops
         WHERE account_id = ?1 ORDER BY created_at, rowid",
    )?;
    let rows = stmt.query_map([account_id], |r| {
        Ok((
            PendingOp {
                id: r.get(0)?,
                account_id: r.get(1)?,
                kind: r.get(2)?,
                payload: r.get(3)?,
                retry_count: r.get(4)?,
            },
            r.get(5)?,
        ))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn defer_op(conn: &Connection, id: &str, next_attempt_at: Timestamp) -> StoreResult<()> {
    conn.execute(
        "UPDATE pending_ops SET next_attempt_at = ?2 WHERE id = ?1",
        params![id, next_attempt_at],
    )?;
    Ok(())
}

/// Ops held back while Gmail couldn't be reached (never refused) run at the next pass.
pub fn expedite_unanswered_ops(conn: &Connection, now: Timestamp) -> StoreResult<()> {
    conn.execute(
        "UPDATE pending_ops SET next_attempt_at = ?1 WHERE retry_count = 0 AND next_attempt_at > ?1",
        [now],
    )?;
    Ok(())
}

pub fn fail_op(
    conn: &Connection,
    id: &str,
    error: &str,
    next_attempt_at: Timestamp,
) -> StoreResult<()> {
    conn.execute(
        "UPDATE pending_ops SET status = 'failed', retry_count = retry_count + 1, last_error = ?2, next_attempt_at = ?3
         WHERE id = ?1",
        params![id, error, next_attempt_at],
    )?;
    Ok(())
}

pub fn remove_op(conn: &Connection, id: &str) -> StoreResult<()> {
    conn.execute("DELETE FROM pending_ops WHERE id = ?1", [id])?;
    Ok(())
}

pub fn pending_op_count(conn: &Connection, account_id: &str) -> StoreResult<u32> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM pending_ops WHERE account_id = ?1",
        [account_id],
        |r| r.get(0),
    )?)
}

pub fn next_op_attempt(conn: &Connection) -> StoreResult<Option<Timestamp>> {
    Ok(
        conn.query_row("SELECT MIN(next_attempt_at) FROM pending_ops", [], |r| {
            r.get(0)
        })?,
    )
}

// ---- snippets ----

pub fn list_snippets(conn: &Connection, account_ids: &[String]) -> StoreResult<Vec<Snippet>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, account_id, name, body, created_at, updated_at FROM snippets WHERE account_id = ?1 ORDER BY name",
    )?;
    let mut out = Vec::new();
    for account_id in account_ids {
        let rows = stmt.query_map([account_id], |r| {
            Ok(Snippet {
                id: r.get(0)?,
                account_id: r.get(1)?,
                name: r.get(2)?,
                body: r.get(3)?,
                created_at: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })?;
        for row in rows {
            out.push(row?);
        }
    }
    Ok(out)
}

pub fn save_snippet(conn: &Connection, s: &Snippet) -> StoreResult<()> {
    conn.execute(
        "INSERT INTO snippets (id, account_id, name, body, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, body = excluded.body, updated_at = excluded.updated_at",
        params![s.id, s.account_id, s.name, s.body, s.created_at, s.updated_at],
    )?;
    Ok(())
}

pub fn delete_snippet(conn: &Connection, id: &str) -> StoreResult<()> {
    conn.execute("DELETE FROM snippets WHERE id = ?1", [id])?;
    Ok(())
}

// ---- sender logos ----

/// `Some((svg, checked_at))` once looked up; `svg` is None for a domain without a logo.
pub fn get_logo(
    conn: &Connection,
    domain: &str,
) -> StoreResult<Option<(Option<Vec<u8>>, Timestamp)>> {
    Ok(conn
        .query_row(
            "SELECT svg, checked_at FROM sender_logos WHERE domain = ?1",
            [domain],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

pub fn set_logo(
    conn: &Connection,
    domain: &str,
    svg: Option<&[u8]>,
    now: Timestamp,
) -> StoreResult<()> {
    conn.execute(
        "INSERT OR REPLACE INTO sender_logos (domain, svg, checked_at) VALUES (?1, ?2, ?3)",
        params![domain, svg, now],
    )?;
    Ok(())
}

// ---- attachment blobs ----

pub fn put_blob(conn: &Connection, id: &str, data: &[u8], now: Timestamp) -> StoreResult<()> {
    conn.execute(
        "INSERT INTO attachment_blobs (id, data, created_at) VALUES (?1, ?2, ?3)",
        params![id, data, now],
    )?;
    Ok(())
}

pub fn get_blob(conn: &Connection, id: &str) -> StoreResult<Option<Vec<u8>>> {
    Ok(conn
        .query_row(
            "SELECT data FROM attachment_blobs WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .optional()?)
}

/// Drops blobs no draft references. `before` spares ones added to a draft not saved yet.
pub fn delete_orphan_blobs(conn: &Connection, before: Timestamp) -> StoreResult<()> {
    conn.execute(
        "DELETE FROM attachment_blobs WHERE created_at < ?1 AND id NOT IN (
           SELECT a.value ->> '$.blob_id' FROM drafts, json_each(drafts.data, '$.attachments') AS a
           WHERE a.value ->> '$.blob_id' IS NOT NULL)",
        [before],
    )?;
    Ok(())
}

// ---- drafts ----

pub fn save_draft(conn: &Connection, d: &Draft) -> StoreResult<()> {
    conn.execute(
        "INSERT OR REPLACE INTO drafts (id, account_id, thread_id, data, status, scheduled_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![d.id, d.account_id, d.thread_id, serde_json::to_string(d)?, d.status.as_str(), d.scheduled_at, d.updated_at],
    )?;
    Ok(())
}

/// Saves a draft as a client sent it. Its Gmail link is the core's, so the stored one stays;
/// returns the version it replaced.
pub fn save_client_draft(conn: &Connection, d: &mut Draft) -> StoreResult<Option<Draft>> {
    let previous = get_draft(conn, &d.id)?;
    d.gmail = previous.as_ref().and_then(|p| p.gmail.clone());
    // Moved to another account: its copy in the old one's Gmail goes, and it starts afresh.
    if let Some(p) = &previous
        && p.account_id != d.account_id
        && let Some(g) = d.gmail.take()
    {
        queue_draft_delete(conn, &p.account_id, &g.draft_id)?;
    }
    // Attachments the core has since fetched keep their bytes when the client hasn't seen them.
    if let Some(p) = &previous {
        for a in d
            .attachments
            .iter_mut()
            .filter(|a| a.blob_id.is_none() && a.source.is_some())
        {
            if let Some(f) = p
                .attachments
                .iter()
                .find(|f| f.blob_id.is_some() && f.source == a.source)
            {
                a.blob_id = f.blob_id.clone();
            }
        }
    }
    save_draft(conn, d)?;
    Ok(previous)
}

pub fn get_draft(conn: &Connection, id: &str) -> StoreResult<Option<Draft>> {
    let raw: Option<String> = conn
        .query_row("SELECT data FROM drafts WHERE id = ?1", [id], |r| r.get(0))
        .optional()?;
    Ok(raw.map(|s| serde_json::from_str(&s)).transpose()?)
}

pub fn list_drafts(conn: &Connection, account_ids: &[String]) -> StoreResult<Vec<Draft>> {
    let mut stmt = conn
        .prepare_cached("SELECT data FROM drafts WHERE account_id = ?1 ORDER BY updated_at DESC")?;
    let mut out = Vec::new();
    for account_id in account_ids {
        for raw in stmt.query_map([account_id], |r| r.get::<_, String>(0))? {
            out.push(serde_json::from_str(&raw?)?);
        }
    }
    Ok(out)
}

/// The unsent reply waiting on a thread, newest first.
pub fn thread_draft(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
) -> StoreResult<Option<Draft>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT data FROM drafts WHERE account_id = ?1 AND thread_id = ?2 AND status IN ('local', 'error')
             ORDER BY updated_at DESC LIMIT 1",
            [account_id, thread_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw.map(|s| serde_json::from_str(&s)).transpose()?)
}

/// Replies on a thread that are going out, oldest first: being sent, waiting for a connection, or
/// due by `until`. One scheduled for later isn't among them.
pub fn sending_replies(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
    until: Timestamp,
) -> StoreResult<Vec<Draft>> {
    let mut stmt = conn.prepare_cached(
        "SELECT data FROM drafts WHERE account_id = ?1 AND thread_id = ?2 AND status IN ('scheduled', 'sending')
         ORDER BY updated_at",
    )?;
    let rows = stmt.query_map([account_id, thread_id], |r| r.get::<_, String>(0))?;
    let mut out: Vec<Draft> = Vec::new();
    for raw in rows {
        out.push(serde_json::from_str(&raw?)?);
    }
    out.retain(|d| {
        d.status == DraftStatus::Sending
            || d.last_error.is_some()
            || d.scheduled_at.is_some_and(|at| at <= until)
    });
    Ok(out)
}

/// Queues a Gmail draft for deletion; the scheduler retries until Gmail confirms.
pub fn queue_draft_delete(
    conn: &Connection,
    account_id: &str,
    gmail_draft_id: &str,
) -> StoreResult<()> {
    conn.execute(
        "INSERT OR IGNORE INTO draft_deletes (account_id, gmail_draft_id) VALUES (?1, ?2)",
        [account_id, gmail_draft_id],
    )?;
    Ok(())
}

/// Its Gmail copy is queued for deletion too.
pub fn delete_draft(conn: &Connection, id: &str) -> StoreResult<()> {
    if let Some(Draft {
        account_id,
        gmail: Some(g),
        ..
    }) = get_draft(conn, id)?
    {
        queue_draft_delete(conn, &account_id, &g.draft_id)?;
    }
    forget_draft(conn, id)
}

/// Drops only the local draft, for one whose Gmail copy is already sent or gone.
pub fn forget_draft(conn: &Connection, id: &str) -> StoreResult<()> {
    conn.execute("DELETE FROM drafts WHERE id = ?1", [id])?;
    Ok(())
}

/// Gmail drafts whose local draft is gone: (account, Gmail draft id).
pub fn pending_draft_deletes(conn: &Connection) -> StoreResult<Vec<(String, String)>> {
    let mut stmt = conn.prepare_cached("SELECT account_id, gmail_draft_id FROM draft_deletes")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn clear_draft_delete(
    conn: &Connection,
    account_id: &str,
    gmail_draft_id: &str,
) -> StoreResult<()> {
    conn.execute(
        "DELETE FROM draft_deletes WHERE account_id = ?1 AND gmail_draft_id = ?2",
        [account_id, gmail_draft_id],
    )?;
    Ok(())
}

/// Drafts whose latest edit isn't in Gmail yet: written ones, and synced ones since emptied.
pub fn unsynced_drafts(conn: &Connection) -> StoreResult<Vec<Draft>> {
    let mut stmt = conn.prepare_cached(
        "SELECT data FROM drafts WHERE status IN ('local', 'error', 'scheduled')",
    )?;
    let mut out = Vec::new();
    for raw in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let d: Draft = serde_json::from_str(&raw?)?;
        let synced = d.gmail.as_ref().is_some_and(|g| g.version == d.updated_at);
        // A send that may have gone out: rewriting its Gmail draft would hide the answer.
        let sending = d.status == DraftStatus::Scheduled
            && d.gmail.as_ref().is_some_and(|g| g.attempt.is_some());
        if !synced && !sending && (d.gmail.is_some() || bolty_model::compose::draft_has_content(&d))
        {
            out.push(d);
        }
    }
    Ok(out)
}

pub fn drafts_with_status(conn: &Connection, status: DraftStatus) -> StoreResult<Vec<Draft>> {
    let mut stmt = conn.prepare_cached("SELECT data FROM drafts WHERE status = ?1")?;
    let rows = stmt.query_map([status.as_str()], |r| r.get::<_, String>(0))?;
    rows.map(|raw| Ok(serde_json::from_str(&raw?)?)).collect()
}

/// Moves a still-scheduled draft to `sending`; None when it was undone, deleted or already claimed.
pub fn claim_draft_for_send(conn: &Connection, id: &str) -> StoreResult<Option<Draft>> {
    let Some(mut d) = get_draft(conn, id)? else {
        return Ok(None);
    };
    if d.status != DraftStatus::Scheduled {
        return Ok(None);
    }
    d.status = DraftStatus::Sending;
    save_draft(conn, &d)?;
    Ok(Some(d))
}

pub fn due_scheduled_drafts(conn: &Connection, now: Timestamp) -> StoreResult<Vec<Draft>> {
    let mut stmt = conn.prepare_cached(
        "SELECT data FROM drafts WHERE status = ?1 AND scheduled_at <= ?2 ORDER BY scheduled_at",
    )?;
    let rows = stmt.query_map(params![DraftStatus::Scheduled.as_str(), now], |r| {
        r.get::<_, String>(0)
    })?;
    rows.map(|raw| Ok(serde_json::from_str(&raw?)?)).collect()
}

// ---- snoozes ----

pub fn set_snooze(conn: &Connection, s: &Snooze) -> StoreResult<()> {
    conn.execute(
        "INSERT INTO snoozes (id, account_id, thread_id, kind, wake_at, created_at, note, last_message_id_at_creation)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT (account_id, thread_id) DO UPDATE SET id = excluded.id, kind = excluded.kind,
           wake_at = excluded.wake_at, created_at = excluded.created_at, note = excluded.note,
           last_message_id_at_creation = excluded.last_message_id_at_creation",
        params![s.id, s.account_id, s.thread_id, s.kind.as_str(), s.wake_at, s.created_at, s.note, s.last_message_id_at_creation],
    )?;
    let hidden_until = (s.kind == SnoozeKind::Snooze).then_some(s.wake_at);
    super::threads::set_snoozed_until(conn, &s.account_id, &s.thread_id, hidden_until)
}

pub fn cancel_snooze(conn: &Connection, account_id: &str, thread_id: &str) -> StoreResult<()> {
    conn.execute(
        "DELETE FROM snoozes WHERE account_id = ?1 AND thread_id = ?2",
        params![account_id, thread_id],
    )?;
    super::threads::set_snoozed_until(conn, account_id, thread_id, None)
}

pub fn due_snoozes(conn: &Connection, now: Timestamp) -> StoreResult<Vec<Snooze>> {
    list_snoozes_where(conn, "wake_at <= ?1", now)
}

pub fn follow_ups(conn: &Connection) -> StoreResult<Vec<Snooze>> {
    list_snoozes_where(conn, "kind = 'follow-up' AND ?1 = ?1", 0)
}

pub fn next_snooze_wake(conn: &Connection) -> StoreResult<Option<Timestamp>> {
    Ok(conn.query_row("SELECT MIN(wake_at) FROM snoozes", [], |r| r.get(0))?)
}

fn list_snoozes_where(conn: &Connection, clause: &str, value: i64) -> StoreResult<Vec<Snooze>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT id, account_id, thread_id, kind, wake_at, created_at, note, last_message_id_at_creation
         FROM snoozes WHERE {clause} ORDER BY wake_at"
    ))?;
    let rows = stmt.query_map([value], |r| {
        Ok(Snooze {
            id: r.get(0)?,
            account_id: r.get(1)?,
            thread_id: r.get(2)?,
            kind: SnoozeKind::parse(&r.get::<_, String>(3)?).unwrap_or(SnoozeKind::Snooze),
            wake_at: r.get(4)?,
            created_at: r.get(5)?,
            note: r.get(6)?,
            last_message_id_at_creation: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
