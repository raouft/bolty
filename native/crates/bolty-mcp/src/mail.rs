//! The tools themselves: `Engine` calls with compact results and errors that say what to do next.

use std::collections::BTreeMap;
use std::path::PathBuf;

use bolty_core::store::threads::NextPage;
use bolty_core::store::{meta, threads};
use bolty_core::{CoreError, Engine, ErrorKind, ThreadListRequest};
use bolty_model::actions::ThreadAction;
use bolty_model::compose::{
    ComposeMode, SENDING_LABEL, append_signature, composer_html, draft_has_content,
};
use bolty_model::search::SearchQuery;
use bolty_model::snippets::parse_recipient;
use bolty_model::{
    Account, Attachment, Draft, DraftStatus, Message, SnoozeKind, ThreadCursor, ThreadFilter,
    ThreadSummary, Timestamp, label_mailbox_id,
};
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
use serde::Serialize;

use crate::args::*;
use crate::preview::{self, Picture};
use crate::rich;
use crate::save::save;
use crate::text::{clip, decode, message_text, slice};

const DEFAULT_ROWS: u32 = 20;
const MAX_ROWS: u32 = 100;
const DEFAULT_CHARS: usize = 20_000;
const MIN_CHARS: usize = 500;
const MAX_CHARS: usize = 100_000;
const MAX_THREADS: usize = 100;
const SNIPPET_CHARS: usize = 120;
const SUBJECT_CHARS: usize = 300;
const MAX_LISTED: usize = 20;
const MAX_ATTACHMENT_BYTES: u64 = 10 * 1024 * 1024;
/// Marks the cursor of a search sorted by relevance: the rows before it are counted, not dated.
const RANKED: &str = "best";
const MAILBOXES: [&str; 9] = [
    "inbox", "starred", "sent", "drafts", "archive", "snoozed", "spam", "trash", "all",
];
/// Gmail search operators Bolty would otherwise take for words, and so find nothing.
const UNSUPPORTED: [&str; 16] = [
    "newer_than",
    "older_than",
    "newer",
    "older",
    "filename",
    "category",
    "deliveredto",
    "list",
    "rfc822msgid",
    "larger",
    "smaller",
    "size",
    "cc",
    "bcc",
    "is",
    "has",
];

/// A message for the model: what went wrong and what to do about it.
#[derive(Debug)]
pub struct ToolError(pub String);
pub type ToolResult<T> = Result<T, ToolError>;

fn fail<T>(message: impl Into<String>) -> ToolResult<T> {
    Err(ToolError(message.into()))
}

impl From<CoreError> for ToolError {
    fn from(e: CoreError) -> Self {
        let next = match e.kind() {
            _ if matches!(e, CoreError::UnknownAccount(_)) => {
                "Ask the user to sign in to this account again in Bolty."
            }
            ErrorKind::Offline => {
                "Gmail can't be reached right now. Mail already on this Mac still works; try this again later."
            }
            ErrorKind::AuthExpired => "Ask the user to sign in to this account again in Bolty.",
            ErrorKind::NotFound => "Search again for a current id.",
            ErrorKind::Invalid => "Correct this and call again.",
            ErrorKind::Cancelled | ErrorKind::Internal => {
                "Try once more; if it fails again, tell the user."
            }
        };
        let what = clip(&e.to_string(), 300);
        Self(format!("{}. {next}", what.trim_end_matches('.')))
    }
}

fn store_error(e: impl Into<CoreError>) -> ToolError {
    e.into().into()
}

#[derive(Serialize)]
pub struct Accounts {
    accounts: Vec<AccountRow>,
}

#[derive(Serialize)]
struct AccountRow {
    account: String,
    name: String,
    unread: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    labels: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
}

#[derive(Serialize)]
pub struct Threads {
    threads: Vec<Row>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<&'static str>,
}

#[derive(Serialize)]
struct Row {
    id: String,
    /// Senders of a thread.
    #[serde(skip_serializing_if = "String::is_empty")]
    from: String,
    /// Recipients of a draft.
    #[serde(skip_serializing_if = "String::is_empty")]
    to: String,
    subject: String,
    date: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    snippet: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    flags: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    labels: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    messages: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<String>,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum Read {
    Thread(ThreadText),
    Draft(DraftText),
}

#[derive(Serialize)]
pub struct ThreadText {
    id: String,
    account: String,
    subject: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    flags: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    labels: Vec<String>,
    message_count: usize,
    /// The user's unsent reply.
    #[serde(skip_serializing_if = "Option::is_none")]
    reply_draft_id: Option<String>,
    messages: Vec<MessagePart>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

#[derive(Serialize)]
struct MessagePart {
    id: String,
    from: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    to: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    cc: String,
    date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    subject: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unread: bool,
    text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    trimmed: bool,
    /// The text starts or ends in the middle of the message.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    partial: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<File>,
}

#[derive(Serialize)]
struct File {
    /// Missing for a file that can't be read here, as on a draft.
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    name: String,
    #[serde(rename = "type")]
    mime: String,
    bytes: u64,
}

#[derive(Serialize)]
pub struct DraftText {
    draft_id: String,
    status: &'static str,
    account: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    thread_id: Option<String>,
    to: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cc: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    bcc: Vec<String>,
    subject: String,
    /// "html" when the body has formatting; plain text otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<File>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sends_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
}

pub enum Content {
    Text(AttachmentText),
    Picture { name: String, picture: Picture },
}

#[derive(Serialize)]
pub struct Saved {
    path: String,
    bytes: usize,
}

#[derive(Serialize)]
pub struct AttachmentText {
    name: String,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_offset: Option<usize>,
}

#[derive(Serialize)]
pub struct Organized {
    done: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    until: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    failed: Vec<Failure>,
}

#[derive(Serialize)]
struct Failure {
    ids: Vec<String>,
    error: String,
}

#[derive(Serialize)]
pub struct Contacts {
    contacts: Vec<ContactRow>,
}

#[derive(Serialize)]
struct ContactRow {
    #[serde(skip_serializing_if = "String::is_empty")]
    name: String,
    email: String,
}

/// Which connected accounts a call is about.
struct Scope {
    accounts: Vec<Account>,
    /// Rows name their account only when it isn't obvious.
    several: bool,
}

impl Scope {
    fn email(&self, id: &str) -> String {
        self.accounts
            .iter()
            .find(|a| a.id == id)
            .map_or_else(|| id.to_string(), |a| a.email.clone())
    }

