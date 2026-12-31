use serde::{Deserialize, Serialize};

use crate::snippets::RecipientParts;

/// Unix epoch milliseconds (UTC).
pub type Timestamp = i64;

macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $s:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
        #[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
        pub enum $name { $(#[serde(rename = $s)] $variant),+ }

        impl $name {
            pub const ALL: &[$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $($name::$variant => $s),+ }
            }

            pub fn parse(s: &str) -> Option<Self> {
                match s { $($s => Some($name::$variant),)+ _ => None }
            }
        }
    };
}

string_enum!(SystemMailbox {
    Inbox => "inbox",
    Starred => "starred",
    Sent => "sent",
    Drafts => "drafts",
    Archive => "archive",
    Spam => "spam",
    Trash => "trash",
    All => "all",
});

string_enum!(BootstrapPhase {
    Connecting => "connecting",
    SyncingLabels => "syncing-labels",
    LoadingInbox => "loading-inbox",
    OpeningWorkspace => "opening-workspace",
    Backfilling => "backfilling",
});

string_enum!(SnoozeKind { Snooze => "snooze", FollowUp => "follow-up" });

string_enum!(DraftStatus {
    Local => "local",
    Queued => "queued",
    Synced => "synced",
    Sending => "sending",
    Scheduled => "scheduled",
    Sent => "sent",
    Error => "error",
});

string_enum!(SyncStatus { Idle => "idle", Syncing => "syncing", Queued => "queued", Error => "error" });

string_enum!(RenderMode { Html => "html", Readable => "readable", Plain => "plain" });

pub const LABEL_MAILBOX_PREFIX: &str = "label:";

