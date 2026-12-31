use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use bolty_model::actions::LabelChange;
use bolty_model::autocomplete::{SentMail, ThreadMail};
use bolty_model::compose::draft_recipient;
use bolty_model::gmail::NORMALIZE_VERSION;
use bolty_model::label_colors::LABEL_COLORS;
use bolty_model::search::{SearchField, SearchQuery, SearchTerm, SearchText};
use bolty_model::snippets::is_automated;
use bolty_model::snippets::{distinct_senders, parse_recipient};
use bolty_model::{
    Attachment, Contact, Draft, Message, SnoozeKind, ThreadCursor, ThreadDetail, ThreadFilter,
    ThreadLabel, ThreadPage, ThreadSummary, Timestamp,
};
use chrono::{Local, NaiveDate, NaiveDateTime, TimeDelta, TimeZone};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};

use super::db::StoreResult;

/// Optimistic mutations stay authoritative this long after Gmail confirms them.
pub const SETTLED_MUTATION_GRACE_MS: i64 = 10 * 60 * 1000;
/// Shorter lines than this repeat in a thread for other reasons than being quoted.
const QUOTED_LINE_MIN: usize = 24;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How much better today's mail ranks than years-old mail matching as well; a quarter's half that.
const NEWNESS: f64 = 0.25;

#[derive(Debug, Clone, Default)]
pub struct ListQuery {
    /// Empty means every account.
    pub account_ids: Vec<String>,
    pub mailbox: String,
    pub filter: ThreadFilter,
    pub search: Option<SearchQuery>,
    pub limit: u32,
    pub cursor: Option<ThreadCursor>,
    pub now: Timestamp,
}

struct Flags {
    unread: bool,
    starred: bool,
    inbox: bool,
    sent: bool,
    draft: bool,
    spam: bool,
    trash: bool,
}

impl Flags {
    fn from_labels(labels: &BTreeSet<String>) -> Self {
        let has = |l: &str| labels.contains(l);
        Self {
            unread: has("UNREAD"),
            starred: has("STARRED"),
            inbox: has("INBOX"),
            sent: has("SENT"),
            draft: has("DRAFT"),
            spam: has("SPAM"),
            trash: has("TRASH"),
        }
    }
}

fn json<T: serde::Serialize>(value: &T) -> StoreResult<String> {
    Ok(serde_json::to_string(value)?)
}

fn live_mutations(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
    now: Timestamp,
) -> StoreResult<Vec<(Timestamp, LabelChange)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT applied_at, add_labels, remove_labels FROM local_mutations
         WHERE account_id = ?1 AND thread_id = ?2 AND (settled_at IS NULL OR settled_at > ?3)
         ORDER BY applied_at",
    )?;
    let rows = stmt.query_map(
        params![account_id, thread_id, now - SETTLED_MUTATION_GRACE_MS],
        |r| {
            Ok((
                r.get::<_, Timestamp>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        },
    )?;
    rows.map(|row| {
        let (applied_at, add, remove) = row?;
        Ok((
            applied_at,
            LabelChange {
                add: serde_json::from_str(&add)?,
                remove: serde_json::from_str(&remove)?,
            },
        ))
    })
    .collect()
}

fn apply_to_messages(messages: &mut [Message], change: &LabelChange) {
    // Marking unread only flags the newest message, like Gmail.
    let unread_only_latest = change.add.iter().any(|l| l == "UNREAD");
    let last = messages.len().saturating_sub(1);
    for (i, m) in messages.iter_mut().enumerate() {
        let mut labels: BTreeSet<String> = m.label_ids.drain(..).collect();
        let mut c = change.clone();
        if unread_only_latest && i != last {
            c.add.retain(|l| l != "UNREAD");
        }
        c.apply(&mut labels);
        m.unread = labels.contains("UNREAD");
        m.label_ids = labels.into_iter().collect();
    }
}

/// Everything the messages say, once: replies quote the mail before them, and indexing each copy
/// would grow the index with the square of a thread's length.
fn fts_body<'a>(bodies: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    let mut seen: HashSet<u64> = HashSet::new();
    for body in bodies {
        let mut lines = Vec::new();
        for line in body.lines() {
            let words = line.trim_start_matches(['>', ' ', '\t']).trim_end();
            if words.len() >= QUOTED_LINE_MIN {
                let mut hasher = DefaultHasher::new();
                words.hash(&mut hasher);
                let hash = hasher.finish();
                if seen.contains(&hash) {
                    continue;
                }
                lines.push(hash);
            }
            out.push_str(words);
            out.push('\n');
        }
        seen.extend(lines);
    }
    out
}

struct Indexed<'a> {
    subject: &'a str,
    participants: &'a [String],
    recipients: BTreeSet<String>,
    snippet: &'a str,
    body: String,
}

fn index_thread(conn: &Connection, rowid: i64, t: Indexed) -> StoreResult<()> {
    conn.prepare_cached("DELETE FROM threads_fts WHERE rowid = ?1")?
        .execute([rowid])?;
    conn.prepare_cached(
        "INSERT INTO threads_fts (rowid, subject, participants, recipients, snippet, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![
        rowid,
        t.subject,
        t.participants.join(", "),
        t.recipients.into_iter().collect::<Vec<_>>().join(", "),
        t.snippet,
        t.body,
    ])?;
    Ok(())
}