    fn row_email(&self, id: &str) -> Option<String> {
        self.several.then(|| self.email(id))
    }

    fn ids(&self) -> Vec<String> {
        self.accounts.iter().map(|a| a.id.clone()).collect()
    }
}

#[derive(Clone)]
pub struct Mail {
    engine: Engine,
    downloads: Option<PathBuf>,
}

impl Mail {
    pub fn new(engine: Engine, downloads: Option<PathBuf>) -> Self {
        Self { engine, downloads }
    }

    pub async fn list_accounts(&self, _: ListAccounts) -> ToolResult<Accounts> {
        let states = self.engine.sync_states();
        let mut accounts = Vec::new();
        for a in self.engine.accounts().await? {
            let labels = self.engine.labels(&a.id).await?;
            let error = states
                .iter()
                .find(|s| s.account_id == a.id)
                .and_then(|s| s.last_error.clone());
            accounts.push(AccountRow {
                account: a.email,
                name: a.display_name,
                unread: a.unread_count,
                labels: labels
                    .into_iter()
                    .filter(|l| !l.system)
                    .map(|l| l.name)
                    .collect(),
                problem: if a.needs_sign_in {
                    Some("Not syncing: the user has to sign in again in Bolty.".into())
                } else {
                    error.map(|e| clip(&e, 200))
                },
            });
        }
        Ok(Accounts { accounts })
    }

    pub async fn search_threads(&self, args: SearchThreads) -> ToolResult<Threads> {
        let scope = self.scope(args.account.as_deref()).await?;
        let query = args.query.filter(|q| !q.trim().is_empty());
        if let Some(q) = &query {
            check_query(q)?;
        }
        let mailbox = match args.mailbox.as_deref().map(str::trim) {
            None | Some("") if query.is_some() => "all".to_string(),
            None | Some("") => "inbox".to_string(),
            Some(m) => self.mailbox(&scope, m).await?,
        };
        let limit = args.limit.unwrap_or(DEFAULT_ROWS).clamp(1, MAX_ROWS);
        if mailbox == "drafts" && query.is_none() {
            return self.drafts(&scope, limit, args.cursor.as_deref()).await;
        }
        let (cursor, ranked_from) = match args.cursor.as_deref() {
            None if args.sort == Some(Sort::Newest) => (None, None),
            None => (None, Some(0)),
            Some(c) => match c.strip_prefix(RANKED) {
                Some(from) => (None, Some(from.parse().map_err(|_| bad_cursor())?)),
                None => (Some(parse_cursor(c)?), None),
            },
        };
        if ranked_from.is_some_and(|from| from > 0)
            && query
                .as_deref()
                .is_none_or(|q| SearchQuery::parse(q).texts().is_empty())
        {
            return Err(bad_cursor());
        }
        let first = cursor.is_none() && ranked_from.is_none_or(|from| from == 0);
        let page = self
            .engine
            .find_threads(
                ThreadListRequest {
                    account_ids: scope.ids(),
                    mailbox: mailbox.clone(),
                    filter: ThreadFilter::default(),
                    query: query.clone(),
                    limit,
                    cursor,
                },
                ranked_from,
            )
            .await?;
        let hint = if page.respelled {
            Some("Nothing matched as typed. These match a spelling one letter away.")
        } else if page.threads.is_empty() && first && query.is_some() {
            Some(
                "No match in downloaded mail. Try fewer or shorter words, or mailbox spam or trash.",
            )
        } else {
            None
        };
        Ok(Threads {
            hint,
            next_cursor: page.next.map(|next| match next {
                NextPage::After(c) => {
                    format!("{}:{}:{}", c.last_message_at, c.thread_id, c.account_id)
                }
                NextPage::Offset(from) => format!("{RANKED}{from}"),
            }),
            threads: page
                .threads
                .iter()
                .map(|t| row(t, &scope, &mailbox))
                .collect(),
        })
    }

    async fn drafts(&self, scope: &Scope, limit: u32, cursor: Option<&str>) -> ToolResult<Threads> {
        let from: usize = match cursor {
            None => 0,
            Some(c) => c.parse().map_err(|_| bad_cursor())?,
        };
        let mut drafts = self.engine.drafts(scope.ids()).await?;
        drafts.sort_by_key(|d| std::cmp::Reverse(d.updated_at));
        let end = from.saturating_add(limit as usize);
        Ok(Threads {
            next_cursor: (end < drafts.len()).then(|| end.to_string()),
            hint: None,
            threads: drafts
                .iter()
                .skip(from)
                .take(limit as usize)
                .map(|d| Row {
                    id: d.id.clone(),
                    from: String::new(),
                    to: people(&d.to),
                    subject: clip(&d.subject, SUBJECT_CHARS),
                    date: iso(d.updated_at),
                    snippet: snippet(&d.body_text),
                    flags: match d.status {
                        DraftStatus::Scheduled | DraftStatus::Sending => vec!["draft", "sending"],
                        DraftStatus::Error => vec!["draft", "send_failed"],
                        _ => vec!["draft"],
                    },
                    labels: vec![],
                    messages: None,
                    account: scope.row_email(&d.account_id),
                })
                .collect(),
        })
    }

