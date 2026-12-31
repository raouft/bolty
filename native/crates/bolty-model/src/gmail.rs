//! Gmail REST payload types and normalization into Bolty models (format=full responses).

use std::collections::BTreeSet;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;

use crate::models::{Attachment, Label, Message, ThreadSummary, Timestamp};
use crate::snippets::{distinct_senders, parse_recipient};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Header {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartBody {
    pub data: Option<String>,
    pub attachment_id: Option<String>,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagePart {
    pub part_id: Option<String>,
    pub mime_type: Option<String>,
    pub filename: Option<String>,
    #[serde(default)]
    pub headers: Vec<Header>,
    pub body: Option<PartBody>,
    #[serde(default)]
    pub parts: Vec<MessagePart>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmailMessage {
    pub id: String,
    pub thread_id: String,
    #[serde(default)]
    pub label_ids: Vec<String>,
    pub snippet: Option<String>,
    pub history_id: Option<String>,
    pub internal_date: Option<String>,
    pub payload: Option<MessagePart>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmailThread {
    pub id: String,
    pub history_id: Option<String>,
    #[serde(default)]
    pub messages: Vec<GmailMessage>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmailLabelColor {
    pub background_color: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmailLabel {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub color: Option<GmailLabelColor>,
}

/// Raise when `normalize_message` reads mail differently, so stored mail is fetched again.
pub const NORMALIZE_VERSION: u32 = 1;

/// Shown where the sender left the subject out.
pub const NO_SUBJECT: &str = "(no subject)";

pub struct NormalizedThread {
    pub thread: ThreadSummary,
    pub messages: Vec<Message>,
    pub history_id: Option<String>,
}

impl MessagePart {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(name))
            .map(|h| h.value.as_str())
    }

    fn content_type_param(&self, name: &str) -> Option<&str> {
        let ct = self.header("Content-Type")?;
        ct.split(';').skip(1).find_map(|p| {
            let (k, v) = p.trim().split_once('=')?;
            k.trim()
                .eq_ignore_ascii_case(name)
                .then(|| v.trim().trim_matches('"'))
        })
    }

    fn mime(&self) -> String {
        self.mime_type
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase()
    }

    fn disposition(&self, kind: &str) -> bool {
        self.header("Content-Disposition").is_some_and(|d| {
            d.split(';')
                .next()
                .is_some_and(|d| d.trim().eq_ignore_ascii_case(kind))
        })
    }

    fn named(&self) -> bool {
        self.filename.as_deref().is_some_and(|f| !f.is_empty())
    }

    /// Gmail hands text over as UTF-8 but leaves the sender's `charset` in the header, so that
    /// only applies to bytes that aren't UTF-8 already.
    fn decoded_text(&self) -> Option<String> {
        let data = self.body.as_ref()?.data.as_deref()?;
        let bytes = decode_base64url(data)?;
        let declared = self
            .content_type_param("charset")
            .and_then(|c| encoding_rs::Encoding::for_label(c.as_bytes()))
            .unwrap_or(encoding_rs::UTF_8);
        // ISO-2022-JP is all ASCII bytes, so raw text in it also passes as UTF-8.
        let escaped = declared == encoding_rs::ISO_2022_JP && bytes.contains(&0x1b);
        let encoding = if !escaped && std::str::from_utf8(&bytes).is_ok() {
            encoding_rs::UTF_8
        } else {
            declared
        };
        let (text, _, _) = encoding.decode(&bytes);
        let text = text.replace("\r\n", "\n");
        let flowed = self
            .content_type_param("format")
            .is_some_and(|f| f.eq_ignore_ascii_case("flowed"));
        Some(if flowed {
            let delete_space = self
                .content_type_param("delsp")
                .is_some_and(|d| d.eq_ignore_ascii_case("yes"));
            unflow(&text, delete_space)
        } else {
            text
        })
    }
}

/// Joins the soft line breaks of `format=flowed` text (RFC 3676): a line ending in a space
/// continues on the next one at the same quote depth.
fn unflow(text: &str, delete_space: bool) -> String {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut open = false;
    for line in text.split('\n') {
        let depth = line.bytes().take_while(|b| *b == b'>').count();
        let content = &line[depth..];
        let content = content.strip_prefix(' ').unwrap_or(content);
        let signature = content == "-- ";
        let soft = content.ends_with(' ') && !signature;
        let kept = if soft && delete_space {
            &content[..content.len() - 1]
        } else {
            content
        };
        match out.last_mut() {
            Some((last, joined)) if open && *last == depth && !signature && !content.is_empty() => {
                joined.push_str(kept)
            }
            _ => out.push((depth, kept.to_string())),
        }
        open = soft;
    }
    out.iter()
        .map(|(depth, line)| match depth {
            0 => line.trim_end().to_string(),
            n => format!("{} {}", ">".repeat(*n), line.trim_end()),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn decode_base64url(data: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(data.trim_end_matches('=')).ok()
}

/// Marketing mail pads its preview with invisible characters so clients show no body text after
/// it; they take no width but still make a row truncate. Drops them and collapses whitespace.
pub fn clean_snippet(value: &str) -> String {
    let invisible = |c: char| {
        matches!(c, '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
            | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
            | '\u{2800}' | '\u{3164}' | '\u{FEFF}' | '\u{FFA0}')
    };
    value
        .split(|c: char| c.is_whitespace() || invisible(c))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn decode_html_entities(value: &str) -> String {
    if !value.contains('&') {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // Entities are short; only look a few chars ahead (on char boundaries).
        let window = rest.char_indices().nth(12).map_or(rest.len(), |(i, _)| i);
        let Some(end) = rest[..window].find(';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let decoded = match entity.to_ascii_lowercase().as_str() {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" | "ensp" | "emsp" | "thinsp" => Some(' '),
            e if e.starts_with("#x") => u32::from_str_radix(&e[2..], 16)
                .ok()
                .and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            // Case matters from here: &Eacute; and &eacute; differ.
            _ => named_entity(entity),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn named_entity(name: &str) -> Option<char> {
    const LATIN1: &[&str] = &[
        "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf",
        "laquo", "not", "shy", "reg", "macr", "deg", "plusmn", "sup2", "sup3", "acute", "micro",
        "para", "middot", "cedil", "sup1", "ordm", "raquo", "frac14", "frac12", "frac34", "iquest",
        "Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil", "Egrave",
        "Eacute", "Ecirc", "Euml", "Igrave", "Iacute", "Icirc", "Iuml", "ETH", "Ntilde", "Ograve",
        "Oacute", "Ocirc", "Otilde", "Ouml", "times", "Oslash", "Ugrave", "Uacute", "Ucirc",
        "Uuml", "Yacute", "THORN", "szlig", "agrave", "aacute", "acirc", "atilde", "auml", "aring",
        "aelig", "ccedil", "egrave", "eacute", "ecirc", "euml", "igrave", "iacute", "icirc",
        "iuml", "eth", "ntilde", "ograve", "oacute", "ocirc", "otilde", "ouml", "divide", "oslash",
        "ugrave", "uacute", "ucirc", "uuml", "yacute", "thorn", "yuml",
    ];
    if let Some(i) = LATIN1.iter().position(|n| *n == name) {
        return char::from_u32(0xA1 + i as u32);
    }
    Some(match name {
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "sbquo" => '‚',
        "ldquo" => '“',
        "rdquo" => '”',
        "bdquo" => '„',
        "bull" => '•',
        "hellip" => '…',
        "euro" => '€',
        "trade" => '™',
        "larr" => '←',
        "uarr" => '↑',
        "rarr" => '→',
        "darr" => '↓',
        "zwnj" => '\u{200C}',
        "zwj" => '\u{200D}',
        "OElig" => 'Œ',
        "oelig" => 'œ',
        "Scaron" => 'Š',
        "scaron" => 'š',
        "check" => '✓',
        _ => return None,
    })
}

/// Splits an address header on commas outside quotes and angle brackets.
pub fn split_addresses(value: &str) -> Vec<String> {
    split_on(value, &[','])
}

/// Splits typed recipient input on commas or semicolons outside quotes and angle brackets.
pub fn split_recipients(value: &str) -> Vec<String> {
    split_on(value, &[',', ';'])
}

fn split_on(value: &str, separators: &[char]) -> Vec<String> {
    let mut out = Vec::new();
    let (mut quoted, mut angle, mut start) = (false, false, 0);
    let mut escaped = false;
    for (i, c) in value.char_indices() {
        if std::mem::take(&mut escaped) {
            continue;
        }
        match c {
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '<' if !quoted => angle = true,
            '>' if !quoted => angle = false,
            c if separators.contains(&c) && !quoted && !angle => {
                out.push(value[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(value[start..].trim().to_string());
    out.retain(|s| !s.is_empty());
    out
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Plain text to minimal HTML paragraphs, for messages without an HTML part.
pub fn text_to_html(text: &str) -> String {
    text.split("\n\n")
        .filter(|p| !p.trim().is_empty())
        .map(|p| format!("<p>{}</p>", escape_html(p).replace('\n', "<br>")))
        .collect()
}

const BLOCK_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "dd",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "tr",
    "ul",
];

/// The words of an HTML body, one line per block, for search, quoting and previews.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut rest = html;
    let mut pre = 0u32;
    let push_text = |out: &mut String, raw: &str, pre: bool| {
        let text = decode_html_entities(raw);
        if pre {
            out.push_str(&text);
            return;
        }
        for c in text.chars() {
            let space = c.is_whitespace();
            if space && out.ends_with([' ', '\n']) {
                continue;
            }
            out.push(if space { ' ' } else { c });
        }
    };
    let newline = |out: &mut String| {
        while out.ends_with(' ') {
            out.pop();
        }
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
    };
    while let Some(i) = rest.find('<') {
        push_text(&mut out, &rest[..i], pre > 0);
        rest = &rest[i..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        // `a < b` is text, not a tag.
        if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'))
        {
            out.push('<');
            rest = &rest[1..];
            continue;
        }
        let Some(end) = tag_end(rest) else { break };
        let tag = &rest[1..end];
        let closing = tag.starts_with('/');
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        rest = &rest[end + 1..];
        match name.as_str() {
            "style" | "script" | "title" | "head" | "template" if !closing => {
                rest = skip_element(rest, &name);
            }
            "br" => {
                while out.ends_with(' ') {
                    out.pop();
                }
                out.push('\n');
            }
            "td" | "th" if closing && !out.ends_with([' ', '\n']) => out.push(' '),
            n if BLOCK_TAGS.contains(&n) => {
                newline(&mut out);
                match (n, closing) {
                    ("pre", false) => pre += 1,
                    ("pre", true) => pre = pre.saturating_sub(1),
                    ("p", true) => out.push('\n'),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    push_text(&mut out, rest, pre > 0);
    // At most one blank line between blocks.
    let mut text = String::with_capacity(out.len());
    let mut blank = 0;
    for line in out.trim().lines() {
        let line = line.trim_end();
        blank = if line.trim().is_empty() { blank + 1 } else { 0 };
        if blank < 2 {
            text.push_str(line);
            text.push('\n');
        }
    }
    text.truncate(text.trim_end().len());
    text
}

/// Index of the `>` closing the tag that `value` starts with, past any in quoted attributes.
fn tag_end(value: &str) -> Option<usize> {
    let mut quote = None;
    let mut after_equals = false;
    for (i, b) in value.bytes().enumerate().skip(1) {
        match (quote, b) {
            (Some(q), b) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') if after_equals => quote = Some(b),
            (None, b'>') => return Some(i),
            _ => {}
        }
        if !b.is_ascii_whitespace() {
            after_equals = b == b'=';
        }
    }
    // An unclosed quote: take the first `>` instead of losing the rest of the message.
    value.find('>')
}

/// What follows the end tag of `name`, or all of `rest` when it never closes.
fn skip_element<'a>(rest: &'a str, name: &str) -> &'a str {
    let bytes = rest.as_bytes();
    let mut from = 0;
    while let Some(i) = rest[from..].find("</") {
        let at = from + i + 2;
        if bytes[at..].len() >= name.len()
            && bytes[at..at + name.len()].eq_ignore_ascii_case(name.as_bytes())
        {
            return rest[at..].find('>').map_or("", |end| &rest[at + end + 1..]);
        }
        from = at;
    }
    rest
}

/// `cid:` references in an HTML body, decoded and lowercased.
pub fn cid_references(html: &str) -> BTreeSet<String> {
    let lower = html.to_ascii_lowercase();
    lower
        .match_indices("cid:")
        .map(|(i, _)| {
            let rest = &lower[i + 4..];
            let end = rest
                .find(['"', '\'', ')', '<', '>', ' ', '\n', '\r', '\t'])
                .unwrap_or(rest.len());
            normalize_cid(&decode_html_entities(&rest[..end]))
        })
        .filter(|cid| !cid.is_empty())
        .collect()
}

/// A Content-ID as compared: percent-decoded and case-insensitive.
pub fn normalize_cid(cid: &str) -> String {
    let bytes = cid.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| cid.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(bytes[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).trim().to_lowercase()
}

/// Content ids given to inline images that came without one, so the body can point at them.
pub const PART_CID_PREFIX: &str = "bolty-part-";

fn content_id(part: &MessagePart) -> Option<String> {
    part.header("Content-ID")
        .or_else(|| part.header("X-Attachment-Id"))
        .map(|v| {
            v.trim()
                .trim_start_matches('<')
                .trim_end_matches('>')
                .to_string()
        })
        .filter(|v| !v.is_empty())
}

fn part_cid(part: &MessagePart) -> Option<String> {
    content_id(part).or_else(|| {
        let id = part.part_id.as_deref().filter(|id| !id.is_empty());
        Some(format!("{PART_CID_PREFIX}{}", id.unwrap_or("root")))
    })
}

#[derive(Default)]
struct Bodies {
    html: Option<String>,
    text: Option<String>,
}

impl Bodies {
    fn is_empty(&self) -> bool {
        self.html.is_none() && self.text.is_none()
    }
}

/// Text the sender wrote as the message rather than attached to it.
fn is_body_text(part: &MessagePart) -> bool {
    !part.named() && !part.disposition("attachment")
}

fn is_inline_image(part: &MessagePart) -> bool {
    part.mime().starts_with("image/") && part.disposition("inline")
}

/// What a message shows, in order: alternatives pick the richest version, and mixed parts follow
/// each other (Apple Mail splits a message around its pictures and files).
fn collect_bodies(part: &MessagePart) -> Bodies {
    let mime = part.mime();
    let text = || {
        part.decoded_text()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    match mime.as_str() {
        "text/html" if is_body_text(part) => Bodies {
            html: text(),
            text: None,
        },
        "text/plain" if is_body_text(part) => Bodies {
            html: None,
            text: text(),
        },
        // An attached email is a file, not part of this one.
        _ if mime.starts_with("message/") => Bodies::default(),
        "multipart/alternative" => {
            let mut chosen = Bodies::default();
            for child in part.parts.iter().map(collect_bodies) {
                // The last HTML version is the sender's preferred one.
                chosen.html = child.html.or(chosen.html);
                chosen.text = chosen.text.or(child.text);
            }
            chosen
        }
        _ if !part.parts.is_empty() => join_bodies(part),
        _ => Bodies::default(),
    }
}

fn join_bodies(part: &MessagePart) -> Bodies {
    let mixed = part.mime() != "multipart/related";
    let children: Vec<(&MessagePart, Bodies)> =
        part.parts.iter().map(|p| (p, collect_bodies(p))).collect();
    let referenced: BTreeSet<String> = children
        .iter()
        .filter_map(|(_, b)| b.html.as_deref())
        .flat_map(cid_references)
        .collect();
    let picture = |p: &MessagePart| {
        let cid = (mixed && is_inline_image(p)).then(|| part_cid(p))??;
        (!referenced.contains(&normalize_cid(&cid)))
            .then(|| format!("<p><img src=\"cid:{}\" alt=\"\"></p>", escape_html(&cid)))
    };
    let has_text = children.iter().any(|(_, b)| !b.is_empty());
    let as_html = children.iter().any(|(_, b)| b.html.is_some())
        || (has_text && children.iter().any(|(p, _)| picture(p).is_some()));
    let html = as_html.then(|| {
        children
            .iter()
            .filter_map(|(p, b)| match (&b.html, &b.text) {
                (Some(html), _) => Some(html.clone()),
                (None, Some(text)) => Some(crate::email_render::plain_blocks(text)),
                (None, None) => picture(p),
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    let texts: Vec<String> = children
        .iter()
        .filter_map(|(_, b)| {
            b.text
                .clone()
                .or_else(|| b.html.as_deref().map(html_to_text))
        })
        .filter(|t| !t.is_empty())
        .collect();
    Bodies {
        html,
        text: (!texts.is_empty()).then(|| texts.join("\n\n")),
    }
}

/// A message that is only a picture, or only a named text part, still has something to show.
fn sole_part_body(part: &MessagePart) -> Bodies {
    if !part.parts.is_empty() || part.disposition("attachment") {
        return Bodies::default();
    }
    let mime = part.mime();
    let text = || part.decoded_text().filter(|t| !t.trim().is_empty());
    match mime.as_str() {
        "text/html" => Bodies {
            html: text(),
            text: None,
        },
        "text/plain" => Bodies {
            html: None,
            text: text(),
        },
        _ if mime.starts_with("image/") => Bodies {
            html: part_cid(part)
                .map(|cid| format!("<p><img src=\"cid:{}\" alt=\"\"></p>", escape_html(&cid))),
            text: None,
        },
        _ => Bodies::default(),
    }
}

/// A file name for a part the sender left unnamed.
fn fallback_filename(mime: &str) -> String {
    let (kind, subtype) = mime.split_once('/').unwrap_or(("", mime));
    let extension = match subtype {
        "jpeg" | "pjpeg" => "jpg",
        "svg+xml" => "svg",
        "x-icon" | "vnd.microsoft.icon" => "ico",
        "plain" => "txt",
        "calendar" => "ics",
        "rfc822" => "eml",
        "octet-stream" | "" => return "attachment".into(),
        other => other.strip_prefix("x-").unwrap_or(other),
    };
    let stem = if kind == "image" {
        "image"
    } else {
        "attachment"
    };
    format!("{stem}.{extension}")
}

/// Bytes Gmail returned within the message have no attachment id; this names the part instead.
pub const PART_ATTACHMENT_PREFIX: &str = "part:";
/// Starts the attachment id of a file held here, on a reply that is still going out.
pub const BLOB_ATTACHMENT_PREFIX: &str = "blob:";

fn collect_attachments(
    account_id: &str,
    message_id: &str,
    part: &MessagePart,
    referenced: &BTreeSet<String>,
    alternative: bool,
    out: &mut Vec<Attachment>,
) {
    let mime = part.mime();
    let body = part.body.clone().unwrap_or_default();
    let has_content = body.attachment_id.is_some() || body.data.is_some();
    let unnamed_file = !part.named()
        && part.parts.is_empty()
        && has_content
        && !mime.starts_with("multipart/")
        // Other renderings of the same message (AMP), and text already shown as the body.
        && !(alternative && mime.starts_with("text/"))
        && !(matches!(mime.as_str(), "text/plain" | "text/html") && is_body_text(part));
    // Calendar apps send an invite twice: as an alternative to the text, and as a file.
    let size = body.size.unwrap_or(0);
    let repeated_invite = out.iter().any(|a| {
        a.filename.ends_with(".ics")
            && part.filename.as_ref() == Some(&a.filename)
            && a.size == size
    });
    if (part.named() || unnamed_file) && !repeated_invite {
        let explicit = content_id(part);
        let content_id = explicit
            .clone()
            .filter(|cid| referenced.contains(&normalize_cid(cid)))
            .or_else(|| part_cid(part).filter(|cid| referenced.contains(&normalize_cid(cid))))
            .or(explicit);
        // Only what the body shows is inline: anything else would be missing from both places.
        let inline = content_id
            .as_deref()
            .is_some_and(|cid| referenced.contains(&normalize_cid(cid)));
        let attachment_id = body.attachment_id.clone().or_else(|| {
            part.part_id
                .as_ref()
                .map(|id| format!("{PART_ATTACHMENT_PREFIX}{id}"))
        });
        let key = body
            .attachment_id
            .or_else(|| part.part_id.clone())
            .unwrap_or_else(|| out.len().to_string());
        out.push(Attachment {
            id: format!("{message_id}:{key}"),
            account_id: account_id.to_string(),
            message_id: message_id.to_string(),
            filename: part
                .filename
                .clone()
                .filter(|f| !f.is_empty())
                .unwrap_or_else(|| fallback_filename(&mime)),
            mime_type: part
                .mime_type
                .clone()
                .unwrap_or_else(|| "application/octet-stream".into()),
            size,
            attachment_id,
            content_id,
            inline,
        });
    }
    if mime.starts_with("message/") {
        return;
    }
    for child in &part.parts {
        collect_attachments(
            account_id,
            message_id,
            child,
            referenced,
            mime == "multipart/alternative",
            out,
        );
    }
}

pub fn normalize_message(account_id: &str, message: &GmailMessage, now: Timestamp) -> Message {
    let empty = MessagePart::default();
    let payload = message.payload.as_ref().unwrap_or(&empty);
    let mut bodies = collect_bodies(payload);
    if bodies.is_empty() {
        bodies = sole_part_body(payload);
    }
    let body_text = bodies
        .text
        .clone()
        .or_else(|| bodies.html.as_deref().map(html_to_text))
        .unwrap_or_default();
    let has_html = bodies.html.is_some();
    let body_html = bodies.html.unwrap_or_else(|| text_to_html(&body_text));
    let referenced = if has_html {
        cid_references(&body_html)
    } else {
        BTreeSet::new()
    };
    let mut attachments = Vec::new();
    collect_attachments(
        account_id,
        &message.id,
        payload,
        &referenced,
        false,
        &mut attachments,
    );
    let header = |name: &str| payload.header(name).unwrap_or("").to_string();
    let optional = |name: &str| {
        payload
            .header(name)
            .map(str::to_string)
            .filter(|s| !s.is_empty())
    };
    let subject = header("Subject");

    Message {
        id: message.id.clone(),
        thread_id: message.thread_id.clone(),
        account_id: account_id.to_string(),
        from_parts: parse_recipient(&header("From")),
        from: header("From"),
        to: split_addresses(&header("To")),
        cc: split_addresses(&header("Cc")),
        bcc: split_addresses(&header("Bcc")),
        reply_to: split_addresses(&header("Reply-To")),
        subject: if subject.is_empty() {
            NO_SUBJECT.into()
        } else {
            subject
        },
        snippet: clean_snippet(&decode_html_entities(
            message.snippet.as_deref().unwrap_or(""),
        )),
        body_html,
        body_text,
        has_html,
        received_at: received_at(message, payload).unwrap_or(now),
        unread: message.label_ids.iter().any(|l| l == "UNREAD"),
        label_ids: message.label_ids.clone(),
        attachments,
        message_id_header: optional("Message-ID"),
        in_reply_to: optional("In-Reply-To"),
        references: optional("References"),
    }
}

/// Some spam arrives with an `internalDate` of 0; the newest `Received` hop then has the real time.
fn received_at(message: &GmailMessage, payload: &MessagePart) -> Option<Timestamp> {
    let internal = message
        .internal_date
        .as_deref()
        .and_then(|d| d.parse().ok());
    if let Some(ms) = internal.filter(|ms: &Timestamp| *ms > 0) {
        return Some(ms);
    }
    let hop = payload.header("Received").and_then(|r| r.rsplit_once(';'));
    [hop.map(|(_, date)| date), payload.header("Date")]
        .into_iter()
        .flatten()
        .find_map(|date| {
            let date = date.split(" (").next().unwrap_or(date).trim();
            chrono::DateTime::parse_from_rfc2822(date).ok()
        })
        .map(|d| d.timestamp_millis())
        .filter(|ms| *ms > 0)
}

/// Thread-level flags derive from the union of message labels, ignoring drafts for the summary row.
pub fn summarize_thread(
    account_id: &str,
    thread_id: &str,
    messages: &[Message],
    now: Timestamp,
) -> ThreadSummary {
    let labels: BTreeSet<&str> = messages
        .iter()
        .flat_map(|m| m.label_ids.iter().map(String::as_str))
        .collect();
    let has = |l: &str| labels.contains(l);
    let latest = messages
        .iter()
        .filter(|m| !m.label_ids.iter().any(|l| l == "DRAFT"))
        .max_by_key(|m| m.received_at)
        .or_else(|| messages.iter().max_by_key(|m| m.received_at));
    let mut participants: Vec<String> = Vec::new();
    for m in messages {
        if !m.from.is_empty() && !participants.contains(&m.from) {
            participants.push(m.from.clone());
        }
    }

    ThreadSummary {
        id: thread_id.to_string(),
        account_id: account_id.to_string(),
        subject: latest
            .map(|m| m.subject.clone())
            .unwrap_or_else(|| NO_SUBJECT.into()),
        snippet: latest.map(|m| m.snippet.clone()).unwrap_or_default(),
        sender: parse_recipient(participants.first().map_or("", String::as_str)),
        senders: distinct_senders(&participants),
        participants,
        unread: has("UNREAD"),
        starred: has("STARRED"),
        archived: !has("INBOX"),
        last_message_at: latest.map(|m| m.received_at).unwrap_or(now),
        has_attachments: messages
            .iter()
            .any(|m| m.attachments.iter().any(|a| !a.inline)),
        label_ids: labels.iter().map(|s| s.to_string()).collect(),
        labels: vec![],
        sent: has("SENT"),
        draft: has("DRAFT"),
        draft_to: None,
        draft_id: None,
        spam: has("SPAM"),
        trash: has("TRASH"),
        muted: false,
        snoozed_until: None,
        snooze_kind: None,
        message_count: messages.len() as u32,
    }
}

pub fn normalize_thread(
    account_id: &str,
    thread: &GmailThread,
    now: Timestamp,
) -> NormalizedThread {
    let mut messages: Vec<Message> = thread
        .messages
        .iter()
        .map(|m| normalize_message(account_id, m, now))
        .collect();
    messages.sort_by_key(|m| m.received_at);
    let summary = summarize_thread(account_id, &thread.id, &messages, now);
    NormalizedThread {
        thread: summary,
        messages,
        history_id: thread.history_id.clone(),
    }
}

pub fn normalize_label(account_id: &str, label: &GmailLabel) -> Label {
    Label {
        id: label.id.clone(),
        account_id: account_id.to_string(),
        name: label.name.clone(),
        system: label.kind.as_deref() == Some("system"),
        color: label
            .color
            .as_ref()
            .and_then(|c| c.background_color.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(s: &[u8]) -> String {
        URL_SAFE_NO_PAD.encode(s)
    }

    #[test]
    fn splits_addresses_respecting_quotes() {
        assert_eq!(
            split_addresses("\"Doe, Jane\" <jane@x.com>, bob@y.com,"),
            vec!["\"Doe, Jane\" <jane@x.com>", "bob@y.com"]
        );
    }

    #[test]
    fn splits_recipients_outside_quotes_and_brackets() {
        assert_eq!(
            split_recipients("\"Doe, Jo\" <jo@x.com>; b@x.com, <c@x.com> ,"),
            ["\"Doe, Jo\" <jo@x.com>", "b@x.com", "<c@x.com>"]
        );
    }

    #[test]
    fn decodes_entities() {
        assert_eq!(
            decode_html_entities("Tom &amp; Jerry&#39;s &#x1F600; &bogus;"),
            "Tom & Jerry's 😀 &bogus;"
        );
        assert_eq!(
            decode_html_entities("A & Ãéèàü ça; &amp;"),
            "A & Ãéèàü ça; &"
        );
    }

    #[test]
    fn normalizes_multipart_with_charset_and_inline_image() {
        let latin1 = encoding_rs::WINDOWS_1252.encode("café").0.into_owned();
        let json = serde_json::json!({
            "id": "t1",
            "historyId": "99",
            "messages": [{
                "id": "m1", "threadId": "t1", "labelIds": ["INBOX", "UNREAD"],
                "snippet": "Hi &amp; bye", "internalDate": "1700000000000",
                "payload": {
                    "mimeType": "multipart/related",
                    "headers": [{"name": "Subject", "value": "Lunch"}, {"name": "From", "value": "A <a@x.com>"},
                                {"name": "To", "value": "b@x.com, \"C, D\" <c@x.com>"}],
                    "parts": [
                        {"partId": "0", "mimeType": "multipart/alternative", "parts": [
                            {"partId": "0.0", "mimeType": "text/plain",
                             "headers": [{"name": "Content-Type", "value": "text/plain; charset=\"iso-8859-1\""}],
                             "body": {"data": b64(&latin1)}},
                            {"partId": "0.1", "mimeType": "text/html", "body": {"data": b64("<p>café</p><img src=\"cid:logo@x\">".as_bytes())}}
                        ]},
                        {"partId": "1", "mimeType": "image/png", "filename": "logo.png",
                         "headers": [{"name": "Content-Disposition", "value": "inline"}, {"name": "Content-ID", "value": "<logo@x>"}],
                         "body": {"attachmentId": "att1", "size": 42}}
                    ]
                }
            }]
        });
        let thread: GmailThread = serde_json::from_value(json).unwrap();
        let n = normalize_thread("acc", &thread, 0);
        let m = &n.messages[0];
        assert_eq!(m.body_text, "café");
        assert_eq!(m.body_html, "<p>café</p><img src=\"cid:logo@x\">");
        assert_eq!(m.to, vec!["b@x.com", "\"C, D\" <c@x.com>"]);
        assert_eq!(m.attachments[0].content_id.as_deref(), Some("logo@x"));
        assert!(m.attachments[0].inline);
        assert!(n.thread.unread && !n.thread.archived && !n.thread.has_attachments);
        assert_eq!(n.thread.snippet, "Hi & bye");
        assert_eq!(n.history_id.as_deref(), Some("99"));
    }

    #[test]
    fn zero_internal_date_falls_back_to_the_received_hop() {
        let json = serde_json::json!({
            "id": "m1", "threadId": "t1", "internalDate": "0",
            "payload": {"mimeType": "text/plain", "headers": [
                {"name": "Received", "value": "by 2002:a05:6214::1 with SMTP id x;\r\n        Tue, 13 Oct 2026 14:05:00 -0700 (PDT)"},
                {"name": "Received", "value": "from spam.example; Thu, 1 Jan 1970 00:00:00 +0000"},
                {"name": "Date", "value": "Thu, 1 Jan 1970 00:00:00 +0000"}
            ]}
        });
        let message: GmailMessage = serde_json::from_value(json).unwrap();
        assert_eq!(
            normalize_message("acc", &message, 7).received_at,
            1_791_925_500_000
        );
    }

    #[test]
    fn snippet_drops_preheader_padding() {
        assert_eq!(
            clean_snippet("Do your best work.  \u{200D}\u{034F} \u{034F} \u{200D}\u{034F}\u{00A0}"),
            "Do your best work."
        );
    }

    /// A leaf part: `kind` is a Content-Type, `body` its decoded bytes.
    fn part(id: &str, kind: &str, body: &str) -> serde_json::Value {
        serde_json::json!({
            "partId": id, "mimeType": kind.split(';').next().unwrap(), "filename": "",
            "headers": [{"name": "Content-Type", "value": kind}],
            "body": {"data": b64(body.as_bytes()), "size": body.len()}
        })
    }

    fn file(
        id: &str,
        kind: &str,
        name: &str,
        disposition: &str,
        cid: Option<&str>,
    ) -> serde_json::Value {
        let mut headers =
            vec![serde_json::json!({"name": "Content-Disposition", "value": disposition})];
        if let Some(cid) = cid {
            headers.push(serde_json::json!({"name": "Content-ID", "value": format!("<{cid}>")}));
        }
        serde_json::json!({
            "partId": id, "mimeType": kind, "filename": name, "headers": headers,
            "body": {"attachmentId": format!("att-{id}"), "size": 9}
        })
    }

    fn multi(kind: &str, parts: Vec<serde_json::Value>) -> serde_json::Value {
        serde_json::json!({"mimeType": format!("multipart/{kind}"), "filename": "", "body": {"size": 0}, "parts": parts})
    }

    fn normalize(payload: serde_json::Value) -> Message {
        let message: GmailMessage = serde_json::from_value(
            serde_json::json!({"id": "m", "threadId": "t", "payload": payload}),
        )
        .unwrap();
        normalize_message("acc", &message, 0)
    }

    fn files(m: &Message) -> Vec<(&str, bool)> {
        m.attachments
            .iter()
            .map(|a| (a.filename.as_str(), a.inline))
            .collect()
    }

    #[test]
    fn text_gmail_already_converted_is_not_decoded_twice() {
        for charset in [
            "iso-8859-1",
            "windows-1252",
            "gb2312",
            "koi8-r",
            "iso-2022-jp",
        ] {
            let m = normalize(part(
                "",
                &format!("text/plain; charset=\"{charset}\""),
                "Größe “日本” Привет",
            ));
            assert_eq!(m.body_text, "Größe “日本” Привет", "{charset}");
        }
        let raw = encoding_rs::ISO_2022_JP.encode("日本").0.into_owned();
        let json = serde_json::json!({
            "mimeType": "text/plain", "headers": [{"name": "Content-Type", "value": "text/plain; charset=iso-2022-jp"}],
            "body": {"data": b64(&raw)}
        });
        assert_eq!(normalize(json).body_text, "日本");
    }

    #[test]
    fn apple_mail_text_around_a_file_is_all_shown() {
        let m = normalize(multi(
            "mixed",
            vec![
                part("0", "text/plain", "Before"),
                file(
                    "1",
                    "application/pdf",
                    "doc.pdf",
                    "inline; filename=doc.pdf",
                    None,
                ),
                part("2", "text/plain", "After"),
            ],
        ));
        assert_eq!(
            (m.has_html, m.body_text.as_str()),
            (false, "Before\n\nAfter")
        );
        assert_eq!(files(&m), [("doc.pdf", false)]);
    }

    #[test]
    fn apple_mail_picture_between_html_parts_shows_in_place() {
        let m = normalize(multi(
            "alternative",
            vec![
                part("0", "text/plain", "Before After"),
                multi(
                    "mixed",
                    vec![
                        part("1.0", "text/html", "<b>Before</b>"),
                        file(
                            "1.1",
                            "image/png",
                            "photo.png",
                            "inline; filename=photo.png",
                            None,
                        ),
                        part("1.2", "text/html", "<i>After</i>"),
                    ],
                ),
            ],
        ));
        assert_eq!(
            m.body_html,
            "<b>Before</b>\n<p><img src=\"cid:bolty-part-1.1\" alt=\"\"></p>\n<i>After</i>"
        );
        assert_eq!(m.body_text, "Before After");
        assert_eq!(files(&m), [("photo.png", true)]);
        assert_eq!(
            m.attachments[0].content_id.as_deref(),
            Some("bolty-part-1.1")
        );
    }

    #[test]
    fn plain_text_with_a_picture_keeps_both() {
        let m = normalize(multi(
            "mixed",
            vec![
                part("0", "text/plain", "Look: a < b"),
                file(
                    "1",
                    "image/jpeg",
                    "IMG_1.jpg",
                    "inline; filename=IMG_1.jpg",
                    Some("X@y"),
                ),
            ],
        ));
        assert!(
            m.has_html
                && m.body_html
                    .starts_with("<p>Look: a &lt; b</p>\n<p><img src=\"cid:X@y\""),
            "{}",
            m.body_html
        );
        assert_eq!(files(&m), [("IMG_1.jpg", true)]);
        // Attached rather than inline: stays plain text with a file.
        let m = normalize(multi(
            "mixed",
            vec![
                part("0", "text/plain", "Look"),
                file(
                    "1",
                    "image/jpeg",
                    "IMG_1.jpg",
                    "attachment; filename=IMG_1.jpg",
                    None,
                ),
            ],
        ));
        assert!(!m.has_html);
        assert_eq!(files(&m), [("IMG_1.jpg", false)]);
    }

    #[test]
    fn only_what_the_body_shows_is_inline() {
        let m = normalize(multi(
            "related",
            vec![
                part("0", "text/html", "<img src=\"CID:Pic%40One\"><p>hi</p>"),
                file("1", "image/png", "", "", Some("pic@one")),
                file("2", "image/png", "orphan.png", "inline", Some("orphan@x")),
                file("3", "application/pdf", "report.pdf", "inline", Some("f_1")),
                file("4", "image/png", "shown.png", "attachment", Some("pic@one")),
            ],
        ));
        assert_eq!(
            files(&m),
            [
                ("image.png", true),
                ("orphan.png", false),
                ("report.pdf", false),
                ("shown.png", true)
            ]
        );
    }

    #[test]
    fn attached_email_stays_a_file() {
        let mut inner = file("1", "message/rfc822", "Inner.eml", "attachment", None);
        inner["parts"] = serde_json::json!([multi(
            "mixed",
            vec![
                part("1.0", "text/html", "<p>INNER</p>"),
                file("1.1", "image/png", "inner.png", "attachment", None),
            ]
        )]);
        let m = normalize(multi(
            "mixed",
            vec![part("0", "text/plain", "Outer"), inner],
        ));
        assert_eq!((m.has_html, m.body_text.as_str()), (false, "Outer"));
        assert_eq!(files(&m), [("Inner.eml", false)]);
    }

    #[test]
    fn alternatives_ignore_amp_and_keep_an_invite() {
        let mut ics = file("2", "text/calendar", "invite.ics", "", None);
        ics["headers"] = serde_json::json!([]);
        let m = normalize(multi(
            "alternative",
            vec![
                part("0", "text/plain", "text"),
                part("1", "text/x-amp-html", "<html amp4email></html>"),
                part("3", "text/html", "<p>html</p>"),
                ics,
            ],
        ));
        assert_eq!(
            (m.body_html.as_str(), m.body_text.as_str()),
            ("<p>html</p>", "text")
        );
        assert_eq!(files(&m), [("invite.ics", false)]);
    }

    #[test]
    fn an_invite_sent_twice_is_listed_once() {
        let m = normalize(multi(
            "mixed",
            vec![
                multi(
                    "alternative",
                    vec![
                        part("0.0", "text/plain", "Invite"),
                        file("0.1", "text/calendar", "invite.ics", "", None),
                    ],
                ),
                file("1", "application/ics", "invite.ics", "attachment", None),
                file("2", "text/calendar", "other.ics", "attachment", None),
            ],
        ));
        assert_eq!(files(&m), [("invite.ics", false), ("other.ics", false)]);
    }

    #[test]
    fn a_message_that_is_only_a_picture_shows_it() {
        let mut p = file("", "image/png", "solo.png", "inline", None);
        p["partId"] = "".into();
        let m = normalize(p);
        assert!(m.has_html && m.body_html.contains("cid:bolty-part-root"));
        assert_eq!(files(&m), [("solo.png", true)]);
    }

    #[test]
    fn bytes_within_the_message_can_still_be_fetched() {
        let mut p = file("1", "text/plain", "empty.txt", "attachment", None);
        p["body"] = serde_json::json!({"size": 0});
        let m = normalize(multi("mixed", vec![part("0", "text/plain", "hi"), p]));
        assert_eq!(m.attachments[0].attachment_id.as_deref(), Some("part:1"));
        assert_eq!(m.body_text, "hi");
    }

    #[test]
    fn flowed_text_rejoins_wrapped_lines() {
        let body = "This is wrapped \r\nby the client. \r\n\r\n> quoted one \r\n> goes on\r\n\r\n-- \r\nSig\r\n";
        let m = normalize(part("", "text/plain; format=flowed", body));
        assert_eq!(
            m.body_text,
            "This is wrapped by the client.\n\n> quoted one goes on\n\n--\nSig"
        );
        assert_eq!(unflow("日 \n本", true), "日本");
    }

    #[test]
    fn html_reads_as_text() {
        assert_eq!(
            html_to_text(
                "<head><title>T</title><style>p{color:red}</style></head><body>\n  <p>Caf&eacute; &amp;\n bar</p><!-- <p>no</p> --><ul><li>a</li><li>b</li></ul>1 < 2<br>x<a title=\"a>b\">y</a></body>"
            ),
            "Café & bar\n\na\nb\n1 < 2\nxy"
        );
        assert_eq!(html_to_text("<pre>a\n  b</pre>"), "a\n  b");
        assert_eq!(html_to_text("<style>never closed"), "never closed");
    }

    #[test]
    fn escaped_quotes_stay_in_the_name() {
        assert_eq!(
            split_addresses(r#""A \"B, C" <a@x.com>, d@x.com"#),
            [r#""A \"B, C" <a@x.com>"#, "d@x.com"]
        );
    }
}
