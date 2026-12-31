use bolty_model::gmail::clean_snippet;
use rusqlite::Connection;
use rusqlite::functions::FunctionFlags;

use super::db::StoreResult;

// Append-only. Each entry runs once, in order, tracked by PRAGMA user_version.
const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE accounts (
  id TEXT PRIMARY KEY,
  email TEXT NOT NULL,
  display_name TEXT NOT NULL,
  avatar_url TEXT,
  scopes TEXT NOT NULL DEFAULT '[]',
  sort_order INTEGER NOT NULL DEFAULT 0,
  last_active_at INTEGER NOT NULL,
  connected_at INTEGER NOT NULL
);

CREATE TABLE labels (
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  id TEXT NOT NULL,
  name TEXT NOT NULL,
  system INTEGER NOT NULL,
  color TEXT,
  unread_count INTEGER NOT NULL DEFAULT 0,
  total_count INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (account_id, id)
) WITHOUT ROWID;

-- Flags are derived from label_ids on write so each system mailbox is a partial-index scan.
CREATE TABLE threads (
  rowid INTEGER PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  id TEXT NOT NULL,
  subject TEXT NOT NULL,
  snippet TEXT NOT NULL,
  participants TEXT NOT NULL,
  last_message_at INTEGER NOT NULL,
  message_count INTEGER NOT NULL,
  label_ids TEXT NOT NULL,
  unread INTEGER NOT NULL,
  starred INTEGER NOT NULL,
  inbox INTEGER NOT NULL,
  important INTEGER NOT NULL,
  sent INTEGER NOT NULL,
  draft INTEGER NOT NULL,
  spam INTEGER NOT NULL,
  trash INTEGER NOT NULL,
  has_attachments INTEGER NOT NULL,
  muted INTEGER NOT NULL DEFAULT 0,
  snoozed_until INTEGER,
  UNIQUE (account_id, id)
);
CREATE INDEX threads_all ON threads (last_message_at DESC, account_id DESC, id DESC);
CREATE INDEX threads_inbox ON threads (last_message_at DESC, account_id DESC, id DESC) WHERE inbox = 1 AND spam = 0 AND trash = 0;
CREATE INDEX threads_starred ON threads (last_message_at DESC, account_id DESC, id DESC) WHERE starred = 1;
CREATE INDEX threads_sent ON threads (last_message_at DESC, account_id DESC, id DESC) WHERE sent = 1;
CREATE INDEX threads_draft ON threads (last_message_at DESC, account_id DESC, id DESC) WHERE draft = 1;
CREATE INDEX threads_archive ON threads (last_message_at DESC, account_id DESC, id DESC) WHERE inbox = 0 AND spam = 0 AND trash = 0;
CREATE INDEX threads_spam ON threads (last_message_at DESC, account_id DESC, id DESC) WHERE spam = 1;
CREATE INDEX threads_trash ON threads (last_message_at DESC, account_id DESC, id DESC) WHERE trash = 1;
CREATE INDEX threads_snoozed ON threads (snoozed_until) WHERE snoozed_until IS NOT NULL;

CREATE TABLE thread_labels (
  account_id TEXT NOT NULL,
  label_id TEXT NOT NULL,
  thread_id TEXT NOT NULL,
  last_message_at INTEGER NOT NULL,
  PRIMARY KEY (account_id, label_id, thread_id)
) WITHOUT ROWID;
CREATE INDEX thread_labels_order ON thread_labels (label_id, last_message_at DESC);
CREATE INDEX thread_labels_thread ON thread_labels (account_id, thread_id);