    pub async fn read_thread(&self, args: ReadThread) -> ToolResult<Read> {
        check_id(&args.id)?;
        let max = chars(args.max_chars);
        let scope = self.scope(args.account.as_deref()).await?;
        let found = self.find_thread(&scope, &args.id).await?;
        if found.is_none()
            && let Some(draft) = self.engine.draft(args.id.clone()).await?
        {
            let from = match args.cursor.as_deref() {
                None => 0,
                Some(c) => c.parse().map_err(|_| bad_cursor())?,
            };
            return Ok(Read::Draft(
                self.draft_text(draft, Some((from, max))).await?,
            ));
        }
        let account_id = match (&found, scope.accounts.as_slice()) {
            (Some(t), _) => t.account_id.clone(),
            // Not downloaded yet, as an id from elsewhere can be; the engine asks Gmail.
            (None, [only]) => only.id.clone(),
            (None, _) => {
                return fail(format!(
                    "No thread {} on this Mac. Use an id from search_threads, or pass account to look in Gmail.",
                    args.id
                ));
            }
        };
        let Some(detail) = self.engine.get_thread(&account_id, &args.id).await? else {
            return fail(format!(
                "No thread {}. It may have been deleted; use an id from search_threads.",
                args.id
            ));
        };
        let messages: Vec<&Message> = detail
            .messages
            .iter()
            .rev()
            .filter(|m| !detail.trashed_message_ids.contains(&m.id))
            // Not sent yet, and it may still be undone.
            .filter(|m| !m.label_ids.iter().any(|l| l == SENDING_LABEL))
            .collect();
        let (start, mut offset) = match args.cursor.as_deref() {
            None => (0, 0),
            Some(c) => {
                let (id, offset) = c.rsplit_once(':').ok_or_else(bad_cursor)?;
                let at = messages.iter().position(|m| m.id == id);
                (
                    at.ok_or_else(bad_cursor)?,
                    offset.parse().map_err(|_| bad_cursor())?,
                )
            }
        };
        let mut left = max;
        let mut parts = Vec::new();
        let mut next_cursor = None;
        for m in &messages[start..] {
            let body = message_text(m, args.full);
            let (text, next) = slice(&body.text, offset, left).ok_or_else(bad_cursor)?;
            // A message cut short here but whole on the next page is better read there.
            if next.is_some() && !parts.is_empty() {
                next_cursor = Some(format!("{}:0", m.id));
                break;
            }
            left = left.saturating_sub(text.chars().count().max(1));
            parts.push(MessagePart {
                id: m.id.clone(),
                from: m.from.clone(),
                to: people(&m.to),
                cc: people(&m.cc),
                date: iso(m.received_at),
                subject: (!same_subject(&m.subject, &detail.thread.subject))
                    .then(|| clip(&m.subject, SUBJECT_CHARS)),
                unread: m.unread,
                text: text.to_string(),
                trimmed: body.trimmed,
                partial: offset > 0 || next.is_some(),
                attachments: files(m, args.full),
            });
            if let Some(next) = next {
                next_cursor = Some(format!("{}:{next}", m.id));
                break;
            }
            offset = 0;
        }
        let reply = self
            .engine
            .thread_draft(account_id.clone(), args.id.clone())
            .await?;
        let t = &detail.thread;
        Ok(Read::Thread(ThreadText {
            id: t.id.clone(),
            account: scope.email(&account_id),
            subject: clip(&t.subject, SUBJECT_CHARS),
            flags: flags(t, ""),
            labels: t.labels.iter().map(|l| l.name.clone()).collect(),
            message_count: messages.len(),
            reply_draft_id: reply.map(|d| d.id),
            messages: parts,
            next_cursor,
        }))
    }

    pub async fn read_attachment(&self, args: ReadAttachment) -> ToolResult<Content> {
        let a = self
            .find_attachment(
                args.account.as_deref(),
                &args.thread_id,
                &args.attachment_id,
            )
            .await?;
        let name = clip(&a.filename, 100);
        let refuse = |why: &str| {
            fail(format!(
                "{name} {why}. Use save_attachment if the user wants the file."
            ))
        };
        if a.size > MAX_ATTACHMENT_BYTES {
            return refuse(&format!("is too large to read here ({} bytes)", a.size));
        }
        let not_shown = format!("is {}, which can't be shown here", a.mime_type);
        let kind = kind(&a);
        if kind == Kind::Other {
            return refuse(&not_shown);
        }
        let bytes = self.attachment_bytes(&a).await?;
        let pdf = bytes.starts_with(b"%PDF-");
        let text = match kind {
            Kind::Picture if !pdf => {
                return match blocking(move || preview::picture(&bytes)).await? {
                    Some(picture) => Ok(Content::Picture { name, picture }),
                    None => refuse(&not_shown),
                };
            }
            _ if pdf => match blocking(move || preview::pdf_text(&bytes)).await? {
                Some(text) if text.trim().is_empty() => {
                    return refuse("has no text in it, so it's probably a scan");
                }
                Some(text) => text,
                None => return refuse("can't be opened: it's damaged or needs a password"),
            },
            _ => match decode(&bytes, &a.mime_type, &a.filename) {
                Some(text) => text,
                None => return refuse(&not_shown),
            },
        };
        let Some((part, next_offset)) = slice(&text, args.offset, chars(args.max_chars)) else {
            return fail(
                "offset is not a position in this file. Use next_offset, or 0 to start over.",
            );
        };
        Ok(Content::Text(AttachmentText {
            name: a.filename.clone(),
            text: part.to_string(),
            next_offset,
        }))
    }

