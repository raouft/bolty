//! Snooze presets and follow-up reply detection. Times are passed in so this stays sans-IO;
//! callers convert preset local times to UTC with the platform timezone.

use chrono::{Datelike, Duration, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

use crate::models::{Message, Timestamp};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct SnoozePreset {
    pub id: String,
    pub label: String,
    /// Local wall-clock time, seconds since the Unix epoch as if local were UTC.
    pub wake_at_local: i64,
}

fn at(date: NaiveDateTime, hour: u32) -> NaiveDateTime {
    date.date()
        .and_time(NaiveTime::from_hms_opt(hour, 0, 0).expect("valid hour"))
}

fn preset(id: &str, label: &str, t: NaiveDateTime) -> SnoozePreset {
    SnoozePreset {
        id: id.into(),
        label: label.into(),
        wake_at_local: t.and_utc().timestamp(),
    }
}

/// Superhuman-style presets relative to local `now`. Presets landing too soon are dropped.
pub fn snooze_presets(now: NaiveDateTime) -> Vec<SnoozePreset> {
    let mut out = vec![preset(
        "later-today",
        "Later today",
        now + Duration::hours(3),
    )];

    let evening = at(now, 18);
    if evening > now + Duration::minutes(30) {
        out.push(preset("this-evening", "This evening", evening));
    }

    out.push(preset(
        "tomorrow",
        "Tomorrow",
        at(now + Duration::days(1), 8),
    ));

    let weekday = i64::from(now.weekday().num_days_from_sunday());
    let until_saturday = match (6 - weekday + 7) % 7 {
        0 => 7,
        d => d,
    };
    if until_saturday > 1 {
        out.push(preset(
            "this-weekend",
            "This weekend",
            at(now + Duration::days(until_saturday), 8),
        ));
    }

    let until_monday = match (1 - weekday + 7) % 7 {
        0 => 7,
        d => d,
    };
    out.push(preset(
        "next-week",
        "Next week",
        at(now + Duration::days(until_monday), 8),
    ));
    out.push(preset(
        "in-a-month",
        "In a month",
        at(now + Duration::days(30), 8),
    ));
    out
}

/// True when someone other than the account owner replied after the follow-up was set.
pub fn has_reply_since_follow_up(
    messages: &[Message],
    own_email: &str,
    created_at: Timestamp,
    last_message_id_at_creation: Option<&str>,
) -> bool {
    let own = own_email.trim().to_lowercase();
    messages.iter().any(|m| {
        Some(m.id.as_str()) != last_message_id_at_creation
            && m.received_at > created_at
            && !m.from.to_lowercase().contains(&own)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn ids(now: NaiveDateTime) -> Vec<String> {
        snooze_presets(now).into_iter().map(|p| p.id).collect()
    }

    #[test]
    fn thursday_afternoon_offers_every_preset() {
        let thu = NaiveDate::from_ymd_opt(2026, 10, 8)
            .unwrap()
            .and_hms_opt(14, 0, 0)
            .unwrap();
        assert_eq!(
            ids(thu),
            [
                "later-today",
                "this-evening",
                "tomorrow",
                "this-weekend",
                "next-week",
                "in-a-month"
            ]
        );
    }

    #[test]
    fn friday_late_drops_evening_and_weekend() {
        let fri = NaiveDate::from_ymd_opt(2026, 10, 9)
            .unwrap()
            .and_hms_opt(17, 45, 0)
            .unwrap();
        assert_eq!(
            ids(fri),
            ["later-today", "tomorrow", "next-week", "in-a-month"]
        );
    }
}
