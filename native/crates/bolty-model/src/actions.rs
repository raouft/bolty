//! Thread actions and how they translate to Gmail label changes, locally and remotely.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::ui::ViewId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub enum ThreadAction {
    Archive,
    MoveToInbox,
    Star,
    Unstar,
    MarkRead,
    MarkUnread,
    Spam,
    NotSpam,
    Trash,
    Restore,
    Mute,
    Unmute,
    AddLabels { label_ids: Vec<String> },
    RemoveLabels { label_ids: Vec<String> },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelChange {
    pub add: Vec<String>,
    pub remove: Vec<String>,
}

impl LabelChange {
    fn new(add: &[&str], remove: &[&str]) -> Self {
        Self {
            add: add.iter().map(|s| s.to_string()).collect(),
            remove: remove.iter().map(|s| s.to_string()).collect(),
        }
    }

    pub fn apply(&self, labels: &mut BTreeSet<String>) {
        for l in &self.remove {
            labels.remove(l);
        }
        for l in &self.add {
            labels.insert(l.clone());
        }
    }
}

/// The remote Gmail call that realizes an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteCall {
    Modify(LabelChange),
    Trash,
    /// Untrash, then put back in the inbox.
    Untrash(LabelChange),
    None,
}

impl ThreadAction {
    /// Optimistic label change applied to the local thread.
    pub fn local_change(&self) -> LabelChange {
        match self {
            Self::Archive | Self::Mute => LabelChange::new(&[], &["INBOX"]),
            Self::MoveToInbox => LabelChange::new(&["INBOX"], &[]),
            Self::Star => LabelChange::new(&["STARRED"], &[]),
            Self::Unstar => LabelChange::new(&[], &["STARRED"]),
            Self::MarkRead => LabelChange::new(&[], &["UNREAD"]),
            Self::MarkUnread => LabelChange::new(&["UNREAD"], &[]),
            Self::Spam => LabelChange::new(&["SPAM"], &["INBOX"]),
            Self::NotSpam => LabelChange::new(&["INBOX"], &["SPAM"]),
            Self::Trash => LabelChange::new(&["TRASH"], &["INBOX"]),
            Self::Restore => LabelChange::new(&["INBOX"], &["TRASH"]),
            Self::Unmute => LabelChange::default(),
            Self::AddLabels { label_ids } => LabelChange {
                add: label_ids.clone(),
                remove: vec![],
            },
            Self::RemoveLabels { label_ids } => LabelChange {
                add: vec![],
                remove: label_ids.clone(),
            },
        }
    }

    pub fn remote_call(&self) -> RemoteCall {
        match self {
            Self::Trash => RemoteCall::Trash,
            Self::Restore => RemoteCall::Untrash(LabelChange::new(&["INBOX"], &[])),
            Self::Unmute => RemoteCall::None,
            other => RemoteCall::Modify(other.local_change()),
        }
    }

    /// Whether the thread stops matching `view` once this action lands (mirrors the store's mailbox clauses).
    pub fn leaves_view(&self, view: ViewId) -> bool {
        use ViewId::*;
        match self {
            Self::Archive | Self::Mute => view == Inbox,
            Self::Trash | Self::Spam => matches!(view, Inbox | Starred | Snoozed | Sent | All),
            Self::Restore => view == Trash,
            Self::NotSpam => view == Spam,
            _ => false,
        }
    }

    /// Mute state change, if any (mute is Bolty-local; Gmail only sees the archive).
    pub fn mute(&self) -> Option<bool> {
        match self {
            Self::Mute => Some(true),
            Self::Unmute => Some(false),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trash_is_local_label_change_but_remote_trash_call() {
        let mut labels: BTreeSet<String> =
            ["INBOX", "UNREAD"].iter().map(|s| s.to_string()).collect();
        ThreadAction::Trash.local_change().apply(&mut labels);
        assert!(labels.contains("TRASH") && !labels.contains("INBOX"));
        assert_eq!(ThreadAction::Trash.remote_call(), RemoteCall::Trash);
        assert_eq!(ThreadAction::Unmute.remote_call(), RemoteCall::None);
    }

    #[test]
    fn trash_leaves_every_view_that_hides_trashed_mail() {
        use ViewId::*;
        for view in [Inbox, Starred, Snoozed, Sent, All] {
            assert!(ThreadAction::Trash.leaves_view(view), "{view:?}");
            assert!(ThreadAction::Spam.leaves_view(view), "{view:?}");
        }
        assert!(!ThreadAction::Trash.leaves_view(Trash));
        assert!(!ThreadAction::Trash.leaves_view(Drafts));
    }
}