    pub async fn save_attachment(&self, args: SaveAttachment) -> ToolResult<Saved> {
        let a = self
            .find_attachment(
                args.account.as_deref(),
                &args.thread_id,
                &args.attachment_id,
            )
            .await?;
        let Some(folder) = self.downloads.clone() else {
            return fail(
                "The Downloads folder can't be found. Ask the user to save it from Bolty.",
            );
        };
        let bytes = self.attachment_bytes(&a).await?;
        let size = bytes.len();
        match blocking(move || save(&folder, &a.filename, &bytes)).await? {
            Ok(path) => Ok(Saved {
                path: path.to_string_lossy().into_owned(),
                bytes: size,
            }),
            Err(e) => fail(format!(
                "The file could not be saved to Downloads: {e}. Tell the user."
            )),
        }
    }

    async fn find_attachment(
        &self,
        account: Option<&str>,
        thread_id: &str,
        id: &str,
    ) -> ToolResult<Attachment> {
        check_id(thread_id)?;
        let scope = self.scope(account).await?;
        let Some(thread) = self.find_thread(&scope, thread_id).await? else {
            return fail(format!(
                "No thread {thread_id}. Use an id from search_threads."
            ));
        };
        let detail = self
            .engine
            .get_thread(&thread.account_id, &thread.id)
            .await?;
        let attachment = detail.as_ref().and_then(|d| {
            let (message, index) = id.rsplit_once(':')?;
            let message = d.messages.iter().find(|m| m.id == message)?;
            message.attachments.get(index.parse::<usize>().ok()?)
        });
        match attachment {
            Some(a) => Ok(a.clone()),
            None => fail(format!(
                "No attachment {} in this thread. Use an id from read_thread.",
                clip(id, 80)
            )),
        }
    }

    async fn attachment_bytes(&self, a: &Attachment) -> ToolResult<Vec<u8>> {
        let Some(gmail_id) = &a.attachment_id else {
            return fail(format!(
                "{} has no content in Gmail.",
                clip(&a.filename, 100)
            ));
        };
        Ok(self
            .engine
            .attachment(&a.account_id, &a.message_id, gmail_id)
            .await?)
    }

    pub async fn organize_threads(&self, args: OrganizeThreads) -> ToolResult<Organized> {
        if args.thread_ids.is_empty() || args.thread_ids.len() > MAX_THREADS {
            return fail(format!(
                "thread_ids needs 1 to {MAX_THREADS} ids; got {}. Split larger jobs into several calls.",
                args.thread_ids.len()
            ));
        }
        let labelling = matches!(args.action, Action::AddLabels | Action::RemoveLabels);
        if labelling == args.labels.is_empty() {
            return fail("Pass labels with add_labels and remove_labels, and only with those.");
        }
        if (args.action == Action::Snooze) != args.until.is_some() {
            return fail("Pass until with snooze, and only with snooze.");
        }
        let wake_at = args.until.as_deref().map(|u| self.when(u)).transpose()?;
        let scope = self.scope(args.account.as_deref()).await?;

        let mut failed = Vec::new();
        let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for id in &args.thread_ids {
            let thread = match check_id(id) {
                Ok(()) => self.find_thread(&scope, id).await?,
                Err(_) => None,
            };
            if let Some(t) = thread {
                let ids = found.entry(t.account_id).or_default();
                if !ids.contains(&t.id) {
                    ids.push(t.id);
                }
                continue;
            }
            let draft = self.engine.draft(id.clone()).await?.is_some();
            failed.push(Failure {
                ids: vec![clip(id, 80)],
                error: if draft {
                    "This is a draft: change it with save_draft. Only the user can discard it, in Bolty."
                } else {
                    "No such thread. Use an id from search_threads."
                }
                .into(),
            });
        }
        let mut done = 0;
        for (account, ids) in found {
            match self.organize(&scope, &account, &ids, &args, wake_at).await {
                Ok(()) => done += ids.len(),
                Err(ToolError(error)) => failed.push(Failure { ids, error }),
            }
        }
        if done == 0 {
            let reasons: Vec<String> = failed
                .iter()
                .take(5)
                .map(|f| format!("{}: {}", f.ids.join(", "), f.error))
                .collect();
            return fail(format!("Nothing was changed. {}", reasons.join(" ")));
        }
        Ok(Organized {
            done,
            until: wake_at.map(iso),
            failed,
        })
    }

