//! Snippet templates: `{{firstName}}`, `{{fullName}}`, `{{email}}`, `{{subject}}`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct RecipientParts {
    pub full_name: String,
    pub first_name: String,
    pub email: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct SnippetVariables {
    pub first_name: String,
    pub full_name: String,
    pub email: String,
    pub subject: String,
}

/// Splits a `Name <addr@x.com>` recipient, deriving a name from the local part when absent.
pub fn parse_recipient(recipient: &str) -> RecipientParts {
    let trimmed = recipient.trim();
    let (name, email) = match (trimmed.find('<'), trimmed.ends_with('>')) {
        (Some(open), true) => (
            trimmed[..open].trim().trim_matches('"').trim().to_string(),
            trimmed[open + 1..trimmed.len() - 1].trim().to_string(),
        ),
        _ => (String::new(), trimmed.to_string()),
    };
    let full_name = if name.is_empty() {
        email
            .split('@')
            .next()
            .unwrap_or_default()
            .split(['.', '_', '-'])
            .filter(|p| !p.is_empty())
            .map(capitalize)
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        name
    };
    let first_name = full_name
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string();
    RecipientParts {
        full_name,
        first_name,
        email,
    }
}

/// Each sender address in `participants` once, in order of first appearance.
/// Notification, bounce and list addresses nobody writes to.
pub fn is_automated(email: &str) -> bool {
    const WORDS: &[&str] = &[
        "noreply",
        "donotreply",
        "notify",
        "notification",
        "notifications",
        "alert",
        "alerts",
        "mailer",
        "daemon",
        "postmaster",
        "bounce",
        "bounces",
        "newsletter",
        "digest",
        "automated",
    ];
    let local = email.split('@').next().unwrap_or_default();
    let squashed = local.replace(['-', '_'], "");
    // VERP bounce addresses encode the recipient ("…=gmail.com") or a long token.
    local.contains('=')
        || local.len() > 40
        || WORDS.contains(&squashed.as_str())
        || local
            .split(['.', '-', '_', '+'])
            .any(|part| WORDS.contains(&part))
}

pub fn distinct_senders(participants: &[String]) -> Vec<RecipientParts> {
    let mut senders: Vec<RecipientParts> = Vec::new();
    for raw in participants {
        let parts = parse_recipient(raw);
        if !senders
            .iter()
            .any(|s| s.email.eq_ignore_ascii_case(&parts.email))
        {
            senders.push(parts);
        }
    }
    senders
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub fn render_snippet(body: &str, vars: &SnippetVariables) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = after[..end].trim();
        let value = match name.to_ascii_lowercase().as_str() {
            "firstname" => Some(&vars.first_name),
            "fullname" => Some(&vars.full_name),
            "email" => Some(&vars.email),
            "subject" => Some(&vars.subject),
            _ => None,
        };
        match value {
            Some(v) if name.chars().all(|c| c.is_ascii_alphabetic()) => out.push_str(v),
            _ => out.push_str(&rest[start..start + 2 + end + 2]),
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_named_and_bare_recipients() {
        let p = parse_recipient("\"Ada Lovelace\" <ada@x.com>");
        assert_eq!(
            (
                p.full_name.as_str(),
                p.first_name.as_str(),
                p.email.as_str()
            ),
            ("Ada Lovelace", "Ada", "ada@x.com")
        );
        let p = parse_recipient("grace.hopper@navy.mil");
        assert_eq!(p.full_name, "Grace Hopper");
    }

    #[test]
    fn distinct_senders_dedupes_by_address() {
        let senders = distinct_senders(&[
            "Ada <ada@x.com>".into(),
            "Grace <grace@x.com>".into(),
            "Ada Lovelace <ADA@x.com>".into(),
        ]);
        let emails: Vec<_> = senders.iter().map(|s| s.email.as_str()).collect();
        assert_eq!(emails, ["ada@x.com", "grace@x.com"]);
    }

    #[test]
    fn renders_known_variables_and_keeps_unknown() {
        let vars = SnippetVariables {
            first_name: "Ada".into(),
            subject: "Hi".into(),
            ..Default::default()
        };
        assert_eq!(
            render_snippet("Hey {{ firstName }}, re {{subject}} {{other}}", &vars),
            "Hey Ada, re Hi {{other}}"
        );
    }
}
