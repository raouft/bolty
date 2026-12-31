//! Shrinks mail text to what's worth a model's context.

use std::borrow::Cow;

use bolty_model::Message;
use bolty_model::gmail::html_to_text;

/// Longer links are nearly always tracking redirects.
const MAX_LINK: usize = 100;

pub struct MessageText {
    pub text: String,
    /// Quoted history or long links were left out.
    pub trimmed: bool,
}

pub fn message_text(message: &Message, full: bool) -> MessageText {
    let body = match message.body_text.trim() {
        "" => Cow::Owned(html_to_text(&message.body_html)),
        text => Cow::Borrowed(text),
    };
    let text = tidy(&body);
    if full {
        return MessageText {
            text,
            trimmed: false,
        };
    }
    let own = without_quote(&text, is_forward(&message.subject));
    let short = shorten_links(own);
    MessageText {
        trimmed: short.len() < text.len(),
        text: short,
    }
}

fn is_forward(subject: &str) -> bool {
    let subject = subject.trim_start().to_ascii_lowercase();
    ["fw:", "fwd:"].iter().any(|p| subject.starts_with(p))
}

/// Drops the invisible padding newsletters put in, trailing spaces and runs of blank lines.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.lines() {
        let line: String = line
            .chars()
            .filter(|c| {
                !matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                    | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
                    && (*c == '\t' || !c.is_control())
            })
            .collect();
        let line = line.trim_end();
        blank = if line.is_empty() { blank + 1 } else { 0 };
        if blank < 2 {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.trim_matches('\n').to_string()
}

/// The text above a reply's quoted history. Answers written between quoted lines stay as they
/// are, and so does a forwarded message, which is the point of the mail.
fn without_quote(text: &str, forward: bool) -> &str {
    let lines: Vec<&str> = text.split('\n').collect();
    let quoted = |l: &str| l.trim_start().starts_with('>');
    let mut offset = 0;
    for (i, line) in lines.iter().enumerate() {
        let line = line.trim();
        if line.starts_with("---------- Forwarded message") || line == "Begin forwarded message:" {
            return text;
        }
        let rest = &lines[i + 1..];
        let starts = if quoted(line) {
            true
        } else if is_attribution(line, rest.first().copied()) {
            // Without `>` marks everything below is the quote; with them, see below.
            true
        } else {
            !forward && is_outlook_header(line, rest)
        };
        if starts && !text[..offset].trim().is_empty() {
            let marked = lines[i..].iter().any(|l| quoted(l));
            let skip = usize::from(!quoted(line)) + usize::from(wraps(line));
            let below = lines[i..].iter().skip(skip);
            let interleaved = marked
                && below
                    .into_iter()
                    .any(|l| !l.trim().is_empty() && !quoted(l));
            return if interleaved {
                text
            } else {
                text[..offset].trim_end()
            };
        }
        offset += lines[i].len() + 1;
    }
    text
}

/// "On Mon, 5 Oct 2026 at 9:00, Alex <alex@x.com> wrote:", maybe over two lines, or its like in
/// another language right above a `>` quote.
fn is_attribution(line: &str, next: Option<&str>) -> bool {
    let next = next.unwrap_or_default().trim();
    let dated = |l: &str| l.bytes().any(|b| b.is_ascii_digit());
    let english = line.starts_with("On ")
        && dated(line)
        && (line.ends_with("wrote:")
            || (!line.ends_with(['.', '?', '!']) && next.ends_with("wrote:")));
    english || (line.ends_with(':') && dated(line) && next.starts_with('>'))
}

fn wraps(line: &str) -> bool {
    line.starts_with("On ") && !line.ends_with("wrote:")
}

fn is_outlook_header(line: &str, rest: &[&str]) -> bool {
    line.starts_with("-----Original Message-----")
        || (line.starts_with("From:")
            && rest
                .iter()
                .take(2)
                .any(|l| l.starts_with("Sent:") || l.starts_with("Date:"))
            && rest.iter().take(6).any(|l| l.starts_with("Subject:")))
}

fn shorten_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("http") {
        let (before, link) = rest.split_at(at);
        out.push_str(before);
        let end = link
            .find(|c: char| c.is_whitespace() || matches!(c, '>' | '<' | '"' | ')' | ']'))
            .unwrap_or(link.len());
        let scheme = link.starts_with("http://") || link.starts_with("https://");
        let (link, after) = link.split_at(end.max(4));
        match link.split('/').nth(2) {
            Some(host) if scheme && link.len() > MAX_LINK => {
                let start = &link[..link.find("//").map_or(0, |i| i + 2)];
                out.push_str(&format!("{start}{host}/…"));
            }
            _ => out.push_str(link),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// `max` characters of `text` from byte `from`, and where the next part starts if there is one.
/// None when `from` isn't a place in the text.
pub fn slice(text: &str, from: usize, max: usize) -> Option<(&str, Option<usize>)> {
    let rest = text.get(from..)?;
    match rest.char_indices().nth(max) {
        Some((end, _)) => Some((&rest[..end], Some(from + end))),
        None => Some((rest, None)),
    }
}

pub fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_string(),
    }
}