    async fn organize(
        &self,
        scope: &Scope,
        account: &str,
        ids: &[String],
        args: &OrganizeThreads,
        wake_at: Option<Timestamp>,
    ) -> ToolResult<()> {
        let action = match args.action {
            Action::Snooze => {
                let at = wake_at.ok_or_else(|| ToolError("Pass until with snooze.".into()))?;
                for id in ids {
                    self.engine
                        .snooze(account, id, at, SnoozeKind::Snooze)
                        .await?;
                }
                return Ok(());
            }
            Action::Unsnooze => {
                for id in ids {
                    self.engine.unsnooze(account, id).await?;
                }
                return Ok(());
            }
            Action::AddLabels => ThreadAction::AddLabels {
                label_ids: self.label_ids(scope, account, args).await?,
            },
            Action::RemoveLabels => ThreadAction::RemoveLabels {
                label_ids: self.label_ids(scope, account, args).await?,
            },
            Action::Archive => ThreadAction::Archive,
            Action::Inbox => ThreadAction::MoveToInbox,
            Action::Read => ThreadAction::MarkRead,
            Action::Unread => ThreadAction::MarkUnread,
            Action::Star => ThreadAction::Star,
            Action::Unstar => ThreadAction::Unstar,
            Action::Trash => ThreadAction::Trash,
            Action::Untrash => ThreadAction::Restore,
            Action::Spam => ThreadAction::Spam,
            Action::NotSpam => ThreadAction::NotSpam,
            Action::Mute => ThreadAction::Mute,
            Action::Unmute => ThreadAction::Unmute,
        };
        Ok(self.engine.perform(account, ids.to_vec(), action).await?)
    }

    async fn label_ids(
        &self,
        scope: &Scope,
        account: &str,
        args: &OrganizeThreads,
    ) -> ToolResult<Vec<String>> {
        let labels = self.engine.labels(account).await?;
        let mut ids = Vec::new();
        for name in &args.labels {
            let name = name.trim();
            let known = labels
                .iter()
                .find(|l| !l.system && l.name.to_lowercase() == name.to_lowercase());
            if let Some(l) = known {
                ids.push(l.id.clone());
            } else if args.create_labels && args.action == Action::AddLabels {
                ids.push(self.engine.create_label(account, name).await?.id);
            } else {
                let names = labels.iter().filter(|l| !l.system).map(|l| l.name.as_str());
                return fail(format!(
                    "{} has no label \"{}\". It has: {}. Pick one, or pass create_labels: true with add_labels.",
                    scope.email(account),
                    clip(name, 80),
                    list(names)
                ));
            }
        }
        Ok(ids)
    }

    pub async fn save_draft(&self, args: SaveDraft) -> ToolResult<DraftText> {
        for r in [&args.to, &args.cc, &args.bcc]
            .into_iter()
            .flatten()
            .flatten()
        {
            check_recipient(r)?;
        }
        if args
            .subject
            .as_ref()
            .is_some_and(|s| s.contains(char::is_control))
        {
            return fail("subject has to be a single line of text.");
        }
        let mut draft = match &args.draft_id {
            Some(id) => self.editable_draft(id, &args).await?,
            None => self.new_draft(&args).await?,
        };
        if let Some(to) = args.to {
            draft.to = to;
        }
        if let Some(cc) = args.cc {
            draft.cc = cc;
        }
        if let Some(bcc) = args.bcc {
            draft.bcc = bcc;
        }
        if let Some(subject) = args.subject {
            draft.subject = subject;
        }
        if let Some(body) = args.body {
            let signature = self.engine.signature(&draft.account_id).await?;
            let signed = signature.trim();
            let had = !signed.is_empty() && draft.body_text.trim_end().ends_with(signed);
            let body = body.trim_end().replace("\r\n", "\n");
            // Put back below as it is, since it isn't Markdown.
            let body = match body.strip_suffix(signed) {
                Some(above) if had => match above.strip_suffix("--\n") {
                    Some(above) if above.is_empty() || above.ends_with('\n') => above.trim_end(),
                    _ => &body,
                },
                _ => &body,
            };
            let rich = match args.format.unwrap_or_default() {
                BodyFormat::Markdown => Some(rich::from_markdown(body)),
                BodyFormat::Html => Some(rich::from_html(body)),
                BodyFormat::Text => None,
            };
            (draft.body_html, draft.body_text) = match rich {
                Some(Ok(rich)) => (rich.html, rich.text),
                Some(Err(rich::TooDeep)) => return fail("body is nested too deeply. Simplify it."),
                None => (composer_html(body), body.to_string()),
            };
            let has = draft.body_text.ends_with(signed);
            if had && !has {
                append_signature(&mut draft, signed);
            }
        }
        // Closing an empty draft would discard it.
        if !draft_has_content(&draft) {
            return fail(
                "That leaves the draft empty. Pass at least a body, a subject or a recipient; replies need a body.",
            );
        }
        // Closing it is what sends it on to Gmail without waiting for more typing.
        match self.engine.close_draft(draft, true).await? {
            Some(saved) => self.draft_text(saved, None).await,
            None => fail("The draft was not saved. Call again."),
        }
    }

    async fn editable_draft(&self, id: &str, args: &SaveDraft) -> ToolResult<Draft> {
        if args.kind.is_some() || args.thread_id.is_some() || args.account.is_some() {
            return fail(
                "kind, thread_id and account are only for new drafts. Leave them out to update draft_id, or leave out draft_id.",
            );
        }
        let draft = self.stored_draft(id).await?;
        match draft.status {
            DraftStatus::Scheduled => fail(
                "This draft is already on its way out. It can be changed once the send is cancelled.",
            ),
            DraftStatus::Sending | DraftStatus::Sent => {
                fail("This draft has been sent. Create a new one instead.")
            }
            _ => Ok(draft),
        }
    }

