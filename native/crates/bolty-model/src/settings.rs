//! User preferences stored once in the core and rendered by every UI.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub enum UndoSend {
    #[serde(rename = "5")]
    Five,
    #[default]
    #[serde(rename = "10")]
    Ten,
    #[serde(rename = "20")]
    Twenty,
    #[serde(rename = "30")]
    Thirty,
}

impl UndoSend {
    pub const ALL: &[UndoSend] = &[Self::Five, Self::Ten, Self::Twenty, Self::Thirty];

    pub fn seconds(self) -> u32 {
        match self {
            Self::Five => 5,
            Self::Ten => 10,
            Self::Twenty => 20,
            Self::Thirty => 30,
        }
    }

    pub fn ms(self) -> u32 {
        self.seconds() * 1000
    }
}

fn on() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct Settings {
    #[serde(default)]
    pub theme: Theme,
    #[serde(default = "on")]
    pub sender_avatars: bool,
    #[serde(default = "on")]
    pub autocomplete: bool,
    /// Desktop notifications and the new-mail chime.
    #[serde(default = "on")]
    pub notifications: bool,
    #[serde(default)]
    pub undo_send: UndoSend,
    /// Removes invisible images that report opens from mail being read.
    #[serde(default = "on")]
    pub block_trackers: bool,
    /// Adds one to mail being sent, to show whether it has been opened.
    #[serde(default)]
    pub track_opens: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            sender_avatars: true,
            autocomplete: true,
            notifications: true,
            undo_send: UndoSend::default(),
            block_trackers: true,
            track_opens: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_unknown_fields_fall_back_to_defaults() {
        let s: Settings =
            serde_json::from_str(r#"{"theme":"light","autocomplete":false,"future":1}"#).unwrap();
        assert_eq!(s.theme, Theme::Light);
        assert!(!s.autocomplete);
        assert!(s.sender_avatars && s.notifications && s.block_trackers && !s.track_opens);
        assert_eq!(s.undo_send, UndoSend::Ten);
        assert_eq!(
            serde_json::from_str::<Settings>("{}").unwrap(),
            Settings::default()
        );
    }

    #[test]
    fn undo_send_delays_are_fixed() {
        assert_eq!(
            UndoSend::ALL.iter().map(|u| u.ms()).collect::<Vec<_>>(),
            [5000, 10000, 20000, 30000]
        );
        assert!(serde_json::from_str::<UndoSend>("\"7\"").is_err());
    }
}