/// Indexes up to `limit` threads whose long messages an older version indexed only the start of.
/// Returns whether more are waiting.
pub fn index_backlog(conn: &Connection, limit: u32) -> StoreResult<bool> {
    let rowids: Vec<i64> = conn
        .prepare_cached("SELECT rowid FROM search_backlog ORDER BY rowid DESC LIMIT ?1")?
        .query_map([limit], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for &rowid in &rowids {
        let thread: Option<(String, String, String, String, String)> = conn
            .prepare_cached(
                "SELECT account_id, id, subject, participants, snippet FROM threads WHERE rowid = ?1",
            )?
            .query_row([rowid], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .optional()?;
        if let Some((account_id, id, subject, participants, snippet)) = thread {
            let messages = load_messages(conn, &account_id, &id)?;
            index_thread(
                conn,
                rowid,
                Indexed {
                    subject: &subject,
                    participants: &serde_json::from_str::<Vec<String>>(&participants)?,
                    recipients: recipients(&messages),
                    snippet: &snippet,
                    body: fts_body(messages.iter().map(|m| m.body_text.as_str())),
                },
            )?;
        }
        conn.prepare_cached("DELETE FROM search_backlog WHERE rowid = ?1")?
            .execute([rowid])?;
    }
    Ok(rowids.len() == limit as usize)
}

fn recipients(messages: &[Message]) -> BTreeSet<String> {
    messages
        .iter()
        .flat_map(|m| m.to.iter().chain(&m.cc).cloned())
        .collect()
}

/// Writes a thread and its messages, layering live local mutations on top of the server state.
pub fn upsert_thread(
    conn: &Connection,
    thread: &ThreadSummary,
    messages: &[Message],
    now: Timestamp,
) -> StoreResult<()> {
    let mut messages = messages.to_vec();
    let mut labels: BTreeSet<String> = thread.label_ids.iter().cloned().collect();
    let mutations = live_mutations(conn, &thread.account_id, &thread.id, now)?;
    if !mutations.is_empty() {
        // Only messages that existed when the user acted: newer ones keep Gmail's state.
        for (applied_at, change) in &mutations {
            let covered = messages.partition_point(|m| m.received_at <= *applied_at);
            apply_to_messages(&mut messages[..covered], change);
        }
        labels = messages
            .iter()
            .flat_map(|m| m.label_ids.iter().cloned())
            .collect();
    }
    let flags = Flags::from_labels(&labels);
    let label_vec: Vec<&String> = labels.iter().collect();

    let rowid: i64 = conn
        .prepare_cached(
            "INSERT INTO threads (account_id, id, subject, snippet, participants, last_message_at, message_count,
               label_ids, unread, starred, inbox, sent, draft, spam, trash, has_attachments, normalized)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT (account_id, id) DO UPDATE SET
               subject = excluded.subject, snippet = excluded.snippet, participants = excluded.participants,
               last_message_at = excluded.last_message_at, message_count = excluded.message_count,
               label_ids = excluded.label_ids, unread = excluded.unread, starred = excluded.starred,
               inbox = excluded.inbox, sent = excluded.sent, draft = excluded.draft,
               spam = excluded.spam, trash = excluded.trash, has_attachments = excluded.has_attachments,
               normalized = excluded.normalized
             RETURNING rowid",
        )?
        .query_row(
            params![
                thread.account_id,
                thread.id,
                thread.subject,
                thread.snippet,
                json(&thread.participants)?,
                thread.last_message_at,
                messages.len() as i64,
                json(&label_vec)?,
                flags.unread,
                flags.starred,
                flags.inbox,
                flags.sent,
                flags.draft,
                flags.spam,
                flags.trash,
                thread.has_attachments,
                NORMALIZE_VERSION,
            ],
            |r| r.get(0),
        )?;

    write_thread_labels(
        conn,
        &thread.account_id,
        &thread.id,
        &labels,
        thread.last_message_at,
    )?;

    conn.prepare_cached("DELETE FROM messages WHERE account_id = ?1 AND thread_id = ?2")?
        .execute(params![thread.account_id, thread.id])?;
    let mut insert = conn.prepare_cached(
        "INSERT OR REPLACE INTO messages (account_id, id, thread_id, from_addr, from_email, to_addrs, cc_addrs, bcc_addrs,
           reply_to, subject, snippet, received_at, unread, label_ids, message_id_header, in_reply_to, refs,
           body_html, body_text, attachments, has_html)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
    )?;
    super::views::index(conn, &messages)?;
    for m in &messages {
        insert.execute(params![
            m.account_id,
            m.id,
            m.thread_id,
            m.from,
            parse_recipient(&m.from).email.to_lowercase(),
            json(&m.to)?,
            json(&m.cc)?,
            json(&m.bcc)?,
            json(&m.reply_to)?,
            m.subject,
            m.snippet,
            m.received_at,
            m.unread,
            json(&m.label_ids)?,
            m.message_id_header,
            m.in_reply_to,
            m.references,
            m.body_html,
            m.body_text,
            json(&m.attachments)?,
            m.has_html,
        ])?;
    }

    index_thread(
        conn,
        rowid,
        Indexed {
            subject: &thread.subject,
            participants: &thread.participants,
            recipients: recipients(&messages),
            snippet: &thread.snippet,
            body: fts_body(messages.iter().map(|m| m.body_text.as_str())),
        },
    )
}

fn write_thread_labels(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
    labels: &BTreeSet<String>,
    last_message_at: Timestamp,
) -> StoreResult<()> {
    conn.prepare_cached("DELETE FROM thread_labels WHERE account_id = ?1 AND thread_id = ?2")?
        .execute(params![account_id, thread_id])?;
    let mut stmt = conn.prepare_cached(
        "INSERT INTO thread_labels (account_id, label_id, thread_id, last_message_at) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for label in labels {
        stmt.execute(params![account_id, label, thread_id, last_message_at])?;
    }
    Ok(())
}

pub fn delete_threads(
    conn: &Connection,
    account_id: &str,
    thread_ids: &[String],
) -> StoreResult<usize> {
    let mut deleted = 0;
    let mut find =
        conn.prepare_cached("SELECT rowid FROM threads WHERE account_id = ?1 AND id = ?2")?;
    for id in thread_ids {
        let Some(rowid) = find
            .query_row(params![account_id, id], |r| r.get::<_, i64>(0))
            .optional()?
        else {
            continue;
        };
        conn.prepare_cached("DELETE FROM threads_fts WHERE rowid = ?1")?
            .execute([rowid])?;
        conn.prepare_cached("DELETE FROM threads WHERE rowid = ?1")?
            .execute([rowid])?;
        conn.prepare_cached("DELETE FROM messages WHERE account_id = ?1 AND thread_id = ?2")?
            .execute(params![account_id, id])?;
        conn.prepare_cached("DELETE FROM thread_labels WHERE account_id = ?1 AND thread_id = ?2")?
            .execute(params![account_id, id])?;
        conn.prepare_cached(
            "DELETE FROM local_mutations WHERE account_id = ?1 AND thread_id = ?2",
        )?
        .execute(params![account_id, id])?;
        super::views::forget_thread(conn, account_id, id)?;
        deleted += 1;
    }
    Ok(deleted)
}