pub fn label_mailbox_id(name: &str) -> String {
    format!("{LABEL_MAILBOX_PREFIX}{name}")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct Account {
    pub id: String,
    pub email: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub scopes: Vec<String>,
    pub last_active_at: Timestamp,
    pub connected_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct AccountSummary {
    pub id: String,
    pub email: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub unread_count: u32,
    pub last_active_at: Timestamp,
    /// Google sign-in was lost; the account no longer syncs until the user signs in again.
    pub needs_sign_in: bool,
}

/// Thread ids are only unique per account, so cross-account lists key rows by both.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ThreadRef {
    pub account_id: String,
    pub thread_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ThreadSummary {
    pub id: String,
    pub account_id: String,
    pub subject: String,
    pub snippet: String,
    pub participants: Vec<String>,
    /// `participants[0]`, parsed.
    pub sender: RecipientParts,
    /// Distinct senders by address, first message first: the row's stacked avatars.
    pub senders: Vec<RecipientParts>,
    pub unread: bool,
    pub starred: bool,
    pub archived: bool,
    pub last_message_at: Timestamp,
    pub has_attachments: bool,
    pub label_ids: Vec<String>,
    /// The user's own labels on it, in Gmail's order, for the row's chips.
    pub labels: Vec<ThreadLabel>,
    pub sent: bool,
    /// A draft in Gmail or an unsent reply here.
    pub draft: bool,
    /// Who the unsent reply here goes to, for "Draft to …".
    pub draft_to: Option<String>,
    pub spam: bool,
    pub trash: bool,
    pub muted: bool,
    pub snoozed_until: Option<Timestamp>,
    pub snooze_kind: Option<SnoozeKind>,
    pub message_count: u32,
    /// Set when the row is a draft of new mail rather than a thread; opening it opens the draft.
    pub draft_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct Attachment {
    pub id: String,
    pub account_id: String,
    pub message_id: String,
    pub filename: String,
    pub mime_type: String,
    pub size: u64,
    /// Gmail attachment id; None for locally attached files not yet uploaded.
    pub attachment_id: Option<String>,
    pub content_id: Option<String>,
    pub inline: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct Message {
    pub id: String,
    pub thread_id: String,
    pub account_id: String,
    pub from: String,
    pub from_parts: RecipientParts,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub reply_to: Vec<String>,
    pub subject: String,
    pub snippet: String,
    pub body_html: String,
    pub body_text: String,
    /// False when the sender sent plain text only (body_html is generated); render in-theme.
    pub has_html: bool,
    pub received_at: Timestamp,
    pub unread: bool,
    pub label_ids: Vec<String>,
    pub attachments: Vec<Attachment>,
    pub message_id_header: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ThreadDetail {
    pub thread: ThreadSummary,
    pub messages: Vec<Message>,
    /// Messages the reader shows expanded; the rest collapse to one-line rows.
    pub open_message_ids: Vec<String>,
    /// Trashed messages in a thread that's otherwise live; the reader shows a notice instead.
    pub trashed_message_ids: Vec<String>,
    /// "Me to Alex & Eric" per message, in `messages` order.
    pub header_lines: Vec<String>,
    /// Views of the messages sent with view tracking, whether or not there are any yet.
    #[serde(default)]
    pub views: Vec<MessageViews>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct MessageViews {
    pub message_id: String,
    pub count: u32,
    pub first_at: Option<Timestamp>,
    pub last_at: Option<Timestamp>,
    /// Every view, newest first.
    #[serde(default)]
    pub times: Vec<Timestamp>,
}

/// "Me to Alex & Eric": the sender (full name), then first names of To and Cc.
fn header_line(message: &Message, me: &str) -> String {
    use crate::snippets::parse_recipient;
    let is_me = |email: &str| !me.is_empty() && email.eq_ignore_ascii_case(me);
    let from = &message.from_parts;
    let sender = if is_me(&from.email) {
        "Me".to_string()
    } else if from.full_name.is_empty() {
        from.email.clone()
    } else {
        from.full_name.clone()
    };
    let mut names: Vec<String> = Vec::new();
    for raw in message.to.iter().chain(&message.cc) {
        let parts = parse_recipient(raw);
        let name = if is_me(&parts.email) {
            "me".to_string()
        } else if !parts.first_name.is_empty() {
            parts.first_name
        } else {
            parts
                .email
                .split('@')
                .next()
                .unwrap_or_default()
                .to_string()
        };
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    let recipients = match names.len() {
        0 => return sender,
        1 => names.remove(0),
        n if n <= 3 => format!("{} & {}", names[..n - 1].join(", "), names[n - 1]),
        n => format!("{} & {} others", names[..2].join(", "), n - 2),
    };
    format!("{sender} to {recipients}")
}

impl ThreadDetail {
    /// Opens unread messages and the newest one, like Gmail and Superhuman. Trashed messages
    /// only count when the whole thread is trashed.
    /// `me` is the account's address, shown as "Me".
    pub fn new(thread: ThreadSummary, messages: Vec<Message>, me: &str) -> Self {
        // A draft opens in the composer under the thread, not as a message in it.
        let messages: Vec<Message> = messages
            .into_iter()
            .filter(|m| !m.label_ids.iter().any(|l| l == "DRAFT"))
            .collect();
        let trashed = |m: &Message| m.label_ids.iter().any(|l| l == "TRASH");
        let all_trashed = messages.iter().all(trashed);
        let trashed_message_ids: Vec<String> = if all_trashed {
            Vec::new()
        } else {
            messages
                .iter()
                .filter(|m| trashed(m))
                .map(|m| m.id.clone())
                .collect()
        };
        let live: Vec<&Message> = messages
            .iter()
            .filter(|m| !trashed_message_ids.contains(&m.id))
            .collect();
        let newest = live.last().map(|m| m.id.as_str());
        let open_message_ids = live
            .iter()
            .filter(|m| m.unread || Some(m.id.as_str()) == newest)
            .map(|m| m.id.clone())
            .collect();
        let header_lines = messages.iter().map(|m| header_line(m, me)).collect();
        Self {
            thread,
            messages,
            open_message_ids,
            trashed_message_ids,
            header_lines,
            views: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct Label {
    pub id: String,
    pub account_id: String,
    pub name: String,
    pub system: bool,
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ThreadLabel {
    pub name: String,
    /// Its chip colour (`LABEL_COLORS`), different for each of the account's labels.
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct LabelRef {
    pub account_id: String,
    pub label_id: String,
}

/// A mailbox spanning every connected account; user labels merge by name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct Mailbox {
    pub id: String,
    pub name: String,
    pub system: Option<SystemMailbox>,
    pub label_refs: Vec<LabelRef>,
    pub unread_count: u32,
    pub total_count: u32,
}

/// Keyset position in a newest-first thread list spanning accounts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ThreadCursor {
    pub last_message_at: Timestamp,
    pub account_id: String,
    pub thread_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ThreadFilter {
    pub unread: Option<bool>,
    pub starred: Option<bool>,
    pub has_attachments: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ThreadPage {
    pub threads: Vec<ThreadSummary>,
    pub next_cursor: Option<ThreadCursor>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct Draft {
    pub id: String,
    pub account_id: String,
    pub thread_id: Option<String>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    pub body_html: String,
    pub body_text: String,
    /// Quoted original for replies/forwards, kept apart from what the user types.
    pub quoted_html: Option<String>,
    pub quoted_text: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub attachments: Vec<DraftAttachment>,
    pub status: DraftStatus,
    pub last_error: Option<String>,
    pub scheduled_at: Option<Timestamp>,
    /// Brings the sent thread back to the inbox if nobody has replied by then.
    #[serde(default)]
    pub remind_at: Option<Timestamp>,
    /// Its copy in Gmail's Drafts, so other clients see it. Owned by the core; saves keep it.
    #[serde(default)]
    pub gmail: Option<GmailDraftRef>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct GmailDraftRef {
    pub draft_id: String,
    /// Changes on every update in Gmail, so a different one means it was edited elsewhere.
    pub message_id: String,
    /// The `updated_at` Gmail has; anything newer still needs pushing.
    pub version: Timestamp,
    /// A send Gmail may have accepted without the answer reaching us.
    #[serde(default)]
    pub attempt: Option<SendAttempt>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct SendAttempt {
    /// The draft's `updated_at` when it was sent.
    pub version: Timestamp,
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct DraftAttachment {
    pub filename: String,
    pub mime_type: String,
    #[serde(default)]
    pub size: u64,
    /// Bytes stored by the engine (`add_attachment`); forwarded files are copied in at send time.
    pub blob_id: Option<String>,
    /// Source attachment when forwarding.
    pub source: Option<Attachment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct BootstrapProgress {
    pub phase: BootstrapPhase,
    pub completed: u32,
    pub total: u32,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct SyncState {
    pub account_id: String,
    pub status: SyncStatus,
    pub last_synced_at: Option<Timestamp>,
    pub pending_operations: u32,
    pub last_error: Option<String>,
    pub live: bool,
    pub bootstrap: Option<BootstrapProgress>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct Snooze {
    pub id: String,
    pub account_id: String,
    pub thread_id: String,
    pub kind: SnoozeKind,
    pub wake_at: Timestamp,
    pub created_at: Timestamp,
    pub note: Option<String>,
    /// Newest message id when a follow-up was created, to detect replies.
    pub last_message_id_at_creation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct Snippet {
    pub id: String,
    pub account_id: String,
    pub name: String,
    pub body: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A search suggestion drawn from stored senders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct Contact {
    pub name: String,
    pub email: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ContactContext {
    pub email: String,
    pub name: Option<String>,
    pub message_count: u32,
    pub first_message_at: Option<Timestamp>,
    pub last_message_at: Option<Timestamp>,
    pub recent_threads: Vec<ThreadSummary>,
}
