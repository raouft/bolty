//! Reply / reply-all / forward drafting. Pure: callers pass the formatted quote date.

use serde::{Deserialize, Serialize};

use crate::email_render::quotable_html;
use crate::gmail::{
    BLOB_ATTACHMENT_PREFIX, NO_SUBJECT, cid_references, clean_snippet, normalize_cid,
    split_recipients, text_to_html,
};
use crate::models::{
    Attachment, Draft, DraftAttachment, DraftStatus, GmailDraftRef, Message, ThreadSummary,
};
use crate::snippets::{RecipientParts, parse_recipient};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub enum ComposeMode {
    New,
    Reply,
    ReplyAll,
    Forward,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplyDraft {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    /// Quoted original, appended below what the user types.
    pub quoted_html: String,
    pub quoted_text: String,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
}

fn has_prefix(subject: &str, prefixes: &[&str]) -> bool {
    let lower = subject.trim_start().to_lowercase();
    prefixes.iter().any(|p| lower.starts_with(p))
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The composer's HTML for plain text: one `<div>` per line.
pub fn composer_html(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    escape(text)
        .replace("  ", " &nbsp;")
        .split('\n')
        .map(|line| match line {
            "" => "<div><br></div>".to_string(),
            line => format!("<div>{line}</div>"),
        })
        .collect()
}

/// Adds the signature below the draft's text, set off by a `--` line. Blank signatures add nothing.
pub fn append_signature(draft: &mut Draft, signature: &str) {
    let signature = signature.trim();
    if signature.is_empty() {
        return;
    }
    let sep = format!("\n\n--\n{signature}");
    draft.body_text = format!("{}{sep}", draft.body_text);
    // The text may be formatted; its own last line stands for the first line break.
    draft.body_html = match draft.body_html.as_str() {
        "" => composer_html(&draft.body_text),
        html => format!("{html}{}", composer_html(&sep[1..])),
    };
}

pub fn build_reply(
    source: &Message,
    mode: ComposeMode,
    own_email: &str,
    quote_date: &str,
) -> ReplyDraft {
    let own = own_email.trim().to_lowercase();
    let is_own = |addr: &str| parse_recipient(addr).email.to_lowercase() == own;
    let mut seen = std::collections::HashSet::new();
    let mut dedupe = |list: Vec<String>| -> Vec<String> {
        list.into_iter()
            .filter(|a| {
                !a.is_empty() && !is_own(a) && seen.insert(parse_recipient(a).email.to_lowercase())
            })
            .collect()
    };

    // Replying to your own sent message goes back to its recipients.
    let primary = if is_own(&source.from) {
        source.to.clone()
    } else if !source.reply_to.is_empty() {
        source.reply_to.clone()
    } else {
        vec![source.from.clone()]
    };
    let (mut to, cc) = match mode {
        ComposeMode::New | ComposeMode::Forward => (vec![], vec![]),
        ComposeMode::Reply => (dedupe(primary), vec![]),
        ComposeMode::ReplyAll => {
            let to = dedupe(
                primary
                    .into_iter()
                    .chain(source.to.iter().cloned())
                    .collect(),
            );
            (to, dedupe(source.cc.clone()))
        }
    };

    // A note to yourself, or a Reply-To naming you: there's still someone to answer.
    if matches!(mode, ComposeMode::Reply | ComposeMode::ReplyAll)
        && to.is_empty()
        && cc.is_empty()
        && !source.from.is_empty()
    {
        to.push(source.from.clone());
    }

    let original_subject = match source.subject.as_str() {
        NO_SUBJECT => "",
        subject => subject,
    };
    let subject = match mode {
        ComposeMode::Forward if !has_prefix(original_subject, &["fwd:", "fw:"]) => {
            format!("Fwd: {original_subject}")
        }
        ComposeMode::Reply | ComposeMode::ReplyAll if !has_prefix(original_subject, &["re:"]) => {
            format!("Re: {original_subject}")
        }
        _ => original_subject.to_string(),
    }
    .trim_end()
    .to_string();

    let original_html = if source.body_html.is_empty() {
        text_to_html(&source.body_text)
    } else {
        quotable_html(&source.body_html)
    };
    let (quoted_html, quoted_text) = if mode == ComposeMode::Forward {
        let mut header = format!(
            "---------- Forwarded message ---------\nFrom: {}\nDate: {}\nSubject: {}\nTo: {}",
            source.from,
            quote_date,
            original_subject,
            source.to.join(", ")
        );
        if !source.cc.is_empty() {
            header.push_str(&format!("\nCc: {}", source.cc.join(", ")));
        }
        (
            format!(
                "<div>{}</div><br>{}",
                escape(&header).replace('\n', "<br>"),
                original_html
            ),
            format!("{header}\n\n{}", source.body_text),
        )
    } else {
        let attribution = format!("On {quote_date}, {} wrote:", source.from);
        (
            format!(
                "<div>{}</div><blockquote style=\"margin:0 0 0 .8ex;border-left:1px solid #ccc;padding-left:1ex\">{original_html}</blockquote>",
                escape(&attribution)
            ),
            format!(
                "{attribution}\n{}",
                source
                    .body_text
                    .lines()
                    .map(|l| format!("> {l}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
        )
    };

    let (in_reply_to, references) = if mode == ComposeMode::Forward || mode == ComposeMode::New {
        (None, None)
    } else {
        let id = source.message_id_header.clone();
        let refs = match (&source.references, &id) {
            (Some(r), Some(id)) => Some(format!("{r} {id}")),
            (None, Some(id)) => Some(id.clone()),
            (r, None) => r.clone(),
        };
        (id, refs)
    };

    ReplyDraft {
        to,
        cc,
        subject,
        quoted_html,
        quoted_text,
        in_reply_to,
        references,
    }
}

/// The source's files a reply or forward takes along: every one when forwarding, and with
/// either the pictures its quote shows.
pub fn quoted_attachments(
    source: &Message,
    mode: ComposeMode,
    quoted_html: &str,
) -> Vec<DraftAttachment> {
    let shown = cid_references(quoted_html);
    source
        .attachments
        .iter()
        .filter_map(|a| {
            let inline = a
                .content_id
                .as_deref()
                .is_some_and(|cid| shown.contains(&normalize_cid(cid)));
            (inline || mode == ComposeMode::Forward).then(|| DraftAttachment {
                filename: a.filename.clone(),
                mime_type: a.mime_type.clone(),
                size: a.size,
                blob_id: None,
                source: Some(crate::models::Attachment {
                    inline,
                    ..a.clone()
                }),
            })
        })
        .collect()
}

/// Mail copied to the clipboard, and what pasting it as a new draft starts from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct CopiedMail {
    pub text: String,
    pub html: String,
    pub subject: String,
    /// The new draft's body: the message's own text, or the whole copy for a conversation.
    pub draft_text: String,
}

/// Each message under its headers, then its subject and body, oldest first. `dates` pairs with `messages`.
pub fn copy_messages(messages: &[&Message], dates: &[String]) -> CopiedMail {
    let mut texts = Vec::new();
    let mut htmls = Vec::new();
    for (message, date) in messages.iter().zip(dates) {
        let mut lines = vec![format!("From: {}", message.from)];
        for (name, list) in [
            ("Reply-To", &message.reply_to),
            ("To", &message.to),
            ("Cc", &message.cc),
        ] {
            if !list.is_empty() {
                lines.push(format!("{name}: {}", list.join(", ")));
            }
        }
        lines.push(format!("Date: {date}"));
        let header = format!("{}\n\nSubject: {}", lines.join("\n"), message.subject);
        let body_html = if message.body_html.is_empty() {
            text_to_html(&message.body_text)
        } else {
            quotable_html(&message.body_html)
        };
        texts.push(format!("{header}\n\n{}", message.body_text.trim_end()));
        htmls.push(format!(
            "<div>{}</div><br>{body_html}",
            escape(&header).replace('\n', "<br>")
        ));
    }
    let text = texts.join("\n\n----------\n\n");
    CopiedMail {
        draft_text: match messages {
            [only] => only.body_text.trim_end().to_string(),
            _ => text.clone(),
        },
        subject: messages
            .first()
            .map(|m| m.subject.clone())
            .unwrap_or_default(),
        html: htmls.join("<hr>"),
        text,
    }
}

/// Fills a new draft from a `mailto:` link (RFC 6068), with its text above the signature. Other
/// fields a link may name, attachments above all, are the sender's idea and are left out.
pub fn fill_from_mailto(draft: &mut Draft, url: &str) {
    let rest = url.split_once(':').map_or(url, |(_, rest)| rest);
    let (to, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut body = String::new();
    let mut subject = String::new();
    draft.to = split_recipients(&percent_decoded(to));
    for (name, value) in query.split('&').filter_map(|pair| pair.split_once('=')) {
        let value = percent_decoded(value);
        match name.to_ascii_lowercase().as_str() {
            "to" => draft.to.extend(split_recipients(&value)),
            "cc" => draft.cc.extend(split_recipients(&value)),
            "bcc" => draft.bcc.extend(split_recipients(&value)),
            "subject" => subject = value.replace(['\r', '\n'], " "),
            "body" => body = value.replace("\r\n", "\n"),
            _ => {}
        }
    }
    seed_draft(draft, &subject, &body);
}

fn percent_decoded(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let code = (bytes[i] == b'%')
            .then(|| value.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A new draft holding `text` above the signature.
pub fn seed_draft(draft: &mut Draft, subject: &str, text: &str) {
    draft.subject = subject.to_string();
    draft.body_text = format!("{text}{}", draft.body_text);
    draft.body_html = composer_html(&draft.body_text);
}

/// A draft written in another client, as Bolty keeps it: what was typed apart from the quote,
/// and threaded only when it replies to something.
pub fn draft_from_gmail(id: String, gmail_draft_id: String, message: &Message) -> Draft {
    let (body_html, quoted_html) = split_html_quote(&message.body_html);
    let (body_text, quoted_text) = split_text_quote(&message.body_text);
    Draft {
        id,
        account_id: message.account_id.clone(),
        thread_id: message
            .in_reply_to
            .as_ref()
            .map(|_| message.thread_id.clone()),
        to: message.to.clone(),
        cc: message.cc.clone(),
        bcc: message.bcc.clone(),
        // The normalizer shows a missing subject as "(no subject)"; that's not the subject.
        subject: if message.subject == NO_SUBJECT {
            String::new()
        } else {
            message.subject.clone()
        },
        body_html,
        body_text,
        quoted_html,
        quoted_text,
        in_reply_to: message.in_reply_to.clone(),
        references: message.references.clone(),
        // Inline images too: the HTML points at them, and a push must send them back.
        attachments: message
            .attachments
            .iter()
            .map(|a| DraftAttachment {
                filename: a.filename.clone(),
                mime_type: a.mime_type.clone(),
                size: a.size,
                blob_id: None,
                source: Some(a.clone()),
            })
            .collect(),
        status: DraftStatus::Local,
        last_error: None,
        scheduled_at: None,
        remind_at: None,
        gmail: Some(GmailDraftRef {
            draft_id: gmail_draft_id,
            message_id: message.id.clone(),
            version: message.received_at,
            attempt: None,
        }),
        created_at: message.received_at,
        updated_at: message.received_at,
    }
}

fn split_html_quote(html: &str) -> (String, Option<String>) {
    let Some(at) = html.find("<div class=\"gmail_quote") else {
        return (html.to_string(), None);
    };
    let mut body = html[..at].trim_end();
    while let Some(rest) = body.strip_suffix("<br>") {
        body = rest.trim_end();
    }
    (body.to_string(), Some(html[at..].to_string()))
}

fn split_text_quote(text: &str) -> (String, Option<String>) {
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let l = line.trim();
        if (l.starts_with("On ") && l.ends_with("wrote:"))
            || l.starts_with("---------- Forwarded message")
        {
            return (
                text[..offset].trim_end().to_string(),
                Some(text[offset..].to_string()),
            );
        }
        offset += line.len();
    }
    (text.to_string(), None)
}

/// Marks a reply on its way out, shown in its thread before Gmail has it.
pub const SENDING_LABEL: &str = "SENDING";

/// The HTML a draft goes out with: what was typed, `extra`, then the quote.
pub fn outgoing_html(draft: &Draft, extra: &str) -> String {
    let body = format!("{}{extra}", draft.body_html);
    match &draft.quoted_html {
        // Gmail's own wrapper, so Gmail collapses it and a pulled draft splits back apart.
        Some(q) if q.starts_with("<div class=\"gmail_quote") => format!("{body}<br><br>{q}"),
        Some(q) => format!("{body}<br><br><div class=\"gmail_quote\">{q}</div>"),
        None => body,
    }
}

/// A reply on its way out as the message it will be in its thread. `from` is "Name <email>".
pub fn sending_message(draft: &Draft, from: String) -> Message {
    let body_html = outgoing_html(draft, "");
    let shown = cid_references(&body_html);
    let attachments = draft
        .attachments
        .iter()
        .enumerate()
        .filter_map(|(i, a)| {
            let source = a.source.as_ref();
            let content_id = source
                .filter(|s| s.inline)
                .and_then(|s| s.content_id.clone());
            // Deleted from the text, so it isn't sent either.
            if content_id
                .as_deref()
                .is_some_and(|cid| !shown.contains(&normalize_cid(cid)))
            {
                return None;
            }
            Some(Attachment {
                id: format!("{}:{i}", draft.id),
                account_id: draft.account_id.clone(),
                message_id: source.map_or_else(|| draft.id.clone(), |s| s.message_id.clone()),
                filename: a.filename.clone(),
                mime_type: a.mime_type.clone(),
                size: a.size,
                attachment_id: match &a.blob_id {
                    Some(id) => Some(format!("{BLOB_ATTACHMENT_PREFIX}{id}")),
                    None => source.and_then(|s| s.attachment_id.clone()),
                },
                inline: content_id.is_some(),
                content_id,
            })
        })
        .collect();
    Message {
        id: draft.id.clone(),
        thread_id: draft.thread_id.clone().unwrap_or_default(),
        account_id: draft.account_id.clone(),
        from_parts: parse_recipient(&from),
        from,
        to: draft.to.clone(),
        cc: draft.cc.clone(),
        bcc: draft.bcc.clone(),
        reply_to: vec![],
        subject: draft.subject.clone(),
        snippet: clean_snippet(&draft.body_text),
        body_html,
        body_text: match &draft.quoted_text {
            Some(q) => format!("{}\n\n{q}", draft.body_text),
            None => draft.body_text.clone(),
        },
        has_html: true,
        received_at: draft.updated_at,
        unread: false,
        label_ids: vec![SENDING_LABEL.into()],
        attachments,
        message_id_header: None,
        in_reply_to: draft.in_reply_to.clone(),
        references: draft.references.clone(),
    }
}

/// A draft of new mail as an inbox row, in among the threads by when it was last edited.
/// `own` are the accounts' addresses, so a draft to yourself reads "Draft to Me".
pub fn draft_row(draft: &Draft, own: &[String]) -> ThreadSummary {
    let to = draft
        .to
        .iter()
        .chain(&draft.cc)
        .chain(&draft.bcc)
        .find(|r| !r.trim().is_empty())
        .map(|r| {
            let parts = parse_recipient(r);
            if own.iter().any(|e| e.eq_ignore_ascii_case(&parts.email)) {
                "Me".to_string()
            } else if parts.full_name.is_empty() {
                parts.email
            } else {
                parts.full_name
            }
        })
        .unwrap_or_default();
    let body = draft.body_text.split("\n--\n").next().unwrap_or("");
    ThreadSummary {
        id: draft.id.clone(),
        account_id: draft.account_id.clone(),
        subject: draft.subject.clone(),
        snippet: body.split_whitespace().collect::<Vec<_>>().join(" "),
        participants: vec![],
        sender: RecipientParts::default(),
        senders: vec![],
        unread: false,
        starred: false,
        archived: false,
        last_message_at: draft.updated_at,
        has_attachments: !draft.attachments.is_empty(),
        label_ids: vec![],
        labels: vec![],
        sent: false,
        draft: true,
        draft_to: Some(to),
        spam: false,
        trash: false,
        muted: false,
        snoozed_until: None,
        snooze_kind: None,
        message_count: 0,
        draft_id: Some(draft.id.clone()),
    }
}

/// Whether a draft holds anything the user wrote, so closing it keeps it. A reply's recipients
/// and a reply or forward's subject come prefilled, so only new mail counts them.
/// Lists show a draft only once Gmail holds it, so Bolty never shows one other clients can't; a
/// failed send shows regardless, since it needs the user.
pub fn draft_listed(draft: &Draft) -> bool {
    draft.gmail.is_some() || draft.status == DraftStatus::Error
}

/// A picture its quote or body shows, rather than a file on the draft.
pub fn is_quoted_picture(a: &DraftAttachment) -> bool {
    a.source.as_ref().is_some_and(|s| s.inline)
}

pub fn draft_has_content(draft: &Draft) -> bool {
    // A signature below "--" isn't something the user wrote for this message.
    let body = draft.body_text.split("\n--\n").next().unwrap_or("");
    let written = !body.trim().is_empty()
        // Attached here, or already held locally (a draft brought in from Gmail); a forward's
        // prefilled attachments only point at the original until something is written.
        || draft.attachments.iter().any(|a| {
            a.source.is_none() || (a.blob_id.is_some() && !is_quoted_picture(a))
        })
        || draft.remind_at.is_some();
    let addressed = [&draft.to, &draft.cc, &draft.bcc]
        .iter()
        .any(|field| field.iter().any(|r| !r.trim().is_empty()));
    let fresh = draft.quoted_text.is_none() && draft.quoted_html.is_none();
    written
        || (draft.thread_id.is_none() && addressed)
        || (fresh && !draft.subject.trim().is_empty())
}

/// "Alex Jordan" or "alex@x.com" for a draft's first recipient, for "Draft to …".
pub fn draft_recipient(draft: &Draft) -> String {
    let parts = parse_recipient(
        draft
            .to
            .iter()
            .chain(&draft.cc)
            .chain(&draft.bcc)
            .next()
            .map_or("", String::as_str),
    );
    if parts.full_name.is_empty() {
        parts.email
    } else {
        parts.full_name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mailto_links_fill_the_draft() {
        let mut draft = draft_from_gmail("d".into(), "g".into(), &msg());
        draft.cc.clear();
        draft.body_text = "\n\nSig".into();
        fill_from_mailto(
            &mut draft,
            "mailto:Jo%20D%20%3Cjo@x.com%3E,k@x.com?subject=Caf%C3%A9%20%26%20tea&cc=c@x.com&body=Hi%0D%0Athere+1&attach=/etc/passwd&x=100%",
        );
        assert_eq!(draft.to, ["Jo D <jo@x.com>", "k@x.com"]);
        assert_eq!(draft.cc, ["c@x.com"]);
        assert_eq!(draft.subject, "Café & tea");
        assert_eq!(draft.body_text, "Hi\nthere+1\n\nSig");
        assert!(draft.attachments.is_empty());
    }

    #[test]
    fn signature_follows_a_dashes_line_and_blank_adds_nothing() {
        let mut draft = Draft {
            id: "d".into(),
            account_id: "a".into(),
            thread_id: None,
            to: vec![],
            cc: vec![],
            bcc: vec![],
            subject: String::new(),
            body_html: String::new(),
            body_text: String::new(),
            quoted_html: None,
            quoted_text: None,
            in_reply_to: None,
            references: None,
            attachments: vec![],
            status: crate::DraftStatus::Local,
            last_error: None,
            scheduled_at: None,
            remind_at: None,
            gmail: None,
            created_at: 0,
            updated_at: 0,
        };
        append_signature(&mut draft, "  \n ");
        assert_eq!(
            (draft.body_text.as_str(), draft.body_html.as_str()),
            ("", "")
        );
        append_signature(&mut draft, "Ann <b>\nAcme");
        assert_eq!(draft.body_text, "\n\n--\nAnn <b>\nAcme");
        assert_eq!(
            draft.body_html,
            "<div><br></div><div><br></div><div>--</div><div>Ann &lt;b&gt;</div><div>Acme</div>"
        );
    }

    fn msg() -> Message {
        Message {
            id: "m".into(),
            thread_id: "t".into(),
            account_id: "a".into(),
            from_parts: parse_recipient("Ann <ann@x.com>"),
            from: "Ann <ann@x.com>".into(),
            to: vec!["me@x.com".into(), "Bob <bob@x.com>".into()],
            cc: vec!["carl@x.com".into(), "ANN@x.com".into()],
            bcc: vec![],
            reply_to: vec![],
            subject: "Plans".into(),
            snippet: String::new(),
            body_html: String::new(),
            body_text: "hi\nthere".into(),
            has_html: false,
            received_at: 0,
            unread: false,
            label_ids: vec![],
            attachments: vec![],
            message_id_header: Some("<1@x>".into()),
            in_reply_to: None,
            references: Some("<0@x>".into()),
        }
    }

    #[test]
    fn a_gmail_reply_draft_splits_off_its_quote_and_stays_threaded() {
        let mut m = msg();
        m.in_reply_to = Some("<0@x>".into());
        m.received_at = 42;
        m.body_html = "<div dir=\"ltr\">Sounds good</div><br><div class=\"gmail_quote\"><div>On Oct 1, Ann wrote:</div></div>".into();
        m.body_text = "Sounds good\n\nOn Oct 1, Ann <ann@x.com> wrote:\n> hi".into();
        let d = draft_from_gmail("local".into(), "r1".into(), &m);
        assert_eq!(d.thread_id.as_deref(), Some("t"));
        assert_eq!(d.body_html, "<div dir=\"ltr\">Sounds good</div>");
        assert!(
            d.quoted_html
                .unwrap()
                .starts_with("<div class=\"gmail_quote\">")
        );
        assert_eq!(d.body_text, "Sounds good");
        assert_eq!(
            d.quoted_text.as_deref(),
            Some("On Oct 1, Ann <ann@x.com> wrote:\n> hi")
        );
        let gmail = d.gmail.unwrap();
        assert_eq!(
            (
                gmail.draft_id.as_str(),
                gmail.message_id.as_str(),
                gmail.version
            ),
            ("r1", "m", 42)
        );
        assert_eq!(d.updated_at, 42);
    }

    #[test]
    fn a_gmail_draft_of_new_mail_has_no_thread_or_quote() {
        let d = draft_from_gmail("local".into(), "r1".into(), &msg());
        assert_eq!(d.thread_id, None);
        assert_eq!(d.body_text, "hi\nthere");
        assert_eq!(d.quoted_text, None);
    }

    #[test]
    fn reply_all_excludes_self_and_dedupes() {
        let r = build_reply(&msg(), ComposeMode::ReplyAll, "me@x.com", "Oct 1");
        assert_eq!(r.to, vec!["Ann <ann@x.com>", "Bob <bob@x.com>"]);
        assert_eq!(r.cc, vec!["carl@x.com"]);
        assert_eq!(r.subject, "Re: Plans");
        assert_eq!(r.references.as_deref(), Some("<0@x> <1@x>"));
        assert!(r.quoted_text.ends_with("> hi\n> there"));
    }

    #[test]
    fn reply_to_own_message_targets_recipients_and_forward_has_no_threading() {
        let mut m = msg();
        m.from = "Me <me@x.com>".into();
        assert_eq!(
            build_reply(&m, ComposeMode::Reply, "me@x.com", "").to,
            vec!["Bob <bob@x.com>"]
        );
        let f = build_reply(&m, ComposeMode::Forward, "me@x.com", "");
        assert_eq!((f.subject.as_str(), f.in_reply_to), ("Fwd: Plans", None));
    }

    #[test]
    fn a_copied_message_drafts_its_body_and_a_conversation_drafts_everything() {
        let first = msg();
        let mut second = msg();
        second.cc = vec![];
        second.reply_to = vec!["no-reply@x.com".into()];
        second.body_text = "ok\n".into();
        let one = copy_messages(&[&first], &["Oct 1".into()]);
        assert_eq!(
            one.text,
            "From: Ann <ann@x.com>\nTo: me@x.com, Bob <bob@x.com>\nCc: carl@x.com, ANN@x.com\nDate: Oct 1\n\nSubject: Plans\n\nhi\nthere"
        );
        assert_eq!(
            (one.subject.as_str(), one.draft_text.as_str()),
            ("Plans", "hi\nthere")
        );
        assert!(
            one.html
                .starts_with("<div>From: Ann &lt;ann@x.com&gt;<br>To: ")
        );

        let both = copy_messages(&[&first, &second], &["Oct 1".into(), "Oct 2".into()]);
        assert!(both.text.starts_with(&one.text));
        assert!(both.text.ends_with(
            "\n\n----------\n\nFrom: Ann <ann@x.com>\nReply-To: no-reply@x.com\nTo: me@x.com, Bob <bob@x.com>\nDate: Oct 2\n\nSubject: Plans\n\nok"
        ));
        assert_eq!(both.draft_text, both.text);
        assert_eq!(both.html.matches("<hr>").count(), 1);
    }

    #[test]
    fn a_seeded_draft_keeps_its_signature_below() {
        let mut draft = draft_from_gmail("d".into(), "g".into(), &msg());
        draft.body_text = "\n\n--\nAnn".into();
        seed_draft(&mut draft, "Plans", "hi");
        assert_eq!(draft.body_text, "hi\n\n--\nAnn");
        assert_eq!(draft.subject, "Plans");
        assert!(draft.body_html.starts_with("<div>hi</div>"));
    }

    fn source(from: &str, to: &[&str]) -> Message {
        let json = serde_json::json!({"id": "m", "threadId": "t", "payload": {
            "mimeType": "text/html",
            "headers": [{"name": "From", "value": from}, {"name": "To", "value": to.join(", ")}],
            "body": {"data": "PHA-aGk8L3A-PGltZyBzcmM9ImNpZDpsb2dvQHgiPg"}
        }});
        crate::gmail::normalize_message("a", &serde_json::from_value(json).unwrap(), 0)
    }

    #[test]
    fn replying_to_a_note_to_yourself_goes_to_yourself() {
        let mail = source("Me <me@x.com>", &["me@x.com"]);
        for mode in [ComposeMode::Reply, ComposeMode::ReplyAll] {
            assert_eq!(
                build_reply(&mail, mode, "me@x.com", "").to,
                ["Me <me@x.com>"]
            );
        }
        // Your own mail with a Reply-To still goes back to whom you wrote.
        let mut mail = source("me@x.com", &["jo@x.com"]);
        mail.reply_to = vec!["me@x.com".into()];
        assert_eq!(
            build_reply(&mail, ComposeMode::Reply, "me@x.com", "").to,
            ["jo@x.com"]
        );
    }

    #[test]
    fn a_missing_subject_is_not_quoted_as_one() {
        let mail = source("a@x.com", &["me@x.com"]);
        assert_eq!(
            build_reply(&mail, ComposeMode::Reply, "me@x.com", "").subject,
            "Re:"
        );
        assert_eq!(
            build_reply(&mail, ComposeMode::Forward, "me@x.com", "").subject,
            "Fwd:"
        );
    }

    #[test]
    fn quotes_bring_their_pictures_and_forwards_their_files() {
        let mut mail = source("a@x.com", &["me@x.com"]);
        let file = |name: &str, cid: Option<&str>| crate::models::Attachment {
            id: format!("m:{name}"),
            account_id: "a".into(),
            message_id: "m".into(),
            filename: name.into(),
            mime_type: "image/png".into(),
            size: 1,
            attachment_id: Some(name.into()),
            content_id: cid.map(str::to_string),
            inline: cid.is_some(),
        };
        mail.attachments = vec![
            file("logo.png", Some("Logo@x")),
            file("orphan.png", Some("o@x")),
            file("doc.pdf", None),
        ];
        let names = |mode| {
            let quote = build_reply(&mail, mode, "me@x.com", "").quoted_html;
            quoted_attachments(&mail, mode, &quote)
                .iter()
                .map(|a| (a.filename.clone(), is_quoted_picture(a)))
                .collect::<Vec<_>>()
        };
        assert_eq!(names(ComposeMode::Reply), [("logo.png".to_string(), true)]);
        assert_eq!(
            names(ComposeMode::Forward),
            [
                ("logo.png".to_string(), true),
                ("orphan.png".to_string(), false),
                ("doc.pdf".to_string(), false)
            ]
        );
    }
}