/// Records an optimistic change and rewrites the affected threads. Returns the threads that exist locally.
pub fn apply_local_mutation(
    conn: &Connection,
    account_id: &str,
    thread_ids: &[String],
    mutation_id: &str,
    change: &LabelChange,
    mute: Option<bool>,
    now: Timestamp,
) -> StoreResult<Vec<String>> {
    let mut touched = Vec::new();
    for thread_id in thread_ids {
        let Some((labels_json, last_message_at)) = conn
            .prepare_cached(
                "SELECT label_ids, last_message_at FROM threads WHERE account_id = ?1 AND id = ?2",
            )?
            .query_row(params![account_id, thread_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })
            .optional()?
        else {
            continue;
        };
        conn.prepare_cached(
            "INSERT OR REPLACE INTO local_mutations (account_id, thread_id, id, add_labels, remove_labels, applied_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![account_id, thread_id, mutation_id, json(&change.add)?, json(&change.remove)?, now])?;

        let mut labels: BTreeSet<String> = serde_json::from_str(&labels_json)?;
        change.apply(&mut labels);
        let flags = Flags::from_labels(&labels);
        let label_vec: Vec<&String> = labels.iter().collect();
        conn.prepare_cached(
            "UPDATE threads SET label_ids = ?3, unread = ?4, starred = ?5, inbox = ?6, sent = ?7,
               draft = ?8, spam = ?9, trash = ?10, muted = COALESCE(?11, muted)
             WHERE account_id = ?1 AND id = ?2",
        )?
        .execute(params![
            account_id,
            thread_id,
            json(&label_vec)?,
            flags.unread,
            flags.starred,
            flags.inbox,
            flags.sent,
            flags.draft,
            flags.spam,
            flags.trash,
            mute,
        ])?;
        write_thread_labels(conn, account_id, thread_id, &labels, last_message_at)?;

        let mut messages = load_messages(conn, account_id, thread_id)?;
        apply_to_messages(&mut messages, change);
        let mut update = conn.prepare_cached(
            "UPDATE messages SET unread = ?3, label_ids = ?4 WHERE account_id = ?1 AND id = ?2",
        )?;
        for m in &messages {
            update.execute(params![account_id, m.id, m.unread, json(&m.label_ids)?])?;
        }
        match mute {
            Some(true) => {
                conn.prepare_cached(
                    "INSERT OR REPLACE INTO muted_threads (account_id, thread_id, created_at) VALUES (?1, ?2, ?3)",
                )?
                .execute(params![account_id, thread_id, now])?;
            }
            Some(false) => {
                conn.prepare_cached(
                    "DELETE FROM muted_threads WHERE account_id = ?1 AND thread_id = ?2",
                )?
                .execute(params![account_id, thread_id])?;
            }
            None => {}
        }
        touched.push(thread_id.clone());
    }
    Ok(touched)
}

pub fn settle_mutation(
    conn: &Connection,
    account_id: &str,
    mutation_id: &str,
    now: Timestamp,
) -> StoreResult<()> {
    conn.prepare_cached(
        "UPDATE local_mutations SET settled_at = ?3 WHERE account_id = ?1 AND id = ?2",
    )?
    .execute(params![account_id, mutation_id, now])?;
    conn.prepare_cached(
        "DELETE FROM local_mutations WHERE settled_at IS NOT NULL AND settled_at <= ?1",
    )?
    .execute([now - SETTLED_MUTATION_GRACE_MS])?;
    Ok(())
}

/// Drops an optimistic change that Gmail rejected permanently.
pub fn discard_mutation(conn: &Connection, account_id: &str, mutation_id: &str) -> StoreResult<()> {
    conn.prepare_cached("DELETE FROM local_mutations WHERE account_id = ?1 AND id = ?2")?
        .execute(params![account_id, mutation_id])?;
    Ok(())
}

/// Chips from `[{name, rank}]`, `rank` being the label's place among the account's own labels,
/// so each label keeps one colour and no two share one until the palette runs out.
fn thread_labels(json: &str) -> Vec<ThreadLabel> {
    #[derive(serde::Deserialize)]
    struct Ranked {
        name: String,
        rank: usize,
    }
    let ranked: Vec<Ranked> = serde_json::from_str(json).unwrap_or_default();
    ranked
        .into_iter()
        .map(|l| ThreadLabel {
            name: l.name,
            color: Some(LABEL_COLORS[l.rank % LABEL_COLORS.len()].to_string()),
        })
        .collect()
}

const SUMMARY_COLUMNS: &str = "t.id, t.account_id, t.subject, t.snippet, t.participants, t.unread, t.starred, t.inbox,
  t.last_message_at, t.has_attachments, t.label_ids, t.sent, t.draft, t.spam, t.trash, t.muted, t.snoozed_until,
  sn.kind, t.message_count,
  (SELECT d.data FROM drafts d WHERE d.account_id = t.account_id AND d.thread_id = t.id
     AND d.status IN ('local', 'error')
     AND (d.data ->> '$.gmail' IS NOT NULL OR d.status = 'error') ORDER BY d.updated_at DESC LIMIT 1),
  (SELECT json_group_array(json_object('name', l.name, 'rank',
       (SELECT COUNT(*) FROM labels r WHERE r.account_id = l.account_id AND r.system = 0 AND r.id < l.id)))
     FROM json_each(t.label_ids) j JOIN labels l ON l.account_id = t.account_id AND l.id = j.value
    WHERE l.system = 0)";

const SUMMARY_JOINS: &str =
    "LEFT JOIN snoozes sn ON sn.account_id = t.account_id AND sn.thread_id = t.id";

fn summary_from_row(r: &Row) -> rusqlite::Result<ThreadSummary> {
    let participants: Vec<String> =
        serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default();
    let reply: Option<Draft> = r
        .get::<_, Option<String>>(19)?
        .and_then(|data| serde_json::from_str(&data).ok());
    let labels: String = r.get(10)?;
    Ok(ThreadSummary {
        id: r.get(0)?,
        account_id: r.get(1)?,
        subject: r.get(2)?,
        snippet: r.get(3)?,
        sender: parse_recipient(participants.first().map_or("", String::as_str)),
        senders: distinct_senders(&participants),
        participants,
        unread: r.get(5)?,
        starred: r.get(6)?,
        archived: !r.get::<_, bool>(7)?,
        last_message_at: r.get(8)?,
        has_attachments: r.get(9)?,
        label_ids: serde_json::from_str(&labels).unwrap_or_default(),
        labels: thread_labels(&r.get::<_, String>(20)?),
        sent: r.get(11)?,
        draft: r.get::<_, bool>(12)? || reply.is_some(),
        draft_to: reply.as_ref().map(draft_recipient),
        draft_id: None,
        spam: r.get(13)?,
        trash: r.get(14)?,
        muted: r.get(15)?,
        snoozed_until: r.get(16)?,
        snooze_kind: r
            .get::<_, Option<String>>(17)?
            .and_then(|k| SnoozeKind::parse(&k)),
        message_count: r.get(18)?,
    })
}

struct Sql {
    clauses: Vec<String>,
    params: Vec<Value>,
}

impl Sql {
    fn push(&mut self, clause: impl Into<String>, params: impl IntoIterator<Item = Value>) {
        self.clauses.push(clause.into());
        self.params.extend(params);
    }
}

/// Holds a message outside Trash and Spam, carrying `label` when given. Thread flags are unions
/// over messages, so only threads with something in Trash or Spam need their messages read.
fn live(label: Option<&str>) -> String {
    let labelled = label
        .map(|l| format!("AND m.label_ids LIKE '%\"{l}\"%' "))
        .unwrap_or_default();
    format!(
        "((t.trash = 0 AND t.spam = 0) OR EXISTS (SELECT 1 FROM messages m
           WHERE m.account_id = t.account_id AND m.thread_id = t.id {labelled}
             AND m.label_ids NOT LIKE '%\"TRASH\"%' AND m.label_ids NOT LIKE '%\"SPAM\"%'))"
    )
}