    async fn new_draft(&self, args: &SaveDraft) -> ToolResult<Draft> {
        let scope = self.scope(args.account.as_deref()).await?;
        let mode = match args.kind.unwrap_or(DraftKind::New) {
            DraftKind::New if args.thread_id.is_some() => {
                return fail("With thread_id, set kind to reply, reply_all or forward.");
            }
            DraftKind::New => {
                // Accounts come in the user's order; the first is their default sender.
                let sender = &scope.accounts[0].id;
                return Ok(self.engine.compose(sender, ComposeMode::New, None).await?);
            }
            DraftKind::Reply => ComposeMode::Reply,
            DraftKind::ReplyAll => ComposeMode::ReplyAll,
            DraftKind::Forward => ComposeMode::Forward,
        };
        let Some(thread_id) = &args.thread_id else {
            return fail("Replies and forwards need the thread_id they answer.");
        };
        check_id(thread_id)?;
        let Some(thread) = self.find_thread(&scope, thread_id).await? else {
            return fail(format!(
                "No thread {thread_id}. Use an id from search_threads."
            ));
        };
        if mode != ComposeMode::Forward {
            let started = self
                .engine
                .thread_draft(thread.account_id.clone(), thread.id.clone())
                .await?;
            if let Some(d) = started {
                return fail(format!(
                    "This thread already has an unsent reply, draft {}. Read it with read_thread; pass it as draft_id to change it.",
                    d.id
                ));
            }
        }
        Ok(self
            .engine
            .compose(&thread.account_id, mode, Some(thread.id))
            .await?)
    }

    pub async fn send_draft(&self, args: DraftId) -> ToolResult<DraftText> {
        let draft = self.stored_draft(&args.draft_id).await?;
        match draft.status {
            DraftStatus::Scheduled => return self.draft_text(draft, None).await,
            DraftStatus::Sending | DraftStatus::Sent => {
                return fail("This draft has already been sent.");
            }
            _ => {}
        }
        let delay = self.engine.settings().await?.undo_send.ms();
        let sending = self.engine.send_draft(draft, delay.into()).await?;
        self.draft_text(sending, None).await
    }

    pub async fn cancel_send(&self, args: DraftId) -> ToolResult<DraftText> {
        if let Some(draft) = self.engine.cancel_send(&args.draft_id).await? {
            return self.draft_text(draft, None).await;
        }
        match self.engine.draft(args.draft_id.clone()).await? {
            Some(d) if matches!(d.status, DraftStatus::Local | DraftStatus::Error) => {
                fail("This draft isn't being sent, so there is nothing to cancel.")
            }
            Some(_) => fail("Too late: the mail has gone out. Tell the user."),
            // A sent draft is deleted, so it looks the same as one that never existed.
            None => fail(format!(
                "No draft {} is waiting to be sent. If the id is right, the mail has gone out: check search_threads with mailbox sent and tell the user.",
                clip(&args.draft_id, 80)
            )),
        }
    }

    pub async fn search_contacts(&self, args: SearchContacts) -> ToolResult<Contacts> {
        if args.query.trim().is_empty() {
            return fail("query is empty. Pass the start of a name or address.");
        }
        let limit = args.limit.unwrap_or(10).clamp(1, 50);
        let contacts = self.engine.search_contacts(args.query, limit).await?;
        Ok(Contacts {
            contacts: contacts
                .into_iter()
                .map(|c| ContactRow {
                    name: clip(&c.name, 100),
                    email: c.email,
                })
                .collect(),
        })
    }

    // ---- shared lookups ----

    /// The account asked for, or all of them; never empty.
    async fn scope(&self, wanted: Option<&str>) -> ToolResult<Scope> {
        let mut accounts = self
            .engine
            .db()
            .read(|c| {
                let mut accounts = Vec::new();
                for id in meta::account_ids(c)? {
                    accounts.extend(meta::get_account(c, &id)?);
                }
                Ok(accounts)
            })
            .await
            .map_err(store_error)?;
        let several = accounts.len() > 1;
        if accounts.is_empty() {
            return fail("No account is connected. Ask the user to add one in Bolty.");
        }
        if let Some(wanted) = wanted.map(str::trim).filter(|w| !w.is_empty()) {
            let emails = list(accounts.iter().map(|a| a.email.as_str()));
            accounts.retain(|a| a.email.eq_ignore_ascii_case(wanted) || a.id == wanted);
            if accounts.is_empty() {
                return fail(format!(
                    "No account {}. Connected: {emails}.",
                    clip(wanted, 80)
                ));
            }
        }
        Ok(Scope { accounts, several })
    }

    async fn find_thread(&self, scope: &Scope, id: &str) -> ToolResult<Option<ThreadSummary>> {
        let (accounts, id) = (scope.ids(), id.to_string());
        self.engine
            .db()
            .read(move |c| {
                for account in &accounts {
                    if let Some(t) = threads::get_summary(c, account, &id)? {
                        return Ok(Some(t));
                    }
                }
                Ok(None)
            })
            .await
            .map_err(store_error)
    }

    async fn stored_draft(&self, id: &str) -> ToolResult<Draft> {
        match self.engine.draft(id.to_string()).await? {
            Some(d) => Ok(d),
            None => fail(format!(
                "No draft {}. It may have been sent or discarded; search_threads with mailbox drafts lists the current ones.",
                clip(id, 80)
            )),
        }
    }

    /// The mailbox id for what the model asked for.
    async fn mailbox(&self, scope: &Scope, wanted: &str) -> ToolResult<String> {
        let lower = wanted.to_lowercase();
        if MAILBOXES.contains(&lower.as_str()) {
            return Ok(lower);
        }
        let name = match wanted.get(..6) {
            Some(prefix) if prefix.eq_ignore_ascii_case("label:") => wanted[6..].trim(),
            _ => wanted,
        };
        let mut names = Vec::new();
        for id in scope.ids() {
            for l in self
                .engine
                .labels(&id)
                .await?
                .into_iter()
                .filter(|l| !l.system)
            {
                if l.name.to_lowercase() == name.to_lowercase() {
                    return Ok(label_mailbox_id(&l.name));
                }
                names.push(l.name);
            }
        }
        fail(format!(
            "No mailbox \"{}\". Use {}, or label:<name> with one of: {}.",
            clip(wanted, 80),
            MAILBOXES.join(", "),
            list(names.iter().map(String::as_str))
        ))
    }

