//! Tool arguments. `tools.rs` describes them to clients; a test keeps the two in step.

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListAccounts {}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    Relevance,
    Newest,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchThreads {
    pub query: Option<String>,
    pub sort: Option<Sort>,
    pub mailbox: Option<String>,
    pub account: Option<String>,
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadThread {
    pub id: String,
    pub account: Option<String>,
    #[serde(default)]
    pub full: bool,
    pub max_chars: Option<usize>,
    pub cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadAttachment {
    pub thread_id: String,
    pub attachment_id: String,
    pub account: Option<String>,
    #[serde(default)]
    pub offset: usize,
    pub max_chars: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveAttachment {
    pub thread_id: String,
    pub attachment_id: String,
    pub account: Option<String>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Archive,
    Inbox,
    Read,
    Unread,
    Star,
    Unstar,
    Trash,
    Untrash,
    Spam,
    NotSpam,
    Mute,
    Unmute,
    AddLabels,
    RemoveLabels,
    Snooze,
    Unsnooze,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrganizeThreads {
    pub thread_ids: Vec<String>,
    pub action: Action,
    pub account: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub create_labels: bool,
    pub until: Option<String>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DraftKind {
    New,
    Reply,
    ReplyAll,
    Forward,
}

#[derive(Deserialize, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BodyFormat {
    #[default]
    Markdown,
    Html,
    Text,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveDraft {
    pub draft_id: Option<String>,
    pub kind: Option<DraftKind>,
    pub thread_id: Option<String>,
    pub account: Option<String>,
    pub to: Option<Vec<String>>,
    pub cc: Option<Vec<String>>,
    pub bcc: Option<Vec<String>>,
    pub subject: Option<String>,
    pub body: Option<String>,
    pub format: Option<BodyFormat>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftId {
    pub draft_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchContacts {
    pub query: String,
    pub limit: Option<u32>,
}