fn mailbox_clause(sql: &mut Sql, mailbox: &str, now: Timestamp) {
    // Gmail never puts a trashed or spam message in the inbox.
    const INBOX: &str = "t.inbox = 1 AND (t.snoozed_until IS NULL OR t.snoozed_until <= ?)";
    match mailbox {
        "inbox" => sql.push(INBOX, [Value::Integer(now)]),
        "snoozed" => sql.push(
            format!("t.snoozed_until > ? AND {}", live(None)),
            [Value::Integer(now)],
        ),
        "starred" => sql.push(format!("t.starred = 1 AND {}", live(Some("STARRED"))), []),
        "sent" => sql.push(format!("t.sent = 1 AND {}", live(Some("SENT"))), []),
        "drafts" => sql.push(
            // Gmail's own draft flag, or a reply here that Gmail holds too (`draft_listed`).
            "(t.draft = 1 OR EXISTS (SELECT 1 FROM drafts d WHERE d.account_id = t.account_id AND d.thread_id = t.id
               AND (d.data ->> '$.gmail' IS NOT NULL OR d.status = 'error')))",
            [],
        ),
        "archive" => sql.push(format!("t.inbox = 0 AND {}", live(None)), []),
        "spam" => sql.push("t.spam = 1", []),
        "trash" => sql.push("t.trash = 1", []),
        "all" => sql.push(live(None), []),
        other => match other.strip_prefix(bolty_model::LABEL_MAILBOX_PREFIX) {
            Some(name) => {
                sql.push(
                    LABEL_NAMED,
                    [Value::Text(name.to_string()), Value::Text(name.to_string())],
                );
                sql.push(live(None), []);
            }
            None => sql.push(
                format!(
                    "EXISTS (SELECT 1 FROM thread_labels tl WHERE tl.account_id = t.account_id AND tl.thread_id = t.id AND tl.label_id = ?)
                     AND {}",
                    live(None)
                ),
                [Value::Text(other.to_string())],
            ),
        },
    }
}

const LABEL_NAMED: &str = "EXISTS (SELECT 1 FROM thread_labels tl JOIN labels l ON l.account_id = tl.account_id AND l.id = tl.label_id
       WHERE tl.account_id = t.account_id AND tl.thread_id = t.id AND (l.name = ? COLLATE NOCASE OR l.id = ?))";

/// Local midnight at the start of `date`, by the UTC offset of that day rather than today's.
/// Where the clocks skip midnight, the day starts when they resume.
fn day_start<Tz: TimeZone>(zone: &Tz, date: NaiveDate) -> Timestamp {
    let midnight = NaiveDateTime::from(date);
    (0..=96)
        .find_map(|quarter| {
            zone.from_local_datetime(&(midnight + TimeDelta::minutes(15 * quarter)))
                .earliest()
        })
        .map_or_else(
            || midnight.and_utc().timestamp_millis(),
            |at| at.timestamp_millis(),
        )
}

/// A term in SQL: an FTS5 expression where the index can answer it, so that words end up in one
/// `MATCH`, or a clause on `threads t`.
enum Clause {
    Match(String),
    Sql(String, Vec<Value>),
}

fn match_clause(expr: String) -> (String, Vec<Value>) {
    (
        "t.rowid IN (SELECT rowid FROM threads_fts WHERE threads_fts MATCH ?)".into(),
        vec![Value::Text(expr)],
    )
}

/// Whether the index has anything to look up for it; punctuation alone is not a word.
fn has_words(term: &SearchTerm) -> bool {
    match term {
        SearchTerm::Text(t) => t.text.contains(char::is_alphanumeric),
        SearchTerm::All(terms) | SearchTerm::Any(terms) => terms.iter().any(has_words),
        _ => true,
    }
}

fn text_expression(t: &SearchText) -> String {
    let phrase = format!("\"{}\"", t.text.replace('"', "\"\""));
    let words = if t.exact {
        phrase
    } else {
        format!("{phrase}*")
    };
    match t.field {
        None => words,
        Some(SearchField::From) => format!("participants : {words}"),
        Some(SearchField::To) => format!("recipients : {words}"),
        Some(SearchField::Subject) => format!("subject : {words}"),
    }
}

fn join(terms: &[SearchTerm], any: bool) -> Clause {
    let word = if any { " OR " } else { " AND " };
    let some_words = terms.iter().any(has_words);
    let (mut matches, mut clauses, mut params) = (Vec::new(), Vec::new(), Vec::new());
    for term in terms.iter().filter(|t| !some_words || has_words(t)) {
        match clause(term) {
            Clause::Match(expr) => matches.push(expr),
            Clause::Sql(sql, values) => {
                clauses.push(sql);
                params.extend(values);
            }
        }
    }
    let matches = match matches.len() {
        0 => None,
        1 => matches.pop(),
        _ => Some(format!("({})", matches.join(word))),
    };
    match matches {
        Some(expr) if clauses.is_empty() => Clause::Match(expr),
        matches => {
            if let Some(expr) = matches {
                let (sql, values) = match_clause(expr);
                clauses.push(sql);
                params.extend(values);
            }
            Clause::Sql(format!("({})", clauses.join(word)), params)
        }
    }
}

fn clause(term: &SearchTerm) -> Clause {
    let flag = |sql: &str| Clause::Sql(sql.into(), vec![]);
    match term {
        SearchTerm::All(terms) => join(terms, false),
        SearchTerm::Any(terms) => join(terms, true),
        SearchTerm::Text(t) => Clause::Match(text_expression(t)),
        SearchTerm::Label { name, excluded } => {
            let not = if *excluded { "NOT " } else { "" };
            Clause::Sql(
                format!("{not}{LABEL_NAMED}"),
                vec![Value::Text(name.clone()), Value::Text(name.clone())],
            )
        }
        SearchTerm::After(date) => Clause::Sql(
            "t.last_message_at >= ?".into(),
            vec![Value::Integer(day_start(&Local, *date))],
        ),
        SearchTerm::Before(date) => Clause::Sql(
            "t.last_message_at < ?".into(),
            vec![Value::Integer(day_start(&Local, *date))],
        ),
        SearchTerm::Unread(true) => flag("t.unread = 1"),
        SearchTerm::Unread(false) => flag("t.unread = 0"),
        SearchTerm::Starred => flag("t.starred = 1"),
        SearchTerm::HasAttachment => flag("t.has_attachments = 1"),
    }
}