    /// A date the model gave, or words the app's snooze box understands.
    fn when(&self, text: &str) -> ToolResult<Timestamp> {
        let text = text.trim();
        let local = |at: NaiveDateTime| {
            Local
                .from_local_datetime(&at)
                .earliest()
                .map(|t| t.timestamp_millis())
        };
        let at = DateTime::parse_from_rfc3339(text)
            .map(|t| t.timestamp_millis())
            .ok()
            .or_else(|| {
                ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"]
                    .iter()
                    .find_map(|f| NaiveDateTime::parse_from_str(text, f).ok())
                    // The app's snoozes wake at 8 when only a day is given.
                    .or_else(|| {
                        NaiveDate::parse_from_str(text, "%Y-%m-%d")
                            .ok()?
                            .and_hms_opt(8, 0, 0)
                    })
                    .and_then(local)
            })
            .or_else(|| self.engine.parse_when(text));
        match at {
            Some(at) if at > Local::now().timestamp_millis() => Ok(at),
            Some(at) => fail(format!(
                "until is in the past ({}). It is now {}.",
                iso(at),
                iso(Local::now().timestamp_millis())
            )),
            None => fail(format!(
                "Can't read until \"{}\". Use an ISO time like 2026-10-05T09:00, or words like \"tomorrow 9am\".",
                clip(text, 80)
            )),
        }
    }

    /// `body`: where to start in the text and how much to return, or None to leave it out.
    async fn draft_text(&self, d: Draft, body: Option<(usize, usize)>) -> ToolResult<DraftText> {
        let account_id = d.account_id.clone();
        let account = self
            .engine
            .db()
            .read(move |c| meta::get_account(c, &account_id))
            .await
            .map_err(store_error)?;
        let mut format = None;
        let (body, next) = match body {
            None => (None, None),
            Some((from, max)) => {
                // Plain text would lose the formatting when the client saves its edit.
                let html = rich::from_html(&d.body_html)
                    .ok()
                    .filter(|rich| rich.formatted)
                    .map(|rich| rich.html);
                format = html.is_some().then_some("html");
                let (text, next) = slice(html.as_ref().unwrap_or(&d.body_text), from, max)
                    .ok_or_else(bad_cursor)?;
                (Some(text.to_string()), next)
            }
        };
        Ok(DraftText {
            status: match d.status {
                DraftStatus::Scheduled => "scheduled",
                DraftStatus::Sending => "sending",
                DraftStatus::Sent => "sent",
                DraftStatus::Error => "send_failed",
                _ => "draft",
            },
            draft_id: d.id,
            account: account.map_or(d.account_id, |a| a.email),
            thread_id: d.thread_id,
            to: d.to,
            cc: d.cc,
            bcc: d.bcc,
            subject: d.subject,
            format,
            body,
            next_cursor: next.map(|n| n.to_string()),
            attachments: d
                .attachments
                .into_iter()
                .map(|a| File {
                    id: None,
                    name: a.filename,
                    mime: a.mime_type,
                    bytes: a.size,
                })
                .collect(),
            sends_at: d.scheduled_at.map(iso_seconds),
            problem: d.last_error,
        })
    }
}

fn row(t: &ThreadSummary, scope: &Scope, mailbox: &str) -> Row {
    let draft = t.draft_id.is_some();
    Row {
        id: t.id.clone(),
        from: if draft { String::new() } else { senders(t) },
        to: if draft {
            t.draft_to.clone().unwrap_or_default()
        } else {
            String::new()
        },
        subject: clip(&t.subject, SUBJECT_CHARS),
        date: iso(t.last_message_at),
        snippet: snippet(&t.snippet),
        flags: flags(t, mailbox),
        labels: t.labels.iter().map(|l| l.name.clone()).collect(),
        messages: (t.message_count > 1).then_some(t.message_count),
        account: scope.row_email(&t.account_id),
    }
}

/// The first sender with address, then names: "Al <al@x.com>, Bo +2".
fn senders(t: &ThreadSummary) -> String {
    let mut out = clip(t.participants.first().map_or("", String::as_str), 120);
    for s in t.senders.iter().skip(1).take(2) {
        out.push_str(", ");
        out.push_str(&clip(&s.full_name, 60));
    }
    if t.senders.len() > 3 {
        out.push_str(&format!(" +{}", t.senders.len() - 3));
    }
    out
}

/// What sets a thread apart, minus what being in `mailbox` already says.
fn flags(t: &ThreadSummary, mailbox: &str) -> Vec<&'static str> {
    let now = Local::now().timestamp_millis();
    [
        ("unread", t.unread),
        ("starred", t.starred),
        ("attachment", t.has_attachments),
        ("draft", t.draft),
        (
            "archive",
            t.archived && !t.trash && !t.spam && t.draft_id.is_none(),
        ),
        ("snoozed", t.snoozed_until.is_some_and(|at| at > now)),
        ("muted", t.muted),
        ("spam", t.spam),
        ("trash", t.trash),
    ]
    .into_iter()
    .filter(|(name, on)| *on && *name != mailbox)
    .map(|(name, _)| name)
    .collect()
}

fn snippet(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().take(60).collect();
    clip(&words.join(" "), SNIPPET_CHARS)
}

fn people(list: &[String]) -> String {
    let mut out = list
        .iter()
        .take(MAX_LISTED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if list.len() > MAX_LISTED {
        out.push_str(&format!(" +{} more", list.len() - MAX_LISTED));
    }
    out
}

fn files(m: &Message, full: bool) -> Vec<File> {
    m.attachments
        .iter()
        .enumerate()
        .filter(|(_, a)| full || !a.inline)
        .map(|(i, a)| File {
            id: Some(format!("{}:{i}", m.id)),
            name: clip(&a.filename, 200),
            mime: a.mime_type.clone(),
            bytes: a.size,
        })
        .collect()
}

#[derive(PartialEq)]
enum Kind {
    Picture,
    /// PDF, or anything that may turn out to be text.
    Text,
    Other,
}

/// How to show a file, as far as its name and type tell without downloading it.
fn kind(a: &Attachment) -> Kind {
    let mime = a.mime_type.to_ascii_lowercase();
    let ext = a
        .filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let ext = ext.as_str();
    if mime == "image/svg+xml" || ext == "svg" {
        Kind::Text
    } else if mime.starts_with("image/")
        || [
            "png", "jpg", "jpeg", "gif", "webp", "heic", "heif", "tif", "tiff", "bmp",
        ]
        .contains(&ext)
    {
        Kind::Picture
    } else if [
        "audio/",
        "video/",
        "font/",
        "application/vnd.openxmlformats",
    ]
    .iter()
    .any(|m| mime.starts_with(m))
        || ["application/zip", "application/msword"].contains(&mime.as_str())
        || ["zip", "docx", "xlsx", "pptx"].contains(&ext)
    {
        Kind::Other
    } else {
        Kind::Text
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> ToolResult<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ToolError("The file could not be read.".into()))
}

fn same_subject(message: &str, thread: &str) -> bool {
    let bare = |s: &str| {
        let mut s = s.trim();
        while let Some((prefix, rest)) = s.split_once(':')
            && ["re", "fw", "fwd"].contains(&prefix.trim().to_ascii_lowercase().as_str())
        {
            s = rest.trim();
        }
        s.to_lowercase()
    };
    bare(message) == bare(thread)
}

fn iso(ms: Timestamp) -> String {
    local(ms, "%Y-%m-%dT%H:%M%:z")
}

fn iso_seconds(ms: Timestamp) -> String {
    local(ms, "%Y-%m-%dT%H:%M:%S%:z")
}

fn local(ms: Timestamp, format: &str) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|d| d.format(format).to_string())
        .unwrap_or_default()
}

