//! Events the core pushes to native UIs. UIs re-query the local store on change events.

use serde::{Deserialize, Serialize};

use crate::models::SyncState;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(tag = "type")]
pub enum CoreEvent {
    AccountsChanged,
    MailboxesChanged,
    ThreadsChanged {
        account_id: String,
        thread_ids: Vec<String>,
    },
    SyncStateChanged {
        state: SyncState,
    },
    DraftsChanged,
    /// Preferences or a signature changed, possibly from another UI.
    SettingsChanged,
    /// The backend session expired; the account must be reconnected.
    AuthExpired {
        account_id: String,
    },
    NewMail {
        account_id: String,
        thread_id: String,
        from: String,
        subject: String,
        snippet: String,
    },
    SnoozeWoke {
        account_id: String,
        thread_id: String,
        subject: String,
    },
    SendFailed {
        account_id: String,
        draft_id: String,
        error: String,
    },
}