/// Bytes as text when `mime` or the file name says they are, or nothing says they aren't.
pub fn decode(bytes: &[u8], mime: &str, filename: &str) -> Option<String> {
    let mime = mime.to_ascii_lowercase();
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let utf16 = |to_u16: fn([u8; 2]) -> u16| {
        let units = bytes[2..].as_chunks::<2>().0.iter().map(|b| to_u16(*b));
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
    };
    let text = if bytes.starts_with(&[0xff, 0xfe]) {
        utf16(u16::from_le_bytes)
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        utf16(u16::from_be_bytes)
    } else if bytes.contains(&0) {
        return None;
    } else {
        match std::str::from_utf8(bytes) {
            Ok(text) => text.trim_start_matches('\u{feff}').to_string(),
            // Old spreadsheets and mailers still write Latin-1.
            Err(_)
                if mime.starts_with("text/") || matches!(ext.as_str(), "csv" | "txt" | "tsv") =>
            {
                bytes.iter().map(|b| *b as char).collect()
            }
            Err(_) => return None,
        }
    };
    if ["application/pdf", "image/", "audio/", "video/", "font/"]
        .iter()
        .any(|m| mime.starts_with(m) && mime != "image/svg+xml")
        || text.starts_with("%PDF-")
    {
        return None;
    }
    let html = mime == "text/html" || matches!(ext.as_str(), "html" | "htm");
    Some(if html { html_to_text(&text) } else { text })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own(text: &str) -> &str {
        without_quote(text, false)
    }

    #[test]
    fn cuts_quoted_history() {
        assert_eq!(
            own("Yes.\n\nOn Mon, 5 Oct 2026, Al <a@x.y> wrote:\n> Lunch?\n>\n> Al"),
            "Yes."
        );
        assert_eq!(
            own("Yes.\n\nOn Mon, 5 Oct 2026, Al\n<a@x.y> wrote:\n> Lunch?"),
            "Yes."
        );
        assert_eq!(
            own("Yes.\n\nOn Mon, 5 Oct 2026, Al <a@x.y> wrote:\nLunch?\n\nAl"),
            "Yes."
        );
        assert_eq!(
            own("Oui.\n\nLe lun. 5 oct. 2026, Al a écrit :\n> Midi ?"),
            "Oui."
        );
        assert_eq!(
            own("Ok\n\nFrom: Al\nSent: Monday\nTo: Me\nSubject: Lunch\n\nLunch?"),
            "Ok"
        );
        assert_eq!(own("Ok\n\n> Lunch?"), "Ok");
    }

    #[test]
    fn keeps_what_would_be_lost() {
        for text in [
            "On 5 Oct Al <a@x.y> wrote:\n> Lunch?\nYes.\n> Where?\nThere.",
            "See below.\n\nOn 5 Oct Al wrote:\n> Lunch?\nYes.\n> Where?\nThere.",
            "FYI\n\n---------- Forwarded message ---------\nFrom: Al\nDate: Mon\nSubject: x\n\nHi",
            "> only a quote",
            "On Monday I wrote:\nnothing with a date",
            "From: here\nto there",
        ] {
            assert_eq!(own(text), text);
        }
        let forwarded = "FYI\n\nFrom: Al\nSent: Monday\nTo: Me\nSubject: Lunch\n\nLunch?";
        assert_eq!(without_quote(forwarded, true), forwarded);
    }

    #[test]
    fn shortens_only_long_links() {
        let long = format!("https://click.example.com/{}", "a".repeat(200));
        assert_eq!(
            shorten_links(&format!("Go <{long}> or https://x.y/z http é")),
            "Go <https://click.example.com/…> or https://x.y/z http é"
        );
        assert_eq!(shorten_links("httpé http"), "httpé http");
    }

    #[test]
    fn tidies_padding() {
        assert_eq!(
            tidy("Hi \u{200c}\u{34f}\n\n\n\n\u{200b}\nthere\u{1b}[0m"),
            "Hi\n\nthere[0m"
        );
    }

    #[test]
    fn slices_on_characters() {
        assert_eq!(slice("héllo", 0, 2), Some(("hé", Some(3))));
        assert_eq!(slice("héllo", 3, 9), Some(("llo", None)));
        assert_eq!(slice("héllo", 2, 9), None);
        assert_eq!(slice("héllo", 99, 9), None);
    }

    #[test]
    fn decodes_text_only() {
        assert_eq!(
            decode(b"a,b", "application/octet-stream", "x.csv").as_deref(),
            Some("a,b")
        );
        assert_eq!(
            decode(b"caf\xe9", "text/plain", "x.txt").as_deref(),
            Some("café")
        );
        assert_eq!(
            decode(b"\xff\xfeh\0i\0", "text/plain", "x").as_deref(),
            Some("hi")
        );
        assert_eq!(
            decode(b"<p>Hi</p><script>x</script>", "text/html", "x").as_deref(),
            Some("Hi")
        );
        assert_eq!(decode(b"%PDF-1.4", "application/octet-stream", "x"), None);
        assert_eq!(decode(b"\x89PNG\0", "image/png", "x.png"), None);
        assert_eq!(decode(b"PK\x03\x04\xff", "application/zip", "x.zip"), None);
    }
}