fn query_clauses(q: &ListQuery) -> Sql {
    let mut sql = Sql {
        clauses: Vec::new(),
        params: Vec::new(),
    };
    if !q.account_ids.is_empty() {
        let marks = vec!["?"; q.account_ids.len()].join(", ");
        // The `+` keeps SQLite off the primary key, where it would read and sort the whole account
        // instead of walking a date index and stopping at the page.
        sql.push(
            format!("+t.account_id IN ({marks})"),
            q.account_ids.iter().map(|a| Value::Text(a.clone())),
        );
    }

    let search = q.search.as_ref().filter(|s| !s.is_empty());
    let mailbox = search
        .and_then(|s| s.mailbox.as_deref())
        .unwrap_or(&q.mailbox);
    mailbox_clause(&mut sql, mailbox, q.now);

    if q.filter.unread == Some(true) {
        sql.push("t.unread = 1", []);
    }
    if q.filter.starred == Some(true) {
        sql.push("t.starred = 1", []);
    }
    if q.filter.has_attachments == Some(true) {
        sql.push("t.has_attachments = 1", []);
    }

    sql
}

/// Local threads in the query's mailbox, ignoring its search, cursor and limit.
pub fn count_matching(conn: &Connection, q: &ListQuery) -> StoreResult<u32> {
    let sql = query_clauses(q);
    let statement = format!(
        "SELECT COUNT(*) FROM threads t WHERE {}",
        sql.clauses.join(" AND ")
    );
    Ok(conn
        .prepare_cached(&statement)?
        .query_row(params_from_iter(sql.params.iter()), |r| r.get(0))?)
}

/// Threads found by a search.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub threads: Vec<ThreadSummary>,
    pub next: Option<NextPage>,
    /// Nothing matched as typed; these match a word spelled one letter differently.
    pub respelled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextPage {
    /// Newest first: the last row of this page.
    After(ThreadCursor),
    /// Best match first: how many rows came before.
    Offset(u32),
}

pub fn list_threads(conn: &Connection, q: &ListQuery) -> StoreResult<ThreadPage> {
    let found = find_threads(conn, q, None)?;
    Ok(ThreadPage {
        threads: found.threads,
        next_cursor: match found.next {
            Some(NextPage::After(cursor)) => Some(cursor),
            _ => None,
        },
    })
}

/// Lists newest first or, with `ranked_from`, best match first from that row on. A query without
/// words to rank by is always newest first.
pub fn find_threads(
    conn: &Connection,
    q: &ListQuery,
    ranked_from: Option<u32>,
) -> StoreResult<Found> {
    let terms = q.search.as_ref().map_or(&[][..], |s| &s.terms);
    let found = find(conn, q, terms, ranked_from)?;
    if !found.threads.is_empty() || !terms.iter().any(super::spelling::can_respell) {
        return Ok(found);
    }
    if q.cursor.is_some() || ranked_from.is_some_and(|from| from > 0) {
        // The end of the pages, unless the earlier ones were respelled too.
        let first = ListQuery {
            cursor: None,
            limit: 1,
            ..q.clone()
        };
        if !find(conn, &first, terms, None)?.threads.is_empty() {
            return Ok(found);
        }
    }
    let respelled = super::spelling::respell_unknown(conn, terms)?;
    if let Some(terms) = &respelled {
        let found = find(conn, q, terms, ranked_from)?;
        if !found.threads.is_empty() {
            return Ok(Found {
                respelled: true,
                ..found
            });
        }
    }
    let terms = respelled.as_deref().unwrap_or(terms);
    if let Some(terms) = super::spelling::respell_one_of(conn, terms)? {
        let found = find(conn, q, &terms, ranked_from)?;
        return Ok(Found {
            respelled: !found.threads.is_empty(),
            ..found
        });
    }
    Ok(found)
}

fn find(
    conn: &Connection,
    q: &ListQuery,
    terms: &[SearchTerm],
    ranked_from: Option<u32>,
) -> StoreResult<Found> {
    let limit = q.limit.clamp(1, 500);
    let mut sql = query_clauses(q);
    let mut words = None;
    if let Some(offset) = ranked_from {
        let (texts, filters): (Vec<_>, Vec<_>) = terms
            .iter()
            .cloned()
            .partition(|t| matches!(clause(t), Clause::Match(_)));
        if !texts.is_empty()
            && let Clause::Match(expr) = join(&prefer_whole(texts), false)
        {
            words = Some((expr, offset));
            push_terms(&mut sql, &filters);
        }
    }
    if words.is_none() {
        push_terms(&mut sql, terms);
    }
    let (statement, params) = match &words {
        Some((expr, offset)) => {
            // Ranks on narrow rows first; the wide ones are read for this page only.
            let mut params = vec![Value::Integer(q.now / DAY_MS), Value::Text(expr.clone())];
            params.append(&mut sql.params);
            (
                format!(
                    "SELECT {SUMMARY_COLUMNS} FROM (
                       SELECT t.rowid AS id, t.last_message_at AS at, bm25(threads_fts, 10, 6, 3, 1, 1)
                         * (1 + {NEWNESS} / (1 + max(0, ? - t.last_message_at / {DAY_MS}) / 90.0)) AS place
                       FROM threads_fts CROSS JOIN threads t ON t.rowid = threads_fts.rowid
                       WHERE threads_fts MATCH ? AND {}
                       ORDER BY place, at DESC, id DESC
                       LIMIT {} OFFSET {offset}
                     ) best JOIN threads t ON t.rowid = best.id
                     {SUMMARY_JOINS}
                     ORDER BY best.place, best.at DESC, best.id DESC",
                    sql.clauses.join(" AND "),
                    limit + 1,
                ),
                params,
            )
        }
        None => {
            if let Some(c) = &q.cursor {
                sql.push(
                    "(t.last_message_at, t.account_id, t.id) < (?, ?, ?)",
                    [
                        Value::Integer(c.last_message_at),
                        Value::Text(c.account_id.clone()),
                        Value::Text(c.thread_id.clone()),
                    ],
                );
            }
            (
                format!(
                    "SELECT {SUMMARY_COLUMNS} FROM threads t
                     {SUMMARY_JOINS}
                     WHERE {}
                     ORDER BY t.last_message_at DESC, t.account_id DESC, t.id DESC
                     LIMIT {}",
                    sql.clauses.join(" AND "),
                    limit + 1
                ),
                sql.params,
            )
        }
    };
    let mut threads = conn
        .prepare_cached(&statement)?
        .query_map(params_from_iter(params.iter()), summary_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    let next = if threads.len() > limit as usize {
        threads.truncate(limit as usize);
        match &words {
            Some((_, offset)) => Some(NextPage::Offset(offset + limit)),
            None => threads.last().map(|t| {
                NextPage::After(ThreadCursor {
                    last_message_at: t.last_message_at,
                    account_id: t.account_id.clone(),
                    thread_id: t.id.clone(),
                })
            }),
        }
    } else {
        None
    };
    Ok(Found {
        threads,
        next,
        respelled: false,
    })
}