CREATE TABLE messages (
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  id TEXT NOT NULL,
  thread_id TEXT NOT NULL,
  from_addr TEXT NOT NULL,
  from_email TEXT NOT NULL,
  to_addrs TEXT NOT NULL,
  cc_addrs TEXT NOT NULL,
  bcc_addrs TEXT NOT NULL,
  reply_to TEXT NOT NULL,
  subject TEXT NOT NULL,
  snippet TEXT NOT NULL,
  received_at INTEGER NOT NULL,
  unread INTEGER NOT NULL,
  label_ids TEXT NOT NULL,
  message_id_header TEXT,
  in_reply_to TEXT,
  refs TEXT,
  body_html TEXT NOT NULL,
  body_text TEXT NOT NULL,
  attachments TEXT NOT NULL,
  PRIMARY KEY (account_id, id)
) WITHOUT ROWID;
CREATE INDEX messages_thread ON messages (account_id, thread_id, received_at);
CREATE INDEX messages_from ON messages (account_id, from_email, received_at DESC);

CREATE VIRTUAL TABLE threads_fts USING fts5(
  subject, participants, recipients, snippet, body,
  content = '', contentless_delete = 1,
  tokenize = 'unicode61 remove_diacritics 2', prefix = '2 3'
);

CREATE TABLE sync_state (
  account_id TEXT PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
  history_id TEXT,
  status TEXT NOT NULL DEFAULT 'idle',
  last_error TEXT,
  last_synced_at INTEGER,
  bootstrap_completed_at INTEGER,
  applied_change_seq INTEGER NOT NULL DEFAULT 0,
  backfill TEXT
);

