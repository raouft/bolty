//! RFC 5322 message building for sends and drafts.

use std::collections::HashMap;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bolty_model::Draft;
use bolty_model::compose::outgoing_html;
use bolty_model::snippets::parse_recipient;
use mail_builder::MessageBuilder;
use mail_builder::headers::address::Address;
use mail_builder::headers::content_type::ContentType;
use mail_builder::headers::date::Date;
use mail_builder::headers::message_id::MessageId;
use mail_builder::mime::MimePart;

#[derive(Debug, thiserror::Error)]
pub enum MimeError {
    #[error("attachment {0}: {1}")]
    Attachment(String, String),
    #[error("draft has no recipients")]
    NoRecipients,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

fn address(raw: &str) -> Address<'static> {
    let parts = parse_recipient(raw);
    let name = raw
        .contains('<')
        .then(|| parts.full_name.clone())
        .filter(|n| !n.is_empty());
    Address::new_address(name, parts.email)
}

/// Something mail can be sent to: `ann@gmail` is a typo, not an address.
pub fn is_deliverable(raw: &str) -> bool {
    is_address(raw)
        && parse_recipient(raw)
            .email
            .rsplit('@')
            .next()
            .is_some_and(|domain| domain.trim_matches('.').contains('.'))
}

fn is_address(raw: &str) -> bool {
    let email = parse_recipient(raw).email;
    email.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty() && !domain.is_empty() && !domain.contains('@')
    }) && !email.contains(char::is_whitespace)
}

/// Gmail rejects a whole message over one header entry that isn't an address ("abti"), so a draft
/// leaves those out of its Gmail copy; a send keeps them and fails where the user sees it.
fn addresses(list: &[String], drop_invalid: bool) -> Option<Address<'static>> {
    let items: Vec<_> = list
        .iter()
        .filter(|s| !s.trim().is_empty() && (!drop_invalid || is_address(s)))
        .map(|s| address(s))
        .collect();
    (!items.is_empty()).then(|| Address::new_list(items))
}