fn chars(asked: Option<usize>) -> usize {
    asked.unwrap_or(DEFAULT_CHARS).clamp(MIN_CHARS, MAX_CHARS)
}

fn list<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<&str> = names.take(50).collect();
    if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    }
}

fn bad_cursor() -> ToolError {
    ToolError("That cursor doesn't fit these arguments. Leave cursor out to start over.".into())
}

fn parse_cursor(cursor: &str) -> ToolResult<ThreadCursor> {
    let mut parts = cursor.splitn(3, ':');
    let (Some(at), Some(thread), Some(account)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(bad_cursor());
    };
    Ok(ThreadCursor {
        last_message_at: at.parse().map_err(|_| bad_cursor())?,
        thread_id: thread.to_string(),
        account_id: account.to_string(),
    })
}

/// Ids end up in Gmail URLs.
fn check_id(id: &str) -> ToolResult<()> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    if id.is_empty() || id.len() > 64 || !id.bytes().all(plain) {
        return fail(format!(
            "\"{}\" isn't an id. Use one from search_threads.",
            clip(id, 40)
        ));
    }
    Ok(())
}

fn check_recipient(recipient: &str) -> ToolResult<()> {
    let email = parse_recipient(recipient).email;
    let valid = !recipient.contains(char::is_control)
        && !email.contains([' ', ',', ';', '<', '>'])
        && matches!(email.split_once('@'), Some((name, domain)) if !name.is_empty() && domain.contains('.'));
    if valid {
        return Ok(());
    }
    fail(format!(
        "\"{}\" isn't an address. Give one per item, as \"Name <name@example.com>\" or name@example.com; search_contacts finds addresses.",
        clip(recipient, 80)
    ))
}

fn check_query(query: &str) -> ToolResult<()> {
    let parsed = SearchQuery::parse(query);
    if let Some(m) = &parsed.mailbox
        && !MAILBOXES.contains(&m.as_str())
    {
        return fail(format!(
            "in:{} isn't a mailbox. Use one of {}, or the mailbox argument for a label.",
            clip(m, 40),
            MAILBOXES.join(", ")
        ));
    }
    // What the parser didn't take as an operator it searches for as words.
    for text in parsed.texts() {
        if text.exact || text.field.is_some() {
            continue;
        }
        let word = &text.text;
        let body = word.strip_prefix('-').unwrap_or(word);
        let op = body.split_once(':').map(|(op, _)| op.to_ascii_lowercase());
        let known = ["from", "to", "subject", "label", "in", "before", "after"];
        if op.is_some_and(|op| UNSUPPORTED.contains(&op.as_str()) || known.contains(&op.as_str())) {
            return fail(format!(
                "\"{}\" isn't supported in query. Use words, \"exact phrases\", OR, parentheses and from: to: subject: label: -label: is:unread is:read is:starred has:attachment after:YYYY-MM-DD before:YYYY-MM-DD, each value right after its colon without spaces; in: takes one mailbox, outside OR.",
                clip(word, 60)
            ));
        }
    }
    Ok(())
}