CREATE TABLE pending_ops (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  kind TEXT NOT NULL,
  payload TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'queued',
  retry_count INTEGER NOT NULL DEFAULT 0,
  last_error TEXT,
  next_attempt_at INTEGER NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE INDEX pending_ops_due ON pending_ops (account_id, next_attempt_at);

CREATE TABLE drafts (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  thread_id TEXT,
  data TEXT NOT NULL,
  status TEXT NOT NULL,
  scheduled_at INTEGER,
  updated_at INTEGER NOT NULL
);
CREATE INDEX drafts_thread ON drafts (account_id, thread_id);
CREATE INDEX drafts_scheduled ON drafts (scheduled_at) WHERE scheduled_at IS NOT NULL;

CREATE TABLE snoozes (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  thread_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  wake_at INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  note TEXT,
  last_message_id_at_creation TEXT,
  UNIQUE (account_id, thread_id)
);
CREATE INDEX snoozes_due ON snoozes (wake_at);

CREATE TABLE snippets (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  body TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE saved_views (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  query TEXT NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TABLE muted_threads (
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  thread_id TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (account_id, thread_id)
) WITHOUT ROWID;

-- Optimistic label changes, reapplied on every upsert until settled + grace so they never pop back.
CREATE TABLE local_mutations (
  account_id TEXT NOT NULL,
  thread_id TEXT NOT NULL,
  id TEXT NOT NULL,
  add_labels TEXT NOT NULL,
  remove_labels TEXT NOT NULL,
  applied_at INTEGER NOT NULL,
  settled_at INTEGER,
  PRIMARY KEY (account_id, thread_id, id)
) WITHOUT ROWID;

CREATE TABLE kv (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
"#,
    r#"
ALTER TABLE threads ADD COLUMN sender_email TEXT NOT NULL DEFAULT '';
ALTER TABLE messages ADD COLUMN has_html INTEGER NOT NULL DEFAULT 1;
UPDATE threads SET sender_email = COALESCE((
  SELECT m.from_email FROM messages m
  WHERE m.account_id = threads.account_id AND m.thread_id = threads.id
  ORDER BY m.received_at LIMIT 1), '');

-- Trained "always send this sender to Inbox/Other" routes.
CREATE TABLE sender_routes (
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  sender_email TEXT NOT NULL,
  stream TEXT NOT NULL,
  PRIMARY KEY (account_id, sender_email)
) WITHOUT ROWID;

CREATE TABLE desk (
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  thread_id TEXT NOT NULL,
  pile TEXT NOT NULL,
  filed_at INTEGER NOT NULL,
  last_message_at INTEGER NOT NULL,
  PRIMARY KEY (account_id, thread_id)
) WITHOUT ROWID;
CREATE INDEX desk_pile ON desk (pile);
"#,
    r#"
-- svg NULL records a miss, retried after a TTL.
CREATE TABLE sender_logos (
  domain TEXT PRIMARY KEY,
  svg BLOB,
  checked_at INTEGER NOT NULL
) WITHOUT ROWID;

-- Bytes of draft attachments, referenced by DraftAttachment.blob_id.
CREATE TABLE attachment_blobs (
  id TEXT PRIMARY KEY,
  data BLOB NOT NULL,
  created_at INTEGER NOT NULL
);
"#,
    r#"
DROP TABLE IF EXISTS desk;
DROP TABLE IF EXISTS sender_routes;
ALTER TABLE threads DROP COLUMN important;
ALTER TABLE threads DROP COLUMN sender_email;
"#,
    r#"
-- Sync now follows Gmail history directly; browser hosts kept backend sessions in kv.
ALTER TABLE sync_state DROP COLUMN applied_change_seq;
DELETE FROM kv WHERE key LIKE 'secret:session:%';
"#,
    r#"
ALTER TABLE accounts ADD COLUMN needs_sign_in INTEGER NOT NULL DEFAULT 0;
"#,
    r#"
DROP TABLE saved_views;
"#,
    r#"
-- Gmail's history id when the thread was last fetched; a different one in a listing means it changed.
ALTER TABLE threads ADD COLUMN history_id TEXT;
"#,
    r#"
-- A thread with some trashed or spam messages still shows in the inbox when others are in it.
DROP INDEX threads_inbox;
CREATE INDEX threads_inbox ON threads (last_message_at DESC, account_id DESC, id DESC) WHERE inbox = 1;
"#,
    r#"
-- Bodies are large: a WITHOUT ROWID table keeps them in the key b-tree and writes slow to a crawl.
DROP TABLE IF EXISTS messages_new;
CREATE TABLE messages_new (
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  id TEXT NOT NULL,
  thread_id TEXT NOT NULL,
  from_addr TEXT NOT NULL,
  from_email TEXT NOT NULL,
  to_addrs TEXT NOT NULL,
  cc_addrs TEXT NOT NULL,
  bcc_addrs TEXT NOT NULL,
  reply_to TEXT NOT NULL,
  subject TEXT NOT NULL,
  snippet TEXT NOT NULL,
  received_at INTEGER NOT NULL,
  unread INTEGER NOT NULL,
  label_ids TEXT NOT NULL,
  message_id_header TEXT,
  in_reply_to TEXT,
  refs TEXT,
  body_html TEXT NOT NULL,
  body_text TEXT NOT NULL,
  attachments TEXT NOT NULL,
  has_html INTEGER NOT NULL DEFAULT 1,
  PRIMARY KEY (account_id, id)
);
INSERT INTO messages_new SELECT account_id, id, thread_id, from_addr, from_email, to_addrs, cc_addrs,
  bcc_addrs, reply_to, subject, snippet, received_at, unread, label_ids, message_id_header, in_reply_to,
  refs, body_html, body_text, attachments, has_html FROM messages;
DROP TABLE messages;
ALTER TABLE messages_new RENAME TO messages;
CREATE INDEX messages_thread ON messages (account_id, thread_id, received_at);
CREATE INDEX messages_from ON messages (account_id, from_email, received_at DESC);
"#,
    r#"
-- Threads stored with Gmail's zero internalDate; dropping them refetches them with a real date.
DELETE FROM messages WHERE (account_id, thread_id) IN (SELECT account_id, id FROM threads WHERE last_message_at <= 0);
DELETE FROM thread_labels WHERE (account_id, thread_id) IN (SELECT account_id, id FROM threads WHERE last_message_at <= 0);
DELETE FROM threads WHERE last_message_at <= 0;
"#,
    r#"
-- Contact suggestions read only these columns; covering indexes keep the scan off mail bodies.
CREATE INDEX messages_senders ON messages (from_email, from_addr, received_at);
CREATE INDEX messages_sent_to ON messages (from_email, received_at, to_addrs, cc_addrs);
"#,
    r#"
-- Gmail drafts now live as local drafts, so threads holding nothing but a draft go.
CREATE TEMP TABLE draft_only AS SELECT t.rowid AS r, t.account_id, t.id FROM threads t
  WHERE NOT EXISTS (SELECT 1 FROM messages m WHERE m.account_id = t.account_id AND m.thread_id = t.id
                    AND m.label_ids NOT LIKE '%"DRAFT"%');
DELETE FROM threads_fts WHERE rowid IN (SELECT r FROM draft_only);
DELETE FROM messages WHERE (account_id, thread_id) IN (SELECT account_id, id FROM draft_only);
DELETE FROM thread_labels WHERE (account_id, thread_id) IN (SELECT account_id, id FROM draft_only);
DELETE FROM local_mutations WHERE (account_id, thread_id) IN (SELECT account_id, id FROM draft_only);
DELETE FROM threads WHERE rowid IN (SELECT r FROM draft_only);
DROP TABLE draft_only;
-- Gmail drafts still to delete after their local draft went (discarded or sent), kept for offline.
CREATE TABLE draft_deletes (
  account_id TEXT NOT NULL,
  gmail_draft_id TEXT NOT NULL,
  PRIMARY KEY (account_id, gmail_draft_id)
);
"#,
    // Previews stored with marketing mail's invisible padding, which made rows truncate.
    r#"
UPDATE threads SET snippet = clean_snippet(snippet);
UPDATE messages SET snippet = clean_snippet(snippet);
"#,
    r#"
CREATE TABLE signatures (
  account_id TEXT PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
  body TEXT NOT NULL
);
"#,
    r#"
-- Which `NORMALIZE_VERSION` read the thread; older ones are fetched again in the background.
ALTER TABLE threads ADD COLUMN normalized INTEGER NOT NULL DEFAULT 0;
-- Interrupted sends are now looked up in Gmail, but ones from before that left nothing to look up.
UPDATE drafts SET status = 'error', scheduled_at = NULL, data = json_set(data, '$.status', 'error',
  '$.scheduled_at', NULL, '$.last_error', 'Sending was interrupted. Check Sent before sending again.')
  WHERE status = 'sending';
-- Mail sent with view tracking, found by the token in its body, and the opens the relay saw.
CREATE TABLE tracked_mail (
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  token_hash TEXT NOT NULL,
  thread_id TEXT NOT NULL,
  message_id TEXT NOT NULL,
  PRIMARY KEY (account_id, token_hash)
) WITHOUT ROWID;
CREATE INDEX tracked_mail_thread ON tracked_mail (account_id, thread_id);
CREATE TABLE mail_views (
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  token_hash TEXT NOT NULL,
  count INTEGER NOT NULL,
  first_at INTEGER NOT NULL,
  last_at INTEGER NOT NULL,
  PRIMARY KEY (account_id, token_hash)
) WITHOUT ROWID;
"#,
    r#"
-- The unread badge is counted again after every change.
CREATE INDEX threads_unread ON threads (account_id, snoozed_until) WHERE inbox = 1 AND unread = 1;
"#,
    r#"
-- Search used to cover only the first 16 KB of a message and 96 KB of a thread. Threads with more
-- wait here to be indexed again in the background.
CREATE TABLE search_backlog (rowid INTEGER PRIMARY KEY);
INSERT INTO search_backlog SELECT t.rowid FROM threads t JOIN (
  SELECT account_id, thread_id FROM messages GROUP BY account_id, thread_id
  HAVING max(octet_length(body_text)) > 16384 OR sum(octet_length(body_text) + 1) > 98304
) m ON m.account_id = t.account_id AND m.thread_id = t.id;
"#,
    r#"
-- Each view's time, where only a count, the first and the last were kept. The relay still has them
-- all, so they are read again from the start.
DROP TABLE IF EXISTS mail_views;
CREATE TABLE mail_opens (
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  token_hash TEXT NOT NULL,
  at INTEGER NOT NULL,
  PRIMARY KEY (account_id, token_hash, at)
) WITHOUT ROWID;
UPDATE kv SET value = '0' WHERE key LIKE 'views_cursor:%';
"#,
];

pub fn migrate(conn: &mut Connection) -> StoreResult<()> {
    let current: usize =
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
    conn.create_scalar_function(
        "clean_snippet",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(clean_snippet(&ctx.get::<String>(0)?)),
    )?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db_at(version: usize) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        for (i, sql) in MIGRATIONS.iter().enumerate().take(version) {
            conn.execute_batch(sql).unwrap();
            conn.pragma_update(None, "user_version", (i + 1) as i64)
                .unwrap();
        }
        conn
    }

    fn has(conn: &Connection, sql: &str) -> bool {
        conn.prepare(sql).is_ok()
    }

    fn any(conn: &Connection, sql: &str) -> bool {
        conn.prepare(sql).unwrap().exists([]).unwrap()
    }

    #[test]
    fn migration_4_drops_triage_tables_and_columns() {
        let mut conn = db_at(3);
        assert!(has(&conn, "SELECT important, sender_email FROM threads"));
        migrate(&mut conn).unwrap();
        assert!(!has(&conn, "SELECT 1 FROM desk"));
        assert!(!has(&conn, "SELECT 1 FROM sender_routes"));
        assert!(!has(&conn, "SELECT important FROM threads"));
        assert!(!has(&conn, "SELECT sender_email FROM threads"));
        assert!(has(&conn, "SELECT 1 FROM threads"));
    }

    #[test]
    fn migration_5_drops_change_seq_and_backend_sessions() {
        let mut conn = db_at(4);
        conn.execute_batch(
            "INSERT INTO kv VALUES ('secret:session:a', '1'), ('push_endpoint', '2');
             INSERT INTO accounts (id, email, display_name, last_active_at, connected_at) VALUES ('a', 'a@x', 'A', 0, 0);
             INSERT INTO sync_state (account_id, history_id) VALUES ('a', '9');",
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        assert!(!has(&conn, "SELECT applied_change_seq FROM sync_state"));
        let keys: Vec<String> = conn
            .prepare("SELECT key FROM kv")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(keys, ["push_endpoint"]);
        let history: String = conn
            .query_row("SELECT history_id FROM sync_state", [], |r| r.get(0))
            .unwrap();
        assert_eq!(history, "9");
    }

    #[test]
    fn migration_6_adds_needs_sign_in_defaulting_to_zero() {
        let mut conn = db_at(5);
        conn.execute(
            "INSERT INTO accounts (id, email, display_name, last_active_at, connected_at) VALUES ('a', 'a@x', 'A', 0, 0)",
            [],
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        let flag: i64 = conn
            .query_row("SELECT needs_sign_in FROM accounts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(flag, 0);
    }

    #[test]
    fn migration_7_drops_saved_views() {
        let mut conn = db_at(6);
        assert!(has(&conn, "SELECT 1 FROM saved_views"));
        migrate(&mut conn).unwrap();
        assert!(!has(&conn, "SELECT 1 FROM saved_views"));
    }

    #[test]
    fn migration_15_adds_signatures() {
        let mut conn = db_at(MIGRATIONS.len() - 6);
        assert!(!has(&conn, "SELECT 1 FROM signatures"));
        migrate(&mut conn).unwrap();
        assert!(has(&conn, "SELECT account_id, body FROM signatures"));
    }

    #[test]
    fn migration_16_ends_sends_cut_off_by_an_older_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn.execute_batch(
            r#"DROP INDEX threads_unread; ALTER TABLE threads DROP COLUMN normalized; DROP TABLE tracked_mail; DROP TABLE mail_opens; DROP TABLE search_backlog; PRAGMA user_version = 15;
               INSERT INTO accounts (id, email, display_name, last_active_at, connected_at) VALUES ('a', 'a@x', 'A', 0, 0);
               INSERT INTO drafts (id, account_id, data, status, updated_at) VALUES
                 ('d1', 'a', '{"status":"sending","subject":"x"}', 'sending', 1),
                 ('d2', 'a', '{"status":"scheduled"}', 'scheduled', 1);"#,
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        assert!(any(
            &conn,
            "SELECT 1 FROM drafts WHERE id = 'd1' AND status = 'error' AND data ->> '$.status' = 'error'
             AND data ->> '$.last_error' LIKE 'Sending was%' AND data ->> '$.subject' = 'x'"
        ));
        assert!(any(
            &conn,
            "SELECT 1 FROM drafts WHERE id = 'd2' AND status = 'scheduled'"
        ));
    }

    #[test]
    fn messages_rebuild_keeps_rows_and_drops_without_rowid() {
        let mut conn = db_at(MIGRATIONS.len() - 6);
        conn.execute_batch(
            "CREATE TABLE messages_new (leftover INTEGER);
             INSERT INTO accounts (id, email, display_name, last_active_at, connected_at) VALUES ('a', 'a@x', 'A', 0, 0);
             INSERT INTO messages (account_id, id, thread_id, from_addr, from_email, to_addrs, cc_addrs, bcc_addrs,
               reply_to, subject, snippet, received_at, unread, label_ids, body_html, body_text, attachments, has_html)
             VALUES ('a', 'm1', 't1', 'A', 'a@x', '[]', '[]', '[]', '[]', 'Hi', 's', 5, 1, '[]', '<p>b</p>', 'b', '[]', 0);",
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        let row: (String, i64, bool) = conn
            .query_row(
                "SELECT body_html, received_at, has_html FROM messages",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(row, ("<p>b</p>".into(), 5, false));
        assert!(has(&conn, "SELECT rowid FROM messages"));
    }

    #[test]
    fn migration_18_queues_threads_indexed_in_part() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn.execute_batch(
            "DROP TABLE search_backlog; DROP TABLE mail_opens; PRAGMA user_version = 17;
             INSERT INTO accounts (id, email, display_name, last_active_at, connected_at) VALUES ('a', 'a@x', 'A', 0, 0);",
        )
        .unwrap();
        for (i, (thread, bytes)) in [("short", 16_384), ("long", 16_385)]
            .into_iter()
            .chain([("many", 16_384); 6])
            .enumerate()
        {
            conn.execute(
                "INSERT OR IGNORE INTO threads (account_id, id, subject, snippet, participants, last_message_at, message_count,
                   label_ids, unread, starred, inbox, sent, draft, spam, trash, has_attachments)
                 VALUES ('a', ?1, '', '', '[]', 1, 1, '[]', 0, 0, 1, 0, 0, 0, 0, 0)",
                [thread],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO messages (account_id, id, thread_id, from_addr, from_email, to_addrs, cc_addrs, bcc_addrs,
                   reply_to, subject, snippet, received_at, unread, label_ids, body_html, body_text, attachments)
                 VALUES ('a', ?1, ?2, '', '', '[]', '[]', '[]', '[]', '', '', 1, 0, '[]', '', ?3, '[]')",
                rusqlite::params![i.to_string(), thread, "x".repeat(bytes)],
            )
            .unwrap();
        }
        migrate(&mut conn).unwrap();
        let queued: Vec<String> = conn
            .prepare("SELECT id FROM threads WHERE rowid IN (SELECT rowid FROM search_backlog) ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(queued, ["long", "many"]);
    }

    #[test]
    fn migration_19_reads_views_again() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn.execute_batch(
            "DROP TABLE mail_opens; PRAGMA user_version = 18;
             INSERT INTO kv (key, value) VALUES ('views_cursor:a', '7'), ('other', '7');",
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        assert!(any(
            &conn,
            "SELECT 1 FROM kv WHERE key = 'views_cursor:a' AND value = '0'"
        ));
        assert!(any(
            &conn,
            "SELECT 1 FROM kv WHERE key = 'other' AND value = '7'"
        ));
    }

    #[test]
    fn fresh_database_reaches_latest_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        let version: usize = conn
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap() as usize;
        assert_eq!(version, MIGRATIONS.len());
        migrate(&mut conn).unwrap();
    }
}