fn ids(raw: &str) -> Vec<String> {
    raw.split_whitespace()
        .map(|s| s.trim_matches(['<', '>']).to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// A multipart part with its boundary already set: left to it, mail-builder reads the system
/// clock for one, which the browser build doesn't have.
fn multipart<'x>(kind: &'x str, parts: Vec<MimePart<'x>>) -> MimePart<'x> {
    let boundary = uuid::Uuid::new_v4().simple().to_string();
    MimePart::new(
        ContentType::new(kind).attribute("boundary", boundary),
        parts,
    )
}

/// Whether the HTML shows the picture. Escaping in the HTML can't hide a match: only the start of
/// the ID, which is never escaped, is looked for.
fn shows(lower_html: &str, cid: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let end = cid.find(|c| !plain(c)).unwrap_or(cid.len());
    lower_html.contains(&format!("cid:{}", cid[..end].to_ascii_lowercase()))
}

/// What a raw message is for.
#[derive(Debug, Clone, Copy)]
pub enum Purpose<'a> {
    /// Gmail's copy of a draft, which may have no recipients yet.
    Draft,
    /// Going out; `pixel` is the address of the picture that reports views.
    Send { pixel: Option<&'a str> },
}

/// Builds the raw message; returns base64url, as the Gmail API expects. `blobs` holds the bytes
/// for each attachment's `blob_id`. `now_ms` dates it, for the same reason as `multipart`.
pub fn build_raw(
    draft: &Draft,
    from_name: &str,
    from_email: &str,
    message_id_domain: &str,
    blobs: &HashMap<String, Vec<u8>>,
    purpose: Purpose<'_>,
    now_ms: i64,
) -> Result<String, MimeError> {
    let for_send = matches!(purpose, Purpose::Send { .. });
    let to = addresses(&draft.to, !for_send);
    let cc = addresses(&draft.cc, !for_send);
    let bcc = addresses(&draft.bcc, !for_send);
    if for_send && to.is_none() && cc.is_none() && bcc.is_none() {
        return Err(MimeError::NoRecipients);
    }

    // Above the quote, so a reply that trims the quote still leaves it out of the next one.
    let pixel = match purpose {
        Purpose::Send { pixel: Some(url) } => {
            format!("<img src=\"{url}\" width=\"1\" height=\"1\" alt=\"\" style=\"border:0\">")
        }
        _ => String::new(),
    };
    let html = outgoing_html(draft, &pixel);
    let text = match &draft.quoted_text {
        Some(q) => format!("{}\n\n{q}", draft.body_text),
        None => draft.body_text.clone(),
    };

    let mut builder = MessageBuilder::new()
        .from(Address::new_address(
            (!from_name.is_empty()).then(|| from_name.to_string()),
            from_email.to_string(),
        ))
        .subject(draft.subject.clone())
        .message_id(format!("{}@{message_id_domain}", uuid::Uuid::new_v4()))
        .date(Date::new(now_ms / 1000));
    if let Some(to) = to {
        builder = builder.to(to);
    }
    if let Some(cc) = cc {
        builder = builder.cc(cc);
    }
    if let Some(bcc) = bcc {
        builder = builder.bcc(bcc);
    }
    if let Some(irt) = draft
        .in_reply_to
        .as_deref()
        .map(ids)
        .filter(|v| !v.is_empty())
    {
        builder = builder.in_reply_to(MessageId::from(irt));
    }
    if let Some(refs) = draft
        .references
        .as_deref()
        .map(ids)
        .filter(|v| !v.is_empty())
    {
        builder = builder.references(MessageId::from(refs));
    }
    let lower_html = html.to_ascii_lowercase();
    // The shape Gmail itself sends: mixed(related(alternative, pictures in the HTML), files).
    let mut pictures = vec![multipart(
        "multipart/alternative",
        vec![
            MimePart::new("text/plain", text),
            MimePart::new("text/html", html),
        ],
    )];
    let mut files = Vec::new();
    for a in &draft.attachments {
        let cid = a
            .source
            .as_ref()
            .filter(|s| s.inline)
            .and_then(|s| s.content_id.as_deref())
            .map(|c| c.trim_matches(['<', '>']).to_string());
        // Deleted from the text: the reader would find a file the writer thought was gone.
        if for_send && cid.as_deref().is_some_and(|cid| !shows(&lower_html, cid)) {
            continue;
        }
        let bytes = a
            .blob_id
            .as_ref()
            .and_then(|id| blobs.get(id))
            .ok_or_else(|| {
                MimeError::Attachment(a.filename.clone(), "file data is missing".into())
            })?;
        let part = MimePart::new(a.mime_type.clone(), bytes.as_slice());
        match cid {
            Some(cid) => pictures.push(
                part.header(
                    "Content-Disposition",
                    ContentType::new("inline").attribute("filename", a.filename.clone()),
                )
                .cid(cid),
            ),
            None => files.push(part.attachment(a.filename.clone())),
        }
    }
    let wrap = |kind: &'static str, mut parts: Vec<_>| match parts.len() {
        1 => parts.remove(0),
        _ => multipart(kind, parts),
    };
    let mut parts = vec![wrap("multipart/related", pictures)];
    parts.append(&mut files);
    let body = wrap("multipart/mixed", parts);
    Ok(URL_SAFE_NO_PAD.encode(builder.body(body).write_to_vec()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bolty_model::DraftStatus;

    #[test]
    fn builds_threaded_message_with_encoded_subject() {
        let draft = Draft {
            id: "d".into(),
            account_id: "a".into(),
            thread_id: Some("t".into()),
            to: vec!["\"Doe, Jane\" <jane@x.com>".into()],
            cc: vec![],
            bcc: vec![],
            subject: "Re: Café ☕".into(),
            body_html: "<p>Sounds good</p>".into(),
            body_text: "Sounds good".into(),
            quoted_html: Some("<blockquote>old</blockquote>".into()),
            quoted_text: Some("> old".into()),
            in_reply_to: Some("<1@x>".into()),
            references: Some("<0@x> <1@x>".into()),
            attachments: vec![],
            status: DraftStatus::Local,
            last_error: None,
            scheduled_at: None,
            remind_at: None,
            gmail: None,
            created_at: 0,
            updated_at: 0,
        };
        let raw = build_raw(
            &draft,
            "Me",
            "me@x.com",
            "bolty.app",
            &HashMap::new(),
            Purpose::Send { pixel: None },
            0,
        )
        .unwrap();
        let text = String::from_utf8(URL_SAFE_NO_PAD.decode(raw).unwrap()).unwrap();
        assert!(
            text.contains("From: \"Me\" <me@x.com>") || text.contains("From: Me <me@x.com>"),
            "{text}"
        );
        assert!(text.contains("In-Reply-To: <1@x>"));
        assert!(text.contains("References: <0@x> <1@x>"));
        assert!(text.contains("Subject: =?utf-8?"), "{text}");
        assert!(text.contains("jane@x.com"));
        // Dated and split from what the caller passes, never the system clock (absent in the browser).
        assert!(text.contains("Date: Thu, 1 Jan 1970"), "{text}");
        assert!(
            text.contains("multipart/alternative;\r\n boundary=\""),
            "{text}"
        );
    }

    fn draft() -> Draft {
        Draft {
            id: "d".into(),
            account_id: "a".into(),
            thread_id: None,
            to: vec!["abti".into(), "Jane <jane@x.com>".into()],
            cc: vec!["not an@address here".into()],
            bcc: vec![],
            subject: String::new(),
            body_html: "<p>hi</p>".into(),
            body_text: "hi".into(),
            quoted_html: None,
            quoted_text: None,
            in_reply_to: None,
            references: None,
            attachments: vec![],
            status: DraftStatus::Local,
            last_error: None,
            scheduled_at: None,
            remind_at: None,
            gmail: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn draft_copy_leaves_out_what_gmail_would_reject() {
        let draft = draft();
        let build = |purpose| {
            build_raw(&draft, "", "me@x.com", "x.com", &HashMap::new(), purpose, 0).unwrap()
        };
        let decode = |raw: String| String::from_utf8(URL_SAFE_NO_PAD.decode(raw).unwrap()).unwrap();
        let saved = decode(build(Purpose::Draft));
        assert!(saved.contains("jane@x.com"), "{saved}");
        assert!(!saved.contains("abti") && !saved.contains("Cc:"), "{saved}");
        let sent = decode(build(Purpose::Send {
            pixel: Some("https://r.example/o/bolty/t.gif"),
        }));
        assert!(sent.contains("abti"), "{sent}");
        assert!(!saved.contains("t.gif") && sent.contains("t.gif"), "{sent}");
    }

    #[test]
    fn pictures_in_the_quote_travel_with_the_html_and_files_beside_it() {
        let source = |inline: bool| bolty_model::Attachment {
            id: "m:1".into(),
            account_id: "a".into(),
            message_id: "m".into(),
            attachment_id: Some("x".into()),
            filename: "Résumé.png".into(),
            mime_type: "image/png".into(),
            size: 3,
            inline,
            content_id: Some("<logo@x>".into()),
        };
        let attachment = |inline| bolty_model::DraftAttachment {
            filename: "Résumé.png".into(),
            mime_type: "image/png".into(),
            size: 3,
            blob_id: Some("b".into()),
            source: Some(source(inline)),
        };
        let mut draft = draft();
        draft.body_html = "<p>Hi <img src=\"cid:logo%40x\"></p>".into();
        draft.attachments = vec![attachment(false), attachment(true)];
        let blobs = HashMap::from([("b".to_string(), vec![1, 2, 3])]);
        let send = Purpose::Send { pixel: None };
        let raw = build_raw(&draft, "", "me@x.com", "x.com", &blobs, send, 0).unwrap();
        let raw = String::from_utf8(URL_SAFE_NO_PAD.decode(raw).unwrap()).unwrap();
        let at = |s: &str| raw.find(s).unwrap_or_else(|| panic!("no {s}: {raw}"));
        assert!(at("multipart/mixed") < at("multipart/related"));
        assert!(at("multipart/related") < at("multipart/alternative"));
        assert!(at("Content-ID: <logo@x>") < at("Content-Disposition: attachment"));
        assert_eq!(raw.matches("Content-ID").count(), 1, "{raw}");
        assert!(at("Content-Disposition: inline") < at("Content-Disposition: attachment"));

        draft.body_html = "<p>Hi</p>".into();
        let raw = |purpose| {
            let raw = build_raw(&draft, "", "me@x.com", "x.com", &blobs, purpose, 0).unwrap();
            String::from_utf8(URL_SAFE_NO_PAD.decode(raw).unwrap()).unwrap()
        };
        assert!(!raw(send).contains("Content-ID"), "deleted from the text");
        assert!(
            raw(Purpose::Draft).contains("Content-ID"),
            "undo can bring it back"
        );
    }
}