/// Counts a mail again for having the query's words next to each other or, for a word on its own,
/// for having it whole and not as the start of another. It changes no matches: such a mail already
/// has the first word.
fn prefer_whole(mut terms: Vec<SearchTerm>) -> Vec<SearchTerm> {
    if terms.iter().any(has_words) {
        terms.retain(has_words);
    }
    let loose = |t: &SearchTerm| match t {
        SearchTerm::Text(t) if !t.exact => Some(t.field),
        _ => None,
    };
    let mut start = 0;
    while start < terms.len() {
        let field = loose(&terms[start]);
        let run = terms[start..]
            .iter()
            .take_while(|t| field.is_some() && loose(t) == field)
            .count();
        if run > 0 {
            let words: Vec<&str> = terms[start..start + run]
                .iter()
                .filter_map(|t| match t {
                    SearchTerm::Text(t) => Some(t.text.as_str()),
                    _ => None,
                })
                .collect();
            let phrase = SearchTerm::Text(SearchText {
                field: field.flatten(),
                text: words.join(" "),
                exact: run == 1,
            });
            let first = terms[start].clone();
            terms[start] = SearchTerm::Any(vec![first, phrase]);
        }
        start += run.max(1);
    }
    terms
}

fn push_terms(sql: &mut Sql, terms: &[SearchTerm]) {
    if terms.is_empty() {
        return;
    }
    let (clause, params) = match join(terms, false) {
        Clause::Match(expr) => match_clause(expr),
        Clause::Sql(clause, params) => (clause, params),
    };
    sql.push(clause, params);
}

/// Which of `words` the index holds, or with `prefix` holds a word starting with. Asks about many
/// at once, as nearly all of a misspelled word's neighbours are in no mail.
pub(super) fn indexed<'a>(
    conn: &Connection,
    field: Option<SearchField>,
    words: &'a [String],
    prefix: bool,
) -> StoreResult<Vec<&'a str>> {
    let expr: Vec<String> = words
        .iter()
        .map(|word| {
            let text = SearchText {
                field,
                text: word.clone(),
                exact: !prefix,
            };
            text_expression(&text)
        })
        .collect();
    let any = !words.is_empty()
        && conn
            .prepare_cached("SELECT 1 FROM threads_fts WHERE threads_fts MATCH ?1 LIMIT 1")?
            .exists([expr.join(" OR ")])?;
    Ok(match words {
        _ if !any => vec![],
        [word] => vec![word],
        words => {
            let (left, right) = words.split_at(words.len() / 2);
            let mut found = indexed(conn, field, left, prefix)?;
            found.extend(indexed(conn, field, right, prefix)?);
            found
        }
    })
}

pub fn get_summary(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
) -> StoreResult<Option<ThreadSummary>> {
    let statement = format!(
        "SELECT {SUMMARY_COLUMNS} FROM threads t
         {SUMMARY_JOINS}
         WHERE t.account_id = ?1 AND t.id = ?2"
    );
    Ok(conn
        .prepare_cached(&statement)?
        .query_row(params![account_id, thread_id], summary_from_row)
        .optional()?)
}

