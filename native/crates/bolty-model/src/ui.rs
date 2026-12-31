//! What both UIs show: views, key bindings, help and command palette entries.
//! Each UI renders this and maps `Command`s to its own actions, so the lists cannot drift.

use serde::{Deserialize, Serialize};

use crate::actions::ThreadAction;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "kebab-case")]
pub enum ViewId {
    Inbox,
    Starred,
    Snoozed,
    Sent,
    Drafts,
    All,
    Spam,
    Trash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub enum Command {
    OpenPalette,
    OpenSearch,
    OpenHelp,
    OpenSettings,
    Undo,
    SelectAll,
    InvertSelection,
    /// Opens the cursor thread, or returns to the list from the reader.
    Open,
    Down,
    Up,
    Top,
    Bottom,
    /// List only.
    ExtendDown,
    /// List only.
    ExtendUp,
    ToggleSelect,
    SelectRange,
    SelectSameSender,
    GoTo {
        view: ViewId,
    },
    /// Slot 1 is All accounts, 2 to 9 are the connected accounts in order.
    ShowAccounts {
        slot: u8,
    },
    Archive,
    Snooze,
    /// Opens the label picker for the targeted threads.
    Label,
    Star,
    /// Restores instead when the Trash view is active.
    Trash,
    MarkRead,
    MarkUnread,
    Reply,
    ReplyAll,
    Forward,
    /// Copies the newest message; again while its toast shows, the whole conversation.
    CopyMessage,
    /// Opens the thread in Gmail in the browser.
    OpenInGmail,
    /// Searches the open thread's emails; searches mail when none is open.
    FindInThread,
    Compose,
    ToggleTheme,
    ToggleAvatars,
    ToggleAutocomplete,
    ConnectAccount,
    SignOut,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ViewSpec {
    pub id: ViewId,
    pub label: String,
    /// Mailbox id understood by the store.
    pub mailbox: String,
    pub icon: String,
}

/// `key` is the typed character with Shift applied (`"R"`, `"#"`), or a named key:
/// `Enter`, `ArrowDown`, `ArrowUp`. `shift` only applies to named keys.
/// `command` means ⌘ on macOS and Ctrl elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct KeyBinding {
    pub key: String,
    pub shift: bool,
    pub command: bool,
    pub option: bool,
    /// First key of a two-key sequence, like the `g` of `g i`.
    pub after: Option<String>,
    pub action: Command,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct HelpRow {
    pub label: String,
    /// Alternatives, each a sequence of keycaps (`["⌘", "a"]`).
    pub keys: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct HelpSection {
    pub head: String,
    /// Overlay column, from 0.
    pub column: u32,
    pub rows: Vec<HelpRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "kebab-case")]
pub enum PaletteScope {
    Always,
    /// Shown when a thread is open or under the cursor.
    Thread,
    /// Shown when an account is active.
    Account,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct PaletteEntry {
    pub id: String,
    pub label: String,
    /// Label while the toggled setting is on (dark theme, avatars shown).
    pub label_on: Option<String>,
    /// Empty means the current thread's group, titled with its subject.
    pub group: String,
    pub keywords: String,
    pub keys: Vec<String>,
    pub scope: PaletteScope,
    pub action: Command,
}

/// The views a thread stops matching once `action` lands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ActionLeaves {
    pub action: ThreadAction,
    pub views: Vec<ViewId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct UiSpec {
    pub views: Vec<ViewSpec>,
    pub folders: Vec<ViewId>,
    pub keys: Vec<KeyBinding>,
    pub help: Vec<HelpSection>,
    /// Account rows ("Send from … by default") are added by the UI after these.
    pub palette: Vec<PaletteEntry>,
    pub leaves: Vec<ActionLeaves>,
    /// A thread's page in Gmail: `{email}` is its account, URL-encoded, and `{thread}` its id.
    pub gmail_thread_url: String,
}

const VIEWS: &[(ViewId, &str, &str, &str, Option<&str>)] = &[
    (ViewId::Inbox, "Inbox", "inbox", "inbox", Some("i")),
    (ViewId::Starred, "Starred", "starred", "star", Some("s")),
    (ViewId::Snoozed, "Snoozed", "snoozed", "clock", None),
    (ViewId::Sent, "Sent", "sent", "send", Some("t")),
    (ViewId::Drafts, "Drafts", "drafts", "draft", Some("d")),
    (ViewId::All, "All Mail", "all", "archive", Some("a")),
    (ViewId::Spam, "Spam", "spam", "spam", Some("!")),
    (ViewId::Trash, "Trash", "trash", "trash", Some("#")),
];

impl ViewId {
    pub fn label(self) -> &'static str {
        VIEWS
            .iter()
            .find(|v| v.0 == self)
            .expect("every view is listed")
            .1
    }

    fn go_key(self) -> Option<&'static str> {
        VIEWS.iter().find(|v| v.0 == self).and_then(|v| v.4)
    }
}

fn s(value: &str) -> String {
    value.to_string()
}

fn keys(list: &[&str]) -> Vec<String> {
    list.iter().map(|k| s(k)).collect()
}

fn bind(key: &str, action: Command) -> KeyBinding {
    KeyBinding {
        key: s(key),
        shift: false,
        command: false,
        option: false,
        after: None,
        action,
    }
}

fn key_bindings() -> Vec<KeyBinding> {
    use Command::*;
    let mut out = vec![
        KeyBinding {
            command: true,
            ..bind("k", OpenPalette)
        },
        KeyBinding {
            command: true,
            ..bind("z", Undo)
        },
        KeyBinding {
            command: true,
            ..bind("a", SelectAll)
        },
        KeyBinding {
            option: true,
            ..bind("a", InvertSelection)
        },
        KeyBinding {
            command: true,
            ..bind(",", OpenSettings)
        },
        KeyBinding {
            command: true,
            ..bind("c", CopyMessage)
        },
        KeyBinding {
            command: true,
            ..bind("f", FindInThread)
        },
        bind("Enter", Open),
        bind("ArrowDown", Down),
        bind("ArrowUp", Up),
        bind("j", Down),
        bind("k", Up),
        bind("G", Bottom),
        KeyBinding {
            after: Some(s("g")),
            ..bind("g", Top)
        },
        bind("J", ExtendDown),
        bind("K", ExtendUp),
        bind("x", ToggleSelect),
        bind("X", SelectRange),
        bind("A", SelectSameSender),
        bind("?", OpenHelp),
        bind("/", OpenSearch),
        bind("#", Trash),
        bind("m", MarkRead),
        bind("u", MarkUnread),
        bind("r", Reply),
        bind("R", ReplyAll),
        bind("f", Forward),
        bind("c", Compose),
        bind("l", Label),
        KeyBinding {
            after: Some(s("o")),
            ..bind("g", OpenInGmail)
        },
    ];
    for &(view, ..) in VIEWS {
        if let Some(key) = view.go_key() {
            out.push(KeyBinding {
                after: Some(s("g")),
                ..bind(key, GoTo { view })
            });
        }
    }
    for slot in 1..=9u8 {
        out.push(KeyBinding {
            command: true,
            ..bind(&slot.to_string(), ShowAccounts { slot })
        });
    }
    for (lower, action) in [("e", Archive), ("h", Snooze), ("s", Star)] {
        out.push(bind(lower, action));
        out.push(bind(&lower.to_uppercase(), action));
    }
    out
}

/// Splits "⌘⇧c" or "g g" into keycaps: one per modifier glyph, one per remaining key.
fn caps(chord: &str) -> Vec<String> {
    let mut out = Vec::new();
    for token in chord.split_whitespace() {
        let key = token.trim_start_matches(['⌘', '⇧', '⌥', '⌃']);
        out.extend(token[..token.len() - key.len()].chars().map(String::from));
        if !key.is_empty() {
            out.push(s(key));
        }
    }
    out
}

fn help() -> Vec<HelpSection> {
    let section = |head: &str, column: u32, rows: &[(&str, &[&str])]| HelpSection {
        head: s(head),
        column,
        rows: rows
            .iter()
            .map(|(label, k)| HelpRow {
                label: s(label),
                keys: k.iter().map(|chord| caps(chord)).collect(),
            })
            .collect(),
    };
    vec![
        section(
            "Navigate",
            0,
            &[
                ("Move down / up", &["j", "k"]),
                ("Jump to top / bottom", &["g g", "⇧g"]),
                ("Open thread / reply", &["⏎"]),
                ("Back to list", &["esc"]),
                ("Go to Inbox", &["g i"]),
                ("Go to Sent", &["g t"]),
                ("Go to Drafts", &["g d"]),
                ("Go to All Mail", &["g a"]),
                ("Show all / one account", &["⌘1–9"]),
            ],
        ),
        section(
            "Format",
            0,
            &[
                ("Bold / Italic", &["⌘b", "⌘i"]),
                ("Underline", &["⌘u"]),
                ("Strikethrough", &["⌘⇧x"]),
                ("Link", &["⌘k"]),
                ("Numbered list", &["⌘⇧7"]),
                ("Bulleted list", &["⌘⇧8"]),
                ("Start a list", &["-", "1."]),
                ("Nest / un-nest list item", &["⇥", "⇧⇥"]),
                ("Paste as plain text", &["⌘⇧v"]),
            ],
        ),
        section(
            "Select",
            1,
            &[
                ("Toggle select", &["x"]),
                ("Range select", &["⇧x"]),
                ("Extend selection", &["⇧j", "⇧k"]),
                ("Select same sender", &["⇧a"]),
                ("Select all / invert", &["⌘a", "⌥a"]),
            ],
        ),
        section(
            "Act",
            1,
            &[
                ("Archive", &["e"]),
                ("Snooze", &["h"]),
                ("Star", &["s"]),
                ("Add or remove label", &["l"]),
                ("Trash", &["#"]),
                ("Read / Unread", &["m", "u"]),
                ("Reply / Reply all / Forward", &["r", "⇧r", "f"]),
                ("Compose", &["c"]),
                ("Copy message", &["⌘c"]),
                ("Copy conversation", &["⌘c ⌘c"]),
                ("Paste copy as new draft", &["⌘v"]),
                ("Open in Gmail", &["o g"]),
                ("Find in conversation", &["⌘f"]),
                ("Next / previous match", &["⌘g", "⌘⇧g"]),
            ],
        ),
        section(
            "Write",
            2,
            &[
                ("Accept suggestion", &["⇥"]),
                ("Accept next word", &["⌥→"]),
                ("Add Cc / Bcc", &["⌘⇧c", "⌘⇧b"]),
                ("Send", &["⌘⏎"]),
                ("Close and keep draft", &["esc"]),
                ("Discard draft", &["⌘⇧,"]),
            ],
        ),
        section(
            "Overlays",
            2,
            &[
                ("Command palette", &["⌘k"]),
                ("Search", &["/"]),
                ("Shortcut help", &["?"]),
                ("Settings", &["⌘,"]),
                ("Undo", &["⌘z"]),
            ],
        ),
    ]
}

fn entry(
    id: &str,
    label: &str,
    group: &str,
    k: &[&str],
    scope: PaletteScope,
    action: Command,
) -> PaletteEntry {
    PaletteEntry {
        id: s(id),
        label: s(label),
        label_on: None,
        group: s(group),
        keywords: String::new(),
        keys: keys(k),
        scope,
        action,
    }
}

fn palette() -> Vec<PaletteEntry> {
    use Command::*;
    use PaletteScope::*;
    let mut out = vec![
        entry("reply", "Reply", "", &["R"], Thread, Reply),
        entry("archive", "Archive", "", &["E"], Thread, Archive),
        PaletteEntry {
            keywords: s("clipboard"),
            ..entry("copy", "Copy message", "", &["⌘", "C"], Thread, CopyMessage)
        },
        PaletteEntry {
            keywords: s("tag folder"),
            ..entry("label", "Add or remove label…", "", &["L"], Thread, Label)
        },
        // Each UI shows only the one that applies, like the bulk bar.
        PaletteEntry {
            keywords: s("seen"),
            ..entry("read", "Mark as read", "", &["M"], Thread, MarkRead)
        },
        PaletteEntry {
            keywords: s("new"),
            ..entry("unread", "Mark as unread", "", &["U"], Thread, MarkUnread)
        },
        PaletteEntry {
            keywords: s("browser web google"),
            ..entry(
                "open-in-gmail",
                "Open in Gmail",
                "",
                &["O", "G"],
                Thread,
                OpenInGmail,
            )
        },
        // Each UI shows it only while the thread is open.
        PaletteEntry {
            keywords: s("search text"),
            ..entry(
                "find-in-thread",
                "Find in conversation…",
                "",
                &["⌘", "F"],
                Thread,
                FindInThread,
            )
        },
    ];
    out.push(PaletteEntry {
        keywords: s("write mail"),
        ..entry("compose", "New email", "Compose", &["C"], Always, Compose)
    });
    out.push(PaletteEntry {
        keywords: s("find mail"),
        ..entry("search", "Search", "", &["/"], Always, OpenSearch)
    });
    for view in [
        ViewId::Inbox,
        ViewId::Starred,
        ViewId::Snoozed,
        ViewId::Sent,
        ViewId::Drafts,
        ViewId::All,
        ViewId::Spam,
        ViewId::Trash,
    ] {
        let go: Vec<&str> = view.go_key().map(|k| vec!["G", k]).unwrap_or_default();
        let id = view.as_str();
        out.push(PaletteEntry {
            keywords: s(id),
            ..entry(
                &format!("view:{id}"),
                &format!("Go to {}", view.label()),
                "Navigate",
                &go,
                Always,
                GoTo { view },
            )
        });
    }
    out.extend([
        entry("snooze", "Snooze…", "Actions", &["H"], Always, Snooze),
        PaletteEntry {
            keywords: s("preferences signature snippets accounts theme undo notifications"),
            ..entry(
                "settings",
                "Settings",
                "Actions",
                &["⌘", ","],
                Always,
                OpenSettings,
            )
        },
        PaletteEntry {
            label_on: Some(s("Switch to light theme")),
            keywords: s("theme dark light"),
            ..entry(
                "theme",
                "Switch to dark theme",
                "Actions",
                &[],
                Always,
                ToggleTheme,
            )
        },
        PaletteEntry {
            label_on: Some(s("Hide sender avatars")),
            keywords: s("avatar picture photo"),
            ..entry(
                "avatars",
                "Show sender avatars",
                "Actions",
                &[],
                Always,
                ToggleAvatars,
            )
        },
        PaletteEntry {
            label_on: Some(s("Turn off autocomplete")),
            keywords: s("autocomplete suggestions complete writing"),
            ..entry(
                "autocomplete",
                "Turn on autocomplete",
                "Actions",
                &[],
                Always,
                ToggleAutocomplete,
            )
        },
        entry(
            "undo",
            "Undo last action",
            "Actions",
            &["⌘", "Z"],
            Always,
            Undo,
        ),
        entry(
            "help",
            "Keyboard shortcuts",
            "Actions",
            &["?"],
            Always,
            OpenHelp,
        ),
        entry(
            "connect",
            "Connect another account",
            "Accounts",
            &[],
            Always,
            ConnectAccount,
        ),
        entry(
            "logout",
            "Sign out of this account",
            "Accounts",
            &[],
            Account,
            SignOut,
        ),
    ]);
    out
}

impl ViewId {
    pub fn as_str(self) -> &'static str {
        match self {
            ViewId::Inbox => "inbox",
            ViewId::Starred => "starred",
            ViewId::Snoozed => "snoozed",
            ViewId::Sent => "sent",
            ViewId::Drafts => "drafts",
            ViewId::All => "all",
            ViewId::Spam => "spam",
            ViewId::Trash => "trash",
        }
    }
}