fn load_messages(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
) -> StoreResult<Vec<Message>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, thread_id, account_id, from_addr, to_addrs, cc_addrs, bcc_addrs, reply_to, subject, snippet,
           body_html, body_text, received_at, unread, label_ids, attachments, message_id_header, in_reply_to, refs,
           has_html
         FROM messages WHERE account_id = ?1 AND thread_id = ?2 ORDER BY received_at",
    )?;
    let list = |s: String| -> Vec<String> { serde_json::from_str(&s).unwrap_or_default() };
    let rows = stmt.query_map(params![account_id, thread_id], |r| {
        let attachments: String = r.get(15)?;
        let from: String = r.get(3)?;
        Ok(Message {
            id: r.get(0)?,
            thread_id: r.get(1)?,
            account_id: r.get(2)?,
            from_parts: parse_recipient(&from),
            from,
            to: list(r.get(4)?),
            cc: list(r.get(5)?),
            bcc: list(r.get(6)?),
            reply_to: list(r.get(7)?),
            subject: r.get(8)?,
            snippet: r.get(9)?,
            body_html: r.get(10)?,
            body_text: r.get(11)?,
            received_at: r.get(12)?,
            unread: r.get(13)?,
            label_ids: list(r.get(14)?),
            attachments: serde_json::from_str::<Vec<Attachment>>(&attachments).unwrap_or_default(),
            message_id_header: r.get(16)?,
            in_reply_to: r.get(17)?,
            references: r.get(18)?,
            has_html: r.get(19)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// People whose name or address starts with `query` (any word of the name). Those you've written
/// to rank first, a message to them counting thrice one from them; ties go to the most recent.
/// People matching `query`, from mail before `now`, most likely first: those the user writes
/// to, recently, ahead of those who only write to the user.
pub fn search_contacts(
    conn: &Connection,
    query: &str,
    limit: u32,
    now: Timestamp,
) -> StoreResult<Vec<Contact>> {
    // Tuned on replayed sent mail (examples/contact_eval.rs).
    const HALF_LIFE_MS: f64 = 30.0 * 24.0 * 3600.0 * 1000.0;
    const REPLY_WEIGHT: f64 = 0.2;
    const INBOUND_WEIGHT: f64 = 0.02;
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let escaped = q
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    let matches = |name: &str, email: &str| {
        email.to_lowercase().starts_with(&q)
            || name
                .to_lowercase()
                .split(|c: char| c.is_whitespace() || c == '"')
                .any(|word| word.starts_with(&q))
    };
    let recency = |at: Timestamp| 0.5f64.powf((now - at).max(0) as f64 / HALF_LIFE_MS);
    struct Found {
        contact: Contact,
        /// How much to trust `contact.name`; see `Found::name`.
        named: u8,
        sent: f64,
        received: f64,
        last: Timestamp,
    }
    impl Found {
        fn new(email: String) -> Self {
            Self {
                contact: Contact {
                    name: String::new(),
                    email,
                },
                named: 0,
                sent: 0.0,
                received: 0.0,
                last: 0,
            }
        }

        /// Keeps the best name seen: one made up from the address (1) loses to one in a To
        /// line (2), which loses to the one the person signs their own mail with (3).
        fn name(&mut self, header: &str, from_them: bool) {
            let parts = parse_recipient(header);
            let given = header.contains('<') && !parts.full_name.contains('@');
            let named = match (given, from_them) {
                (false, _) => 1,
                (true, false) => 2,
                (true, true) => 3,
            };
            if named > self.named {
                self.contact.name = parts.full_name;
                self.named = named;
            }
        }
    }
    let mut found: HashMap<String, Found> = HashMap::new();
    // The user's own addresses go by the name on the account.
    let mut accounts = conn.prepare_cached("SELECT lower(email), display_name FROM accounts")?;
    let own: Vec<(String, String)> = accounts
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;

    let mut sent = conn.prepare_cached(
        "SELECT to_addrs, cc_addrs, received_at FROM messages
         WHERE from_email IN (SELECT lower(email) FROM accounts)
           AND received_at < ?2
           AND (to_addrs LIKE '%' || ?1 || '%' ESCAPE '\\' OR cc_addrs LIKE '%' || ?1 || '%' ESCAPE '\\')
         ORDER BY received_at DESC LIMIT 1000",
    )?;
    let rows = sent.query_map(params![escaped, now], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (to, cc, at) = row?;
        let list = |s: String| -> Vec<String> { serde_json::from_str(&s).unwrap_or_default() };
        // Cc'd people are half as likely to be who the user writes to next.
        let recipients = list(to)
            .into_iter()
            .map(|r| (r, 1.0))
            .chain(list(cc).into_iter().map(|r| (r, 0.5)));
        for (recipient, share) in recipients {
            let parts = parse_recipient(&recipient);
            let email = parts.email.to_lowercase();
            if email.is_empty() || is_automated(&email) || !matches(&parts.full_name, &email) {
                continue;
            }
            let entry = found
                .entry(email.clone())
                .or_insert_with(|| Found::new(email));
            entry.name(&recipient, false);
            entry.sent += share * recency(at);
            entry.last = entry.last.max(at);
        }
    }

    let mut senders = conn.prepare_cached(
        "SELECT from_addr, from_email, received_at,
           label_ids LIKE '%\"CATEGORY\\_%' ESCAPE '\\' AND label_ids NOT LIKE '%\"CATEGORY\\_PERSONAL\"%' ESCAPE '\\'
         FROM messages
         WHERE from_email != '' AND from_email NOT IN (SELECT lower(email) FROM accounts)
           AND received_at < ?2
           AND (from_email LIKE ?1 || '%' ESCAPE '\\' OR from_addr LIKE ?1 || '%' ESCAPE '\\'
             OR from_addr LIKE '% ' || ?1 || '%' ESCAPE '\\' OR from_addr LIKE '\"' || ?1 || '%' ESCAPE '\\')
         ORDER BY received_at DESC LIMIT 2000",
    )?;
    let rows = senders.query_map(params![escaped, now], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, bool>(3)?,
        ))
    })?;
    for row in rows {
        let (from, email, at, bulk) = row?;
        if is_automated(&email) {
            continue;
        }
        let entry = found
            .entry(email.clone())
            .or_insert_with(|| Found::new(email));
        entry.name(&from, true);
        // Gmail's Promotions, Updates, Social and Forums tabs: lists and notifications.
        if !bulk {
            entry.received += recency(at);
        }
        entry.last = entry.last.max(at);
    }

    for (email, name) in own {
        if let Some(entry) = found.get_mut(&email)
            && !name.is_empty()
        {
            entry.contact.name = name;
        }
    }

    let score = |f: &Found| {
        // Mail from someone the user writes back to says more than mail from a list.
        let weight = if f.sent > 0.0 {
            REPLY_WEIGHT
        } else {
            INBOUND_WEIGHT
        };
        f.sent + weight * f.received
    };
    let mut ranked: Vec<_> = found.into_values().collect();
    ranked.sort_by(|a, b| score(b).total_cmp(&score(a)).then(b.last.cmp(&a.last)));
    Ok(ranked
        .into_iter()
        .take(limit as usize)
        .map(|f| f.contact)
        .collect())
}

/// The user's most recent sent messages, for learning how they write.
pub fn sent_mail(conn: &Connection, limit: u32) -> StoreResult<Vec<SentMail>> {
    let mut stmt = conn.prepare_cached(
        "SELECT to_addrs, body_text, account_id, thread_id, received_at FROM messages
         WHERE from_email IN (SELECT lower(email) FROM accounts)
           AND label_ids LIKE '%\"SENT\"%' AND label_ids NOT LIKE '%\"DRAFT\"%'
         ORDER BY received_at DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![limit], |r| {
        Ok(SentMail {
            to: serde_json::from_str(&r.get::<_, String>(0)?).unwrap_or_default(),
            body: r.get(1)?,
            account_id: r.get(2)?,
            thread_id: r.get(3)?,
            sent_at: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// How many messages a thread has and when the last came, to tell when it changed.
pub fn thread_version(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
) -> StoreResult<(i64, Timestamp)> {
    Ok(conn.query_row(
        "SELECT count(*), coalesce(max(received_at), 0) FROM messages
         WHERE account_id = ?1 AND thread_id = ?2",
        params![account_id, thread_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

/// A thread's messages sent before `before`, drafts aside, for the words a reply may reuse.
pub fn thread_mail(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
    before: Timestamp,
) -> StoreResult<Vec<ThreadMail>> {
    let mut stmt = conn.prepare_cached(
        "SELECT from_addr, body_text FROM messages
         WHERE account_id = ?1 AND thread_id = ?2 AND received_at < ?3
           AND label_ids NOT LIKE '%\"DRAFT\"%'
         ORDER BY received_at",
    )?;
    let rows = stmt.query_map(params![account_id, thread_id, before], |r| {
        Ok(ThreadMail {
            from: r.get(0)?,
            body: r.get(1)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get_thread(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
) -> StoreResult<Option<ThreadDetail>> {
    let Some(thread) = get_summary(conn, account_id, thread_id)? else {
        return Ok(None);
    };
    let messages = load_messages(conn, account_id, thread_id)?;
    let me: String = conn
        .query_row(
            "SELECT email FROM accounts WHERE id = ?1",
            [account_id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_default();
    let mut detail = ThreadDetail::new(thread, messages, &me);
    detail.views = super::views::for_thread(conn, account_id, thread_id)?;
    Ok(Some(detail))
}

pub fn set_thread_history_id(
    conn: &Connection,
    account_id: &str,
    id: &str,
    history_id: Option<&str>,
) -> StoreResult<()> {
    conn.prepare_cached("UPDATE threads SET history_id = ?3 WHERE account_id = ?1 AND id = ?2")?
        .execute(params![account_id, id, history_id])?;
    Ok(())
}

/// Ids from a Gmail listing that are missing locally or whose history id moved since they were fetched.
pub fn outdated_thread_ids(
    conn: &Connection,
    account_id: &str,
    ids: &[String],
    history_ids: &std::collections::HashMap<String, String>,
) -> StoreResult<Vec<String>> {
    let mut stmt =
        conn.prepare_cached("SELECT history_id FROM threads WHERE account_id = ?1 AND id = ?2")?;
    let mut outdated = Vec::new();
    for id in ids {
        let stored: Option<Option<String>> = stmt
            .query_row(params![account_id, id], |r| r.get(0))
            .optional()?;
        let current = match stored {
            Some(Some(stored)) => history_ids.get(id).is_none_or(|listed| *listed == stored),
            _ => false,
        };
        if !current {
            outdated.push(id.clone());
        }
    }
    Ok(outdated)
}

/// Threads stored by an older reading of mail, newest first.
pub fn stale_thread_ids(conn: &Connection, account_id: &str) -> StoreResult<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id FROM threads WHERE account_id = ?1 AND normalized < ?2 ORDER BY last_message_at DESC",
    )?;
    let rows = stmt.query_map(params![account_id, NORMALIZE_VERSION], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn is_stale(conn: &Connection, account_id: &str, id: &str) -> StoreResult<bool> {
    Ok(conn
        .prepare_cached(
            "SELECT 1 FROM threads WHERE account_id = ?1 AND id = ?2 AND normalized < ?3",
        )?
        .exists(params![account_id, id, NORMALIZE_VERSION])?)
}

pub fn missing_thread_ids(
    conn: &Connection,
    account_id: &str,
    ids: &[String],
) -> StoreResult<Vec<String>> {
    let mut stmt =
        conn.prepare_cached("SELECT 1 FROM threads WHERE account_id = ?1 AND id = ?2")?;
    let mut missing = Vec::new();
    for id in ids {
        if !stmt.exists(params![account_id, id])? {
            missing.push(id.clone());
        }
    }
    Ok(missing)
}

/// Local thread ids carrying `label_id` received at or after `since`, newest first.
pub fn thread_ids_with_label_since(
    conn: &Connection,
    account_id: &str,
    label_id: &str,
    since: Timestamp,
) -> StoreResult<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT thread_id FROM thread_labels WHERE account_id = ?1 AND label_id = ?2 AND last_message_at >= ?3
         ORDER BY last_message_at DESC",
    )?;
    let rows = stmt.query_map(params![account_id, label_id, since], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn count_threads(conn: &Connection, account_id: &str) -> StoreResult<u32> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM threads WHERE account_id = ?1",
        [account_id],
        |r| r.get(0),
    )?)
}

/// Whether every message of a stored thread is in Trash or Spam.
pub fn is_discarded(conn: &Connection, account_id: &str, thread_id: &str) -> StoreResult<bool> {
    let statement = format!(
        "SELECT NOT {} FROM threads t WHERE t.account_id = ?1 AND t.id = ?2",
        live(None)
    );
    Ok(conn
        .prepare_cached(&statement)?
        .query_row(params![account_id, thread_id], |r| r.get(0))
        .optional()?
        .unwrap_or(false))
}

pub fn set_snoozed_until(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
    until: Option<Timestamp>,
) -> StoreResult<()> {
    conn.prepare_cached("UPDATE threads SET snoozed_until = ?3 WHERE account_id = ?1 AND id = ?2")?
        .execute(params![account_id, thread_id, until])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_starts_at_its_own_midnight() {
        let start = |zone: chrono_tz::Tz, y, m, d| {
            let ms = day_start(&zone, NaiveDate::from_ymd_opt(y, m, d).unwrap());
            chrono::DateTime::from_timestamp_millis(ms)
                .unwrap()
                .format("%m-%d %H:%M")
                .to_string()
        };
        let toronto = chrono_tz::America::Toronto;
        assert_eq!(start(toronto, 2026, 1, 15), "01-15 05:00");
        assert_eq!(start(toronto, 2026, 7, 15), "07-15 04:00");
        // The clocks change at 2:00 on March 8 and November 1.
        assert_eq!(start(toronto, 2026, 3, 8), "03-08 05:00");
        assert_eq!(start(toronto, 2026, 3, 9), "03-09 04:00");
        assert_eq!(start(toronto, 2026, 11, 1), "11-01 04:00");
        assert_eq!(start(toronto, 2026, 11, 2), "11-02 05:00");
        // In Havana they go from midnight to 1:00, and back from 1:00 to midnight.
        let havana = chrono_tz::America::Havana;
        assert_eq!(start(havana, 2026, 3, 8), "03-08 05:00");
        assert_eq!(start(havana, 2026, 11, 1), "11-01 04:00");
    }

    #[test]
    fn quoted_lines_are_indexed_once() {
        let first = "The contract is attached to this mail.\nYes";
        let reply = "Thanks, signing today.\n> The contract is attached to this mail.\n> Yes";
        assert_eq!(
            fts_body([first, reply]),
            "The contract is attached to this mail.\nYes\nThanks, signing today.\nYes\n"
        );
    }

    #[test]
    fn lists_for_an_account_read_a_date_index_without_sorting() {
        let mut conn = Connection::open_in_memory().unwrap();
        super::super::schema::migrate(&mut conn).unwrap();
        for (mailbox, index) in [
            ("inbox", "threads_inbox"),
            ("all", "threads_all"),
            ("sent", "threads_sent"),
            ("starred", "threads_starred"),
            ("label:Finance", "threads_all"),
            ("trash", "threads_trash"),
        ] {
            let sql = query_clauses(&ListQuery {
                account_ids: vec!["gmail:me@example.com".into()],
                mailbox: mailbox.into(),
                ..Default::default()
            });
            let plan: Vec<String> = conn
                .prepare(&format!(
                    "EXPLAIN QUERY PLAN SELECT t.id FROM threads t WHERE {}
                     ORDER BY t.last_message_at DESC, t.account_id DESC, t.id DESC LIMIT 50",
                    sql.clauses.join(" AND ")
                ))
                .unwrap()
                .query_map(params_from_iter(sql.params.iter()), |r| r.get(3))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert!(plan[0].contains(index), "{mailbox}: {plan:?}");
            assert!(
                !plan.iter().any(|step| step.contains("TEMP B-TREE")),
                "{mailbox}: {plan:?}"
            );
        }
    }
}