fn leaves() -> Vec<ActionLeaves> {
    use ThreadAction::*;
    [Archive, Mute, Trash, Spam, Restore, NotSpam]
        .into_iter()
        .map(|action| ActionLeaves {
            views: VIEWS
                .iter()
                .map(|v| v.0)
                .filter(|&view| action.leaves_view(view))
                .collect(),
            action,
        })
        .collect()
}

pub fn ui_spec() -> UiSpec {
    UiSpec {
        views: VIEWS
            .iter()
            .map(|&(id, label, mailbox, icon, _)| ViewSpec {
                id,
                label: s(label),
                mailbox: s(mailbox),
                icon: s(icon),
            })
            .collect(),
        folders: vec![
            ViewId::Inbox,
            ViewId::Starred,
            ViewId::Snoozed,
            ViewId::Sent,
            ViewId::Drafts,
            ViewId::All,
            ViewId::Spam,
            ViewId::Trash,
        ],
        keys: key_bindings(),
        help: help(),
        palette: palette(),
        leaves: leaves(),
        gmail_thread_url: s("https://mail.google.com/mail/?authuser={email}#all/{thread}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bindings_are_unambiguous() {
        let keys = key_bindings();
        for (i, a) in keys.iter().enumerate() {
            for b in &keys[i + 1..] {
                let same = a.key == b.key
                    && a.shift == b.shift
                    && a.command == b.command
                    && a.option == b.option
                    && a.after == b.after;
                assert!(!same, "{} bound twice", a.key);
            }
        }
    }

    #[test]
    fn g_then_s_opens_starred_while_s_alone_stars() {
        let keys = key_bindings();
        let find = |after: Option<&str>| {
            keys.iter()
                .find(|k| {
                    k.key == "s"
                        && !k.shift
                        && !k.command
                        && !k.option
                        && k.after.as_deref() == after
                })
                .map(|k| k.action)
        };
        assert_eq!(
            find(Some("g")),
            Some(Command::GoTo {
                view: ViewId::Starred
            })
        );
        assert_eq!(find(None), Some(Command::Star));
    }

    #[test]
    fn help_chords_split_into_keycaps() {
        assert_eq!(caps("⌘⇧c"), ["⌘", "⇧", "c"]);
        assert_eq!(caps("g g"), ["g", "g"]);
        assert_eq!(caps("⌘1–9"), ["⌘", "1–9"]);
        assert_eq!(caps("esc"), ["esc"]);
    }

    #[test]
    fn command_digits_pick_account_slots() {
        let keys = key_bindings();
        for slot in 1..=9u8 {
            let bound = keys
                .iter()
                .find(|k| k.command && k.after.is_none() && k.key == slot.to_string());
            assert_eq!(
                bound.map(|k| k.action),
                Some(Command::ShowAccounts { slot })
            );
        }
    }

    #[test]
    fn view_ids_serialize_like_palette_ids() {
        for &(view, ..) in VIEWS {
            assert_eq!(
                serde_json::to_value(view).unwrap(),
                serde_json::Value::String(view.as_str().into())
            );
        }
    }
}
