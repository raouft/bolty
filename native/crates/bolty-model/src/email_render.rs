//! Builds the HTML document a native web view shows for one message, so every platform
//! renders mail identically. Mirrors the Electron reader's rules:
//! plain text and "bare" HTML render in the app theme; designed HTML always renders on a light
//! canvas, like Gmail and Superhuman.

use std::cell::{Cell, RefCell};

use lol_html::html_content::{ContentType, Element};
use lol_html::{RewriteStrSettings, doctype, element, rewrite_str, text};
use serde::{Deserialize, Serialize};

use crate::gmail::{PART_CID_PREFIX, decode_html_entities};
use crate::label_colors::{MAIL_INK, MAIL_LINK};
use crate::trackers::{is_known_tracker, is_own_pixel, is_remote, tracker_name};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub enum Appearance {
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct RenderedEmail {
    pub document: String,
    /// The canvas the email ends up on, so surrounding chrome can blend with it.
    pub canvas: Appearance,
    /// Plain/bare mail sits transparently on the reader surface.
    pub plain: bool,
    /// Who would have learned that this was opened: a service or site per blocked tracker.
    #[serde(default)]
    pub trackers: Vec<String>,
}

fn on() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct RenderOptions {
    pub appearance: Appearance,
    /// URL prefix the host serves bundled fonts from, e.g. `bolty-asset://fonts/`.
    pub font_base_url: String,
    /// Leaves out the invisible images that report opens to the sender.
    #[serde(default = "on")]
    pub block_trackers: bool,
}

pub fn looks_like_html(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes
        .windows(2)
        .any(|w| w[0] == b'<' && (w[1].is_ascii_alphabetic() || w[1] == b'/'))
        && value.contains('>')
}

fn has_document_shell(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("<!doctype")
        || ["<html", "<head", "<body"].iter().any(|tag| {
            lower.match_indices(tag).any(|(i, _)| {
                // `<header>` isn't `<head>`.
                lower[i + tag.len()..].starts_with(|c: char| c.is_whitespace() || c == '>')
            })
        })
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Escapes a line of plain text, keeping its alignment and linking addresses in it.
fn linkify(line: &str) -> String {
    let mut out = String::with_capacity(line.len() + 16);
    let mut plain = 0;
    let mut i = 0;
    let mut boundary = true;
    while i < line.len() {
        let rest = &line[i..];
        if boundary && let Some((len, href)) = link_at(rest) {
            out.push_str(&escape_spaced(&line[plain..i]));
            let text = &rest[..len];
            out.push_str(&format!(
                "<a href=\"{}\">{}</a>",
                escape(&href),
                escape(text)
            ));
            i += len;
            plain = i;
            boundary = false;
            continue;
        }
        let c = rest.chars().next().unwrap_or(' ');
        boundary = !c.is_alphanumeric() && !matches!(c, '/' | '@' | '.' | '_' | '-' | '+' | '=');
        i += c.len_utf8();
    }
    out.push_str(&escape_spaced(&line[plain..]));
    out
}

/// Runs of spaces and tabs would collapse in HTML and break aligned text.
fn escape_spaced(text: &str) -> String {
    escape(text)
        .replace('\t', "&nbsp;&nbsp;&nbsp; ")
        .replace("  ", "&nbsp; ")
}

/// A web or email address starting at `rest`: its length and where it links.
fn link_at(rest: &str) -> Option<(usize, String)> {
    let starts = |prefix: &str| {
        rest.get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
    };
    let end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '“' | '”'))
        .unwrap_or(rest.len());
    if starts("https://") || starts("http://") || starts("www.") || starts("mailto:") {
        let url = trim_link(&rest[..end]);
        let bare = url.split_once(':').map_or(url, |(_, r)| r);
        if bare.trim_start_matches('/').len() < 4 {
            return None;
        }
        let href = if starts("www.") {
            format!("https://{url}")
        } else {
            url.to_string()
        };
        return Some((url.len(), href));
    }
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-');
    let at = rest.find(|c: char| !word(c)).filter(|at| *at > 0)?;
    let domain = rest[at..].strip_prefix('@')?;
    let domain_end = domain
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-')))
        .unwrap_or(domain.len());
    let domain = domain[..domain_end].trim_end_matches(['.', '-']);
    let (host, tld) = domain.rsplit_once('.')?;
    if host.is_empty() || tld.len() < 2 || !tld.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let len = at + 1 + domain.len();
    Some((len, format!("mailto:{}", &rest[..len])))
}

/// Punctuation after an address belongs to the sentence, unless it closes a bracket within it.
fn trim_link(url: &str) -> &str {
    let mut url = url;
    loop {
        let Some(last) = url.chars().last() else {
            return url;
        };
        let unbalanced =
            |open: char, close: char| url.matches(close).count() > url.matches(open).count();
        let drop = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '’' | '…' => true,
            ')' => unbalanced('(', ')'),
            ']' => unbalanced('[', ']'),
            '}' => unbalanced('{', '}'),
            _ => false,
        };
        if !drop {
            return url;
        }
        url = &url[..url.len() - last.len_utf8()];
    }
}

fn bullet(line: &str) -> Option<&str> {
    let t = line.trim_start();
    ["- ", "* ", "• ", "‣ ", "▪ "]
        .iter()
        .find_map(|p| t.strip_prefix(p))
}

fn ordered(line: &str) -> Option<(u32, &str)> {
    let t = line.trim_start();
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 3 {
        return None;
    }
    let rest = &t[digits.len()..];
    let rest = rest
        .strip_prefix(". ")
        .or_else(|| rest.strip_prefix(") "))?;
    Some((digits.parse().ok()?, rest))
}

const QUOTE_OPEN: &str = "<details class=\"bolty-quote\"><summary title=\"Show quoted text\">\u{b7}\u{b7}\u{b7}</summary>";
const QUOTE_CLOSE: &str = "</details>";

/// Where a reply's trailing `>` quote starts, including an "On … wrote:" line above it.
fn plain_quote_start(lines: &[&str]) -> Option<usize> {
    let quoted = |l: &str| l.trim_start().starts_with('>');
    let first = lines.iter().position(|l| quoted(l))?;
    if !lines[first..]
        .iter()
        .all(|l| l.trim().is_empty() || quoted(l))
    {
        return None;
    }
    let above = lines[..first].iter().rposition(|l| !l.trim().is_empty());
    Some(match above {
        Some(i) if lines[i].trim_end().ends_with("wrote:") => {
            if i > 0
                && !lines[i].trim_start().starts_with("On ")
                && lines[i - 1].trim_start().starts_with("On ")
            {
                i - 1
            } else {
                i
            }
        }
        // "Le lun. 12 oct. à 9:00, Alex a écrit :", in any language.
        Some(i)
            if i + 1 == first
                && lines[i].trim_end().ends_with(':')
                && lines[i].bytes().any(|b| b.is_ascii_digit()) =>
        {
            i
        }
        _ => first,
    })
}

/// Structures raw text into paragraphs and lists so plain mail reads like formatted mail; a
/// reply's trailing quote folds under a toggle.
pub fn plain_body(text: &str) -> String {
    let normalized: Vec<&str> = text.lines().map(str::trim_end).collect();
    let normalized = normalized.join("\n");
    // Not the first line's indent: it may align with the next one.
    let normalized = normalized.trim_matches('\n');
    if normalized.is_empty() {
        return "<div class=\"plain-body\"><p>No message body available.</p></div>".into();
    }
    let lines: Vec<&str> = normalized.split('\n').collect();
    let body = match plain_quote_start(&lines) {
        Some(0) | None => plain_blocks(normalized),
        Some(start) => {
            let quote: Vec<&str> = lines[start..]
                .iter()
                .map(|l| {
                    let t = l.trim_start();
                    t.strip_prefix("> ")
                        .or_else(|| t.strip_prefix('>'))
                        .unwrap_or(l)
                })
                .collect();
            format!(
                "{}{QUOTE_OPEN}<blockquote>{}</blockquote>{QUOTE_CLOSE}",
                plain_blocks(lines[..start].join("\n").trim()),
                plain_blocks(quote.join("\n").trim())
            )
        }
    };
    format!("<div class=\"plain-body\">{body}</div>")
}

pub(crate) fn plain_blocks(normalized: &str) -> String {
    let blocks: Vec<String> = normalized
        .split("\n\n")
        .filter(|b| !b.trim().is_empty())
        .map(|block| {
            let lines: Vec<&str> = block.split('\n').collect();
            if lines.iter().all(|l| bullet(l).is_some()) {
                let items: String = lines
                    .iter()
                    .map(|l| format!("<li>{}</li>", linkify(bullet(l).unwrap_or(l))))
                    .collect();
                return format!("<ul>{items}</ul>");
            }
            if lines.len() > 1 && lines.iter().all(|l| ordered(l).is_some()) {
                let start = ordered(lines[0]).map_or(1, |(n, _)| n);
                let items: String = lines
                    .iter()
                    .map(|l| format!("<li>{}</li>", linkify(ordered(l).map_or(*l, |(_, r)| r))))
                    .collect();
                return format!("<ol start=\"{start}\">{items}</ol>");
            }
            format!(
                "<p>{}</p>",
                lines
                    .iter()
                    .map(|l| linkify(l))
                    .collect::<Vec<_>>()
                    .join("<br />")
            )
        })
        .collect();
    blocks.join("")
}

#[derive(Clone, Copy, PartialEq)]
enum QuoteKind {
    Gmail,
    Other,
}

fn quote_kind(el: &Element) -> Option<QuoteKind> {
    let class = el.get_attribute("class").unwrap_or_default();
    let has = |name: &str| class.split_ascii_whitespace().any(|c| c == name);
    match el.tag_name().as_str() {
        "div" if has("gmail_quote") => Some(QuoteKind::Gmail),
        "div" if has("yahoo_quoted") => Some(QuoteKind::Other),
        "blockquote"
            if el
                .get_attribute("type")
                .is_some_and(|t| t.eq_ignore_ascii_case("cite")) =>
        {
            Some(QuoteKind::Other)
        }
        _ => None,
    }
}

/// Folds quoted earlier messages under a toggle, like Gmail's "Show trimmed content".
/// Gmail wraps forwards in `gmail_quote` too; only ones holding a reply's blockquote fold.
fn fold_quotes(html: &str) -> String {
    use std::rc::Rc;
    let selector = "div.gmail_quote, div.yahoo_quoted, blockquote";
    // Pass 1: which outermost quote containers to fold, in document order.
    let fold: Rc<RefCell<Vec<bool>>> = Rc::default();
    let depth: Rc<Cell<u32>> = Rc::default();
    let kind: Rc<Cell<Option<QuoteKind>>> = Rc::default();
    let scan = rewrite_str(
        html,
        RewriteStrSettings::new()
            .with_enable_esi_tags(false)
            .append_element_content_handler(element!(selector, |el| {
                let this = quote_kind(el);
                if depth.get() > 0 {
                    if kind.get() == Some(QuoteKind::Gmail)
                        && el.tag_name() == "blockquote"
                        && let Some(last) = fold.borrow_mut().last_mut()
                    {
                        *last = true;
                    }
                    if this.is_none() {
                        return Ok(());
                    }
                } else if let Some(k) = this {
                    kind.set(Some(k));
                    fold.borrow_mut().push(k == QuoteKind::Other);
                } else {
                    return Ok(());
                }
                depth.set(depth.get() + 1);
                let depth = depth.clone();
                if let Some(handlers) = el.end_tag_handlers() {
                    handlers.push(Box::new(move |_| {
                        depth.set(depth.get().saturating_sub(1));
                        Ok(())
                    }));
                }
                Ok(())
            })),
    );
    if scan.is_err() || !fold.borrow().contains(&true) {
        return html.to_string();
    }
    // Pass 2: wrap them.
    let fold = fold.borrow().clone();
    let index: Rc<Cell<usize>> = Rc::default();
    let depth: Rc<Cell<u32>> = Rc::default();
    rewrite_str(
        html,
        RewriteStrSettings::new()
            .with_enable_esi_tags(false)
            .append_element_content_handler(element!(selector, |el| {
                if quote_kind(el).is_none() {
                    return Ok(());
                }
                let outermost = depth.get() == 0;
                let wrap = outermost && fold.get(index.get()).copied().unwrap_or(false);
                if outermost {
                    index.set(index.get() + 1);
                }
                if wrap {
                    el.before(QUOTE_OPEN, ContentType::Html);
                }
                depth.set(depth.get() + 1);
                let depth = depth.clone();
                if let Some(handlers) = el.end_tag_handlers() {
                    handlers.push(Box::new(move |end| {
                        depth.set(depth.get().saturating_sub(1));
                        if wrap {
                            end.after(QUOTE_CLOSE, ContentType::Html);
                        }
                        Ok(())
                    }));
                }
                Ok(())
            })),
    )
    .unwrap_or_else(|_| html.to_string())
}

struct Sanitized {
    trackers: Vec<String>,
    html: String,
    bare: bool,
    /// Body-inner markup with sender CSS removed, used when the email is bare.
    bare_inner: String,
}

fn upgrade_url(value: &str) -> String {
    if let Some(rest) = value.strip_prefix("http://") {
        format!("https://{rest}")
    } else if let Some(rest) = value.strip_prefix("//") {
        format!("https://{rest}")
    } else {
        value.to_string()
    }
}

/// Rewrites each `url(…)` in CSS, from a `<style>` or an attribute (where quotes are entities).
fn rewrite_css_urls(css: &str, mut rewrite: impl FnMut(&str) -> String) -> String {
    let lower = css.to_ascii_lowercase();
    let mut out = String::with_capacity(css.len());
    let mut pos = 0;
    while let Some(i) = lower[pos..].find("url(") {
        let open = pos + i + 4;
        out.push_str(&css[pos..open]);
        let tail = &css[open..];
        let trimmed = tail.trim_start();
        let quote = ["\"", "'", "&quot;", "&#39;", "&#x27;", "&apos;"]
            .into_iter()
            .find(|q| trimmed.starts_with(q))
            .unwrap_or("");
        let url = &trimmed[quote.len()..];
        let end = match quote {
            "" => url.find(')'),
            quote => url.find(quote),
        }
        .unwrap_or(url.len());
        out.push_str(quote);
        out.push_str(&rewrite(&url[..end]));
        pos = css.len() - url.len() + end;
    }
    out.push_str(&css[pos..]);
    out
}

/// Upgrades a `srcset`'s URLs. They may hold commas (image CDNs, `data:`), so a candidate ends at
/// a comma only after its descriptor or right behind the URL.
fn upgrade_srcset(value: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut rest = value;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if rest.is_empty() {
            return out.join(", ");
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let url = &rest[..end];
        rest = &rest[end..];
        let bare = url.trim_end_matches(',');
        if bare.len() < url.len() {
            out.push(upgrade_url(bare));
            continue;
        }
        let end = rest.find(',').unwrap_or(rest.len());
        let descriptor = rest[..end].trim();
        rest = &rest[end..];
        out.push(
            format!("{} {descriptor}", upgrade_url(url))
                .trim_end()
                .to_string(),
        );
    }
}

/// `vh` in mail means the reader's height, which follows the content: the two would grow each
/// other. Pins viewport-relative heights to a common window instead.
fn pin_viewport_units(css: &str) -> String {
    const PX_PER_VH: f64 = 8.0;
    let lower = css.to_ascii_lowercase();
    if !lower.contains("vh") && !lower.contains("vmax") {
        return css.to_string();
    }
    let mut out = String::with_capacity(css.len());
    let bytes = lower.as_bytes();
    let mut pos = 0;
    let mut i = 0;
    while i < bytes.len() {
        let starts = (bytes[i].is_ascii_digit()
            || (bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)))
            && (i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric() || b"-_#%.".contains(&bytes[i - 1])));
        if !starts {
            i += 1;
            continue;
        }
        let end = i + bytes[i..]
            .iter()
            .take_while(|b| b.is_ascii_digit() || **b == b'.')
            .count();
        let unit = ["vh", "svh", "lvh", "dvh", "vmax"].into_iter().find(|u| {
            lower[end..].starts_with(u)
                && !bytes
                    .get(end + u.len())
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'-')
        });
        if let (Some(unit), Ok(n)) = (unit, lower[i..end].parse::<f64>()) {
            out.push_str(&css[pos..i]);
            out.push_str(&format!("{}px", n * PX_PER_VH));
            pos = end + unit.len();
            i = pos;
        } else {
            i = end;
        }
    }
    out.push_str(&css[pos..]);
    out
}

/// Whether a link may leave the reader. Mail can name any app's URL scheme; only ones a sender
/// has an ordinary reason to use open.
fn safe_href(value: &str) -> Option<String> {
    let decoded = decode_html_entities(value);
    let clean: String = decoded
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string();
    if clean.is_empty() || clean.starts_with('#') {
        return Some(value.to_string());
    }
    if clean.starts_with("//") {
        return Some(format!("https:{}", value.trim()));
    }
    let scheme = clean
        .split(['/', '?', '#'])
        .next()
        .and_then(|head| head.split_once(':'))
        .map(|(scheme, _)| scheme.to_ascii_lowercase());
    match scheme.as_deref() {
        Some(
            "http" | "https" | "mailto" | "tel" | "sms" | "facetime" | "facetime-audio" | "webcal"
            | "ftp" | "maps" | "geo" | "whatsapp" | "zoommtg" | "zoomus" | "msteams" | "slack",
        ) => Some(value.trim().to_string()),
        // "example.com:8080/x" and "example.com/x" were meant as web addresses.
        Some(host) if host.contains('.') => Some(format!("https://{}", value.trim())),
        Some(_) => None,
        None => clean
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|host| host.contains('.') && !host.starts_with('.'))
            .then(|| format!("https://{}", value.trim())),
    }
}

fn style_of(el: &Element) -> String {
    el.get_attribute("style")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .replace([' ', '\n', '\t'], "")
}

/// A length in a compacted style, e.g. `width:1px`.
fn style_px(style: &str, property: &str) -> Option<f32> {
    style.split(';').find_map(|decl| {
        let (name, value) = decl.split_once(':')?;
        let value = value.trim_end_matches("!important").trim_end_matches("px");
        (name == property).then(|| value.parse().ok())?
    })
}

fn is_hidden(style: &str) -> bool {
    style.contains("display:none")
        || style.contains("visibility:hidden")
        || style
            .split(';')
            .any(|d| matches!(d, "opacity:0" | "opacity:0.0" | "opacity:0!important"))
}

/// The width and height an element asks for, in pixels.
fn size_of(el: &Element) -> (Option<f32>, Option<f32>) {
    let style = style_of(el);
    let size = |name: &str| {
        style_px(&style, name).or_else(|| {
            let value = el.get_attribute(name)?;
            value.trim().trim_end_matches("px").parse::<f32>().ok()
        })
    };
    (size("width"), size("height"))
}

fn within(size: Option<f32>, max: f32) -> bool {
    size.is_some_and(|size| size <= max)
}

/// Takes no visible room, so it says nothing about how the mail is designed.
fn is_invisible_image(el: &Element) -> bool {
    let style = style_of(el);
    let (width, height) = size_of(el);
    is_hidden(&style) || within(width, 2.0) || within(height, 2.0)
}

/// An image nobody can see, fetched from a server that then knows the mail was opened.
fn tracker(el: &Element) -> Option<String> {
    let src = decode_html_entities(&el.get_attribute("src")?);
    let src = src.trim();
    if !is_remote(src) {
        return None;
    }
    (is_known_tracker(src) || is_unseen(el)).then(|| tracker_name(src))
}

/// Drawn at a size or in a way no reader would notice.
fn is_unseen(el: &Element) -> bool {
    let style = style_of(el);
    let (width, height) = size_of(el);
    // A 1px-wide image with a real height is a spacer; it holds the layout up.
    let pixel = (within(width, 3.0) && within(height, 3.0))
        || (within(width, 0.0) || within(height, 0.0))
        || (within(width, 1.0) && height.is_none())
        || (within(height, 1.0) && width.is_none());
    // Hidden with a class: a phone or desktop variant the stylesheet turns on.
    let hidden = is_hidden(&style) && el.get_attribute("class").is_none();
    pixel || hidden
}

fn style_sets_color(style: &str) -> bool {
    let s = style.to_ascii_lowercase();
    s.split(';').any(|decl| {
        let Some((prop, value)) = decl.split_once(':') else {
            return false;
        };
        let (prop, value) = (prop.trim(), value.trim());
        prop == "color"
            || ((prop == "background" || prop == "background-color")
                && !matches!(
                    value,
                    "transparent" | "none" | "inherit" | "initial" | "unset"
                ))
    })
}

fn css_sets_color(css: &str) -> bool {
    let c = css.to_ascii_lowercase();
    c.contains("background:") || c.contains("background-color:") || {
        let bytes = c.as_bytes();
        c.match_indices("color:")
            .any(|(i, _)| i == 0 || bytes[i - 1] != b'-')
    }
}

/// Whether a CSS or `bgcolor` colour is dark enough that the mail's text must be light.
fn is_dark_colour(value: &str) -> bool {
    let v = value.trim().to_ascii_lowercase();
    let v = v.trim_end_matches("!important").trim();
    let rgb: Vec<f32> = if let Some(hex) = v.strip_prefix('#') {
        let digit = |i: usize, n: usize| {
            let part = hex.get(i * n..i * n + n)?;
            let value = u8::from_str_radix(part, 16).ok()?;
            Some(f32::from(if n == 1 { value * 17 } else { value }))
        };
        let n = if hex.len() < 6 { 1 } else { 2 };
        (0..3).filter_map(|i| digit(i, n)).collect()
    } else if let Some(args) = v
        .strip_prefix("rgba(")
        .or_else(|| v.strip_prefix("rgb("))
        .and_then(|a| a.strip_suffix(')'))
    {
        let parts: Vec<f32> = args
            .split([',', ' ', '/'])
            .filter(|p| !p.is_empty())
            .filter_map(|p| p.parse().ok())
            .collect();
        if parts.get(3).is_some_and(|alpha| *alpha < 0.5) {
            return false;
        }
        parts.into_iter().take(3).collect()
    } else {
        return v == "black";
    };
    matches!(rgb[..], [r, g, b] if 0.299 * r + 0.587 * g + 0.114 * b < 90.0)
}

/// The page colour set on `<body>` itself, when it's a dark one.
fn dark_page(style: Option<&str>, bgcolor: Option<&str>) -> Option<String> {
    let from_style = style.and_then(|s| {
        s.split(';').rev().find_map(|decl| {
            let (prop, value) = decl.split_once(':')?;
            matches!(
                prop.trim().to_ascii_lowercase().as_str(),
                "background" | "background-color"
            )
            .then(|| value.trim().to_string())
        })
    });
    from_style
        .or_else(|| bgcolor.map(|c| c.trim().to_string()))
        .filter(|c| is_dark_colour(c))
        .map(|c| c.trim_end_matches("!important").trim().to_string())
}

/// Removes `@media (prefers-color-scheme: dark)` blocks; the reader applies its own dark treatment.
fn strip_dark_media(css: &str) -> String {
    let lower = css.to_ascii_lowercase();
    let mut out = String::with_capacity(css.len());
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find("@media") {
        let start = pos + rel;
        let Some(open_rel) = lower[start..].find('{') else {
            break;
        };
        let open = start + open_rel;
        let prelude = lower[start..open].replace(' ', "");
        if !prelude.contains("prefers-color-scheme:dark") {
            out.push_str(&css[pos..=open]);
            pos = open + 1;
            continue;
        }
        let mut depth = 0usize;
        let mut end = css.len();
        for (i, b) in css.as_bytes()[open..].iter().enumerate() {
            match b {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        out.push_str(&css[pos..start]);
        pos = end;
    }
    out.push_str(&css[pos..]);
    out
}

/// Strips active content, upgrades insecure URLs, and decides whether the HTML is "bare".
fn sanitize(html: &str, block_trackers: bool) -> Sanitized {
    let html = &fold_quotes(html);
    let trackers: RefCell<Vec<String>> = RefCell::default();
    let found = |name: String| {
        let mut trackers = trackers.borrow_mut();
        if !trackers.contains(&name) {
            trackers.push(name);
        }
    };
    let clean_css = |css: &str, unseen: bool| {
        let css = rewrite_css_urls(css, |url| {
            let decoded = decode_html_entities(url);
            if block_trackers && (is_known_tracker(&decoded) || (unseen && is_remote(&decoded))) {
                found(tracker_name(&decoded));
                return "data:,".into();
            }
            upgrade_url(url)
        });
        pin_viewport_units(&css)
    };
    let bare = Cell::new(true);
    // Folded quotes don't decide styling: a short reply to a newsletter still reads as plain text.
    let in_quote: std::rc::Rc<Cell<u32>> = std::rc::Rc::default();
    let quoted = in_quote.clone();
    let outside_quote = move || quoted.get() == 0;
    let styles_quoted = in_quote.clone();
    let style_buf = RefCell::new(String::new());
    let result = rewrite_str(
        html,
        RewriteStrSettings::new()
            .with_enable_esi_tags(false)
            .append_document_content_handler(doctype!(|d| {
                d.remove();
                Ok(())
            }))
            .append_element_content_handler(text!("style", |t| {
                style_buf.borrow_mut().push_str(t.as_str());
                if t.last_in_text_node() {
                    let mut css = clean_css(&strip_dark_media(&style_buf.borrow()), false);
                    // Quoted mail styles itself, not the reply above it.
                    if styles_quoted.get() > 0 {
                        css = format!("@scope (details.bolty-quote) {{{css}}}");
                    } else if css_sets_color(&css) {
                        bare.set(false);
                    }
                    t.replace(&css, ContentType::Html);
                    style_buf.borrow_mut().clear();
                } else {
                    t.remove();
                }
                Ok(())
            }))
            .append_element_content_handler(element!("details.bolty-quote", |el| {
                in_quote.set(in_quote.get() + 1);
                let in_quote = in_quote.clone();
                if let Some(handlers) = el.end_tag_handlers() {
                    let close: lol_html::EndTagHandler<'static> = Box::new(move |_| {
                        in_quote.set(in_quote.get().saturating_sub(1));
                        Ok(())
                    });
                    handlers.push(close);
                }
                Ok(())
            }))
            .append_element_content_handler(element!(
                "script, iframe, embed, link, meta, base, frame",
                |el| {
                    el.remove();
                    Ok(())
                }
            ))
            // What's inside these is mail like the rest (a form's fields, an object's fallback).
            .append_element_content_handler(element!("form, object, frameset, noframes", |el| {
                el.remove_and_keep_content();
                Ok(())
            }))
            .append_element_content_handler(element!("*", |el| {
                let (width, height) = size_of(el);
                let unseen = within(width, 3.0) && within(height, 3.0);
                if let Some(style) = el.get_attribute("style") {
                    let clean = clean_css(&style, unseen);
                    if clean != style {
                        let _ = el.set_attribute("style", &clean);
                    }
                }
                if let Some(srcset) = el.get_attribute("srcset") {
                    let _ = el.set_attribute("srcset", &upgrade_srcset(&srcset));
                }
                let names: Vec<String> = el.attributes().iter().map(|a| a.name()).collect();
                for name in names {
                    let lower = name.to_ascii_lowercase();
                    if lower.starts_with("on")
                        || matches!(
                            lower.as_str(),
                            "srcdoc" | "formaction" | "autofocus" | "loading" | "ping"
                        )
                    {
                        el.remove_attribute(&name);
                    } else if matches!(lower.as_str(), "href" | "xlink:href")
                        && let Some(v) = el.get_attribute(&name)
                    {
                        match safe_href(&v) {
                            Some(href) if href == v => {}
                            Some(href) => {
                                let _ = el.set_attribute(&name, &href);
                            }
                            None => el.remove_attribute(&name),
                        }
                    } else if matches!(lower.as_str(), "src" | "background" | "poster")
                        && let Some(v) = el.get_attribute(&name)
                    {
                        let decoded = decode_html_entities(&v);
                        if lower == "background"
                            && block_trackers
                            && (is_known_tracker(&decoded) || (unseen && is_remote(&decoded)))
                        {
                            found(tracker_name(&decoded));
                            el.remove_attribute("background");
                        } else {
                            let upgraded = upgrade_url(v.trim());
                            if upgraded != v {
                                let _ = el.set_attribute(&name, &upgraded);
                            }
                        }
                    }
                }
                if outside_quote()
                    && (el.get_attribute("bgcolor").is_some()
                        || el.get_attribute("background").is_some()
                        || (el.get_attribute("color").is_some() && el.tag_name() == "font")
                        || el
                            .get_attribute("style")
                            .is_some_and(|s| style_sets_color(&s)))
                {
                    bare.set(false);
                }
                Ok(())
            }))
            .append_element_content_handler(element!("body", |el| {
                // Pages are shown on white, which would hide the light text of a dark one.
                let style = el.get_attribute("style");
                let bgcolor = el.get_attribute("bgcolor");
                if let Some(page) = dark_page(style.as_deref(), bgcolor.as_deref()) {
                    let style = style.unwrap_or_default();
                    let _ = el.set_attribute(
                        "style",
                        &format!("{style};background-color:{page} !important"),
                    );
                }
                Ok(())
            }))
            .append_element_content_handler(element!("table", |_| {
                if outside_quote() {
                    bare.set(false);
                }
                Ok(())
            }))
            .append_element_content_handler(element!("img", |el| {
                let src = el.get_attribute("src").unwrap_or_default();
                if is_own_pixel(&src) {
                    el.remove();
                    return Ok(());
                }
                if block_trackers && let Some(name) = tracker(el) {
                    found(name);
                    el.remove();
                    return Ok(());
                }
                // A photo in plain mail doesn't make it a designed one.
                let photo = src
                    .strip_prefix("cid:")
                    .is_some_and(|cid| cid.starts_with(PART_CID_PREFIX));
                if outside_quote() && !photo && !is_invisible_image(el) {
                    bare.set(false);
                }
                Ok(())
            })),
    )
    .unwrap_or_else(|_| escape(html));

    // Second pass: the bare variant (body inner, no <style>).
    let bare_inner = rewrite_str(
        &result,
        RewriteStrSettings::new()
            .with_enable_esi_tags(false)
            .append_element_content_handler(element!("style, title, head", |el| {
                el.remove();
                Ok(())
            }))
            .append_element_content_handler(element!("html, body", |el| {
                el.remove_and_keep_content();
                Ok(())
            })),
    )
    .unwrap_or_default();

    Sanitized {
        trackers: trackers.take(),
        html: result,
        bare: bare.get(),
        bare_inner,
    }
}

struct Head {
    scheme: Appearance,
    transparent: bool,
}

fn head_markup(head: &Head, app: Appearance, font_base: &str) -> String {
    let dark = head.scheme == Appearance::Dark;
    // The card a message sits on is white on a light canvas and `bg-2` on a dark one; plain mail blends into it.
    let background = match (dark, head.transparent) {
        (false, _) => "#ffffff",
        (true, true) => "#2a2d32",
        (true, false) => "#171717",
    };
    let foreground = MAIL_INK[usize::from(dark)];
    let link = MAIL_LINK[usize::from(dark)];
    let marker = if dark { "#9a9a9a" } else { "#8a8a8a" };
    let (chip, chip_hover, chip_active) = if dark {
        (
            "rgba(255, 255, 255, .08)",
            "rgba(255, 255, 255, .16)",
            "rgba(255, 255, 255, .22)",
        )
    } else {
        (
            "rgba(0, 0, 0, .06)",
            "rgba(0, 0, 0, .11)",
            "rgba(0, 0, 0, .16)",
        )
    };
    let fonts: String = [("Regular", "normal", 400), ("RegularItalic", "italic", 400), ("Medium", "normal", 500), ("MediumItalic", "italic", 500), ("Semibold", "normal", 600), ("Bold", "normal", 700)]
        .iter()
        .map(|(file, style, weight)| {
            format!("@font-face {{ font-family: \"Calibre\"; src: url(\"{font_base}Calibre-{file}.otf\") format(\"opentype\"); font-style: {style}; font-weight: {weight}; }}\n")
        })
        .collect();
    let _ = app;
    format!(
        r#"<meta charset="utf-8" />
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data: blob: https: cid:; media-src data: blob: https:; style-src 'unsafe-inline'; font-src {font_base} data: https:;" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<base target="_blank" />
<style>
{fonts}
:root {{ color-scheme: {scheme}; --email-font-family: "Calibre", -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, "Apple Color Emoji", "Segoe UI Emoji", sans-serif; }}
html, body {{ margin: 0; padding: 0; background-color: {background} !important; color: {foreground}; overflow: hidden; font-family: var(--email-font-family); line-height: 1.5; -webkit-font-smoothing: antialiased; text-rendering: optimizeLegibility; -webkit-text-size-adjust: 100%; }}
html, body {{ height: auto !important; min-height: 0 !important; }}
body {{ overflow-wrap: anywhere; }}
/* `anywhere` lets a column shrink to one letter, so cells use it only when the mail wouldn't fit (`fitToWidth`). */
body:not([data-bolty-wrap]) :is(td, th) {{ overflow-wrap: break-word; }}
/* Keeps a long word in an inline block inside a fixed-width cell; columns are sized as if this weren't here. */
:where(td, th) :where(span, a) {{ max-width: 100%; }}
pre {{ margin: 0; white-space: pre-wrap; }}
img, video {{ max-width: 100%; }}
:where(img:not([width="1"]):not([height="1"]), video) {{ height: auto; }}
table {{ max-width: 100%; }}
/* The composers write in this look: BodyField.svelte `.rich-body`, `BoltyFont.message` and `indentList` on the Mac. */
.plain-body {{ overflow-wrap: break-word; word-break: break-word; font-size: 16px; line-height: 1.6; }}
.plain-body p, .plain-body ul, .plain-body ol {{ margin: 0 0 14px; }}
.plain-body > :last-child {{ margin-bottom: 0; }}
.plain-body ul, .plain-body ol {{ padding-left: 22px; }}
.plain-body :is(ul, ol) :is(ul, ol) {{ margin-bottom: 0; }}
.plain-body li {{ margin: 4px 0; }}
.plain-body li::marker {{ color: {marker}; }}
.plain-body a {{ color: {link}; text-decoration: underline; text-underline-offset: 2px; }}
.plain-body blockquote {{ margin: 0 0 14px; padding-left: 12px; border-left: 2px solid {marker}; opacity: .8; }}
details.bolty-quote {{ margin: 10px 0 0; }}
/* Long threads quote quotes of quotes; past a few levels, each step in only narrows the text. */
blockquote blockquote blockquote blockquote blockquote blockquote {{ margin-left: 0 !important; margin-right: 0 !important; padding-left: 0 !important; padding-right: 0 !important; border-left: 0 !important; }}
details.bolty-quote > summary {{ display: inline-block; list-style: none; cursor: pointer; user-select: none; padding: 0 7px; border-radius: 5px; background: {chip}; color: {marker}; font: 600 13px/16px var(--email-font-family); letter-spacing: 1.5px; transition: background-color .12s, color .12s; }}
details.bolty-quote > summary:hover {{ background: {chip_hover}; color: {foreground}; }}
details.bolty-quote > summary:active {{ background: {chip_active}; }}
details.bolty-quote[open] > summary {{ background: {chip_active}; color: {foreground}; }}
details.bolty-quote > summary:focus-visible {{ outline: 2px solid {link}; outline-offset: 2px; }}
details.bolty-quote > summary::-webkit-details-marker {{ display: none; }}
@media (prefers-reduced-motion: reduce) {{ details.bolty-quote > summary {{ transition: none; }} }}
details.bolty-quote[open] > summary {{ margin-bottom: 10px; }}
{quote_theme}</style>"#,
        scheme = if dark { "dark" } else { "light" },
        // A plain reply can quote designed mail whose inline colours assume a white page.
        quote_theme = if head.transparent {
            format!(
                ".plain-body details.bolty-quote * {{ color: inherit !important; background-color: transparent !important; }}\n.plain-body details.bolty-quote a {{ color: {link} !important; }}\n"
            )
        } else {
            String::new()
        },
    )
}

fn document(body: &str, as_document: bool, head: &Head, options: &RenderOptions) -> String {
    let head_html = head_markup(head, options.appearance, &options.font_base_url);
    let trimmed = body.trim();
    if !as_document {
        return format!(
            "<!doctype html>\n<html><head>{head_html}</head><body>{trimmed}</body></html>"
        );
    }
    // Ours comes first and complete, wherever the sender's own <head> is: the content policy only
    // counts inside the real one. Parsers fold the sender's <html>, <head> and <body> into these.
    // No doctype but ours: legacy ones trigger quirks mode, where `height: 100%` tables track the
    // viewport and break height measurement. Gmail renders in standards mode too.
    format!("<!doctype html>\n<html><head>{head_html}</head>{trimmed}")
}

/// Mail quoted inside a reply or forward: its own page shell, trackers and scripts stay behind.
pub fn quotable_html(html: &str) -> String {
    let rewritten = rewrite_str(
        html,
        RewriteStrSettings::new()
            .with_enable_esi_tags(false)
            .append_document_content_handler(doctype!(|d| {
                d.remove();
                Ok(())
            }))
            .append_element_content_handler(element!("title, meta, link, base, script", |el| {
                el.remove();
                Ok(())
            }))
            .append_element_content_handler(element!("html, head", |el| {
                el.remove_and_keep_content();
                Ok(())
            }))
            .append_element_content_handler(element!("body", |el| {
                // Keeps the page's own colours and direction on the quoted part only.
                el.set_tag_name("div")?;
                if let Some(color) = el.get_attribute("bgcolor") {
                    let style = el.get_attribute("style").unwrap_or_default();
                    el.set_attribute("style", &format!("background-color:{color};{style}"))?;
                }
                Ok(())
            }))
            .append_element_content_handler(element!("img", |el| {
                let own = el.get_attribute("src").is_some_and(|s| is_own_pixel(&s));
                if own || tracker(el).is_some() {
                    el.remove();
                }
                Ok(())
            })),
    );
    rewritten.unwrap_or_else(|_| html.to_string())
}

pub fn render_email(
    html: &str,
    text: &str,
    has_html: bool,
    options: &RenderOptions,
) -> RenderedEmail {
    let app = options.appearance;
    let plain = |body: String, trackers: Vec<String>| RenderedEmail {
        document: document(
            &body,
            false,
            &Head {
                scheme: app,
                transparent: true,
            },
            options,
        ),
        canvas: app,
        plain: true,
        trackers,
    };

    if !has_html || html.trim().is_empty() {
        return plain(plain_body(text), vec![]);
    }
    let sanitized = sanitize(html, options.block_trackers);
    if !looks_like_html(&sanitized.html) {
        return plain(
            plain_body(&decode_html_entities(&sanitized.html)),
            sanitized.trackers,
        );
    }
    if sanitized.bare && !sanitized.bare_inner.trim().is_empty() {
        return plain(
            format!("<div class=\"plain-body\">{}</div>", sanitized.bare_inner),
            sanitized.trackers,
        );
    }
    let head = Head {
        scheme: Appearance::Light,
        transparent: false,
    };
    RenderedEmail {
        document: document(&sanitized.html, has_document_shell(html), &head, options),
        canvas: Appearance::Light,
        plain: false,
        trackers: sanitized.trackers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(appearance: Appearance) -> RenderOptions {
        RenderOptions {
            appearance,
            font_base_url: "bolty-asset://fonts/".into(),
            block_trackers: true,
        }
    }

    #[test]
    fn gmail_reply_quote_folds_but_forward_stays_open() {
        let reply = fold_quotes(
            "<div>Done!</div><div class=\"gmail_quote gmail_quote_container\"><div class=\"gmail_attr\">On Mon, A wrote:</div><blockquote class=\"gmail_quote\">old<div class=\"gmail_quote\"><blockquote>older</blockquote></div></blockquote></div><p>after</p>",
        );
        assert_eq!(
            reply,
            format!(
                "<div>Done!</div>{QUOTE_OPEN}<div class=\"gmail_quote gmail_quote_container\"><div class=\"gmail_attr\">On Mon, A wrote:</div><blockquote class=\"gmail_quote\">old<div class=\"gmail_quote\"><blockquote>older</blockquote></div></blockquote></div>{QUOTE_CLOSE}<p>after</p>"
            )
        );
        let forward = "<div>FYI</div><div class=\"gmail_quote\"><div class=\"gmail_attr\">---------- Forwarded message ---------</div><div>body</div></div>";
        assert_eq!(fold_quotes(forward), forward);
    }

    #[test]
    fn short_reply_reads_as_plain_despite_a_styled_quote() {
        let r = render_email(
            "<div dir=\"ltr\">Done!</div><div class=\"gmail_quote\"><blockquote class=\"gmail_quote\"><table><tr><td style=\"color:red\"><img src=\"https://x.com/logo.png\" width=\"600\"></td></tr></table></blockquote></div>",
            "",
            true,
            &opts(Appearance::Dark),
        );
        assert!(r.plain);
        assert!(r.document.contains("bolty-quote"));
    }

    #[test]
    fn a_quoted_style_sheet_leaves_the_reply_alone() {
        let quote = "<div class=\"gmail_quote\"><div>On Mon, A wrote:</div><blockquote><style>p { margin: 0 } body { color: #000 }</style><p>old</p></blockquote></div>";
        let r = render_email(
            &format!("<p>Hi</p><p>Thanks</p>{quote}"),
            "",
            true,
            &opts(Appearance::Dark),
        );
        assert!(r.plain);
        assert_eq!(r.canvas, Appearance::Dark);
        let r = render_email(
            &format!("<p style=\"color:red\">Hi</p>{quote}"),
            "",
            true,
            &opts(Appearance::Dark),
        );
        assert!(!r.plain);
        assert!(
            r.document
                .contains("<style>@scope (details.bolty-quote) {p { margin: 0 }")
        );
    }

    #[test]
    fn quoted_mail_in_a_plain_reply_takes_the_app_theme() {
        let html = "<div dir=\"ltr\">Sure</div><div class=\"gmail_quote\"><blockquote class=\"gmail_quote\"><p style=\"color:#222\">Thanks</p></blockquote></div>";
        let r = render_email(html, "", true, &opts(Appearance::Dark));
        assert!(r.plain);
        assert!(
            r.document
                .contains("details.bolty-quote * { color: inherit !important")
        );
    }

    #[test]
    fn a_dark_page_keeps_its_colour_and_a_light_one_goes_white() {
        let page = |body: &str| {
            let html =
                format!("<html><body {body}><table><tr><td>x</td></tr></table></body></html>");
            render_email(&html, "", true, &opts(Appearance::Dark)).document
        };
        assert!(
            page("style=\"color:#fff;background-color:rgb(18, 20, 27)\"")
                .contains("background-color:rgb(18, 20, 27) !important")
        );
        assert!(page("bgcolor=\"#000\"").contains("background-color:#000 !important"));
        for light in [
            "bgcolor=\"#f4f4f4\"",
            "style=\"background:rgba(0,0,0,.05)\"",
        ] {
            assert!(!page(light).contains("!important\""), "{light}");
        }
    }

    #[test]
    fn apple_mail_cite_folds() {
        let html = fold_quotes("<p>Hi</p><blockquote type=\"cite\">old</blockquote>");
        assert_eq!(
            html,
            format!("<p>Hi</p>{QUOTE_OPEN}<blockquote type=\"cite\">old</blockquote>{QUOTE_CLOSE}")
        );
    }

    #[test]
    fn plain_reply_folds_attribution_and_quote() {
        let body =
            plain_body("Sounds good.\n\nOn Mon, Oct 12, Alex wrote:\n> Can you check?\n> Thanks");
        assert_eq!(
            body,
            format!(
                "<div class=\"plain-body\"><p>Sounds good.</p>{QUOTE_OPEN}<blockquote><p>On Mon, Oct 12, Alex wrote:<br />Can you check?<br />Thanks</p></blockquote>{QUOTE_CLOSE}</div>"
            )
        );
        let inline = "> a\nreply\n> b";
        assert!(!plain_body(inline).contains("bolty-quote"));
    }

    #[test]
    fn plain_text_becomes_paragraphs_lists_and_links() {
        let body = plain_body(
            "Hi there\nsecond line\n\n- one\n- two\n\n1. a\n2. b\n\nSee https://x.com/a.",
        );
        assert!(body.contains("<p>Hi there<br />second line</p>"));
        assert!(body.contains("<ul><li>one</li><li>two</li></ul>"));
        assert!(body.contains("<ol start=\"1\"><li>a</li><li>b</li></ol>"));
        assert!(body.contains("<a href=\"https://x.com/a\">https://x.com/a</a>."));
    }

    #[test]
    fn bare_html_uses_app_theme_and_drops_sender_css() {
        let r = render_email(
            "<style>* { font-family: Papyrus }</style><p>Hello <b>you</b></p><img src=\"t.gif\" width=\"1\">",
            "",
            true,
            &opts(Appearance::Dark),
        );
        assert!(r.plain);
        assert_eq!(r.canvas, Appearance::Dark);
        assert!(
            r.document
                .contains("<div class=\"plain-body\"><p>Hello <b>you</b></p>")
        );
        assert!(!r.document.contains("Papyrus"));
    }

    #[test]
    fn links_open_outside_the_frame() {
        for html in [
            "<p><a href=\"https://x.com\">x</a></p>",
            "<html><head></head><body><a href=\"https://x.com\">x</a></body></html>",
        ] {
            let doc = render_email(html, "", true, &opts(Appearance::Light)).document;
            assert!(doc.contains("<base target=\"_blank\" />"), "{doc}");
        }
    }

    #[test]
    fn legacy_doctypes_render_in_standards_mode() {
        let html = r#"<!DOCTYPE html PUBLIC "-//W3C//DTD HTML 4.0 Transitional//EN" "http://www.w3.org/TR/REC-html40/loose.dtd"><html><body><table style="height:100%"><tr><td>Hi</td></tr></table></body></html>"#;
        let doc = render_email(html, "", true, &opts(Appearance::Light)).document;
        assert!(doc.starts_with("<!doctype html>\n<html>"));
        assert_eq!(doc.to_ascii_lowercase().matches("<!doctype").count(), 1);
    }

    #[test]
    fn upgrades_insecure_urls_in_css_and_srcset() {
        assert_eq!(
            rewrite_css_urls(
                "a{background:url( 'http://x/a.png')} b{background:url(//y/b.png)}",
                upgrade_url
            ),
            "a{background:url('https://x/a.png')} b{background:url(https://y/b.png)}"
        );
        assert_eq!(
            upgrade_srcset("http://x/a.png 1x, //y/b.png 2x"),
            "https://x/a.png 1x, https://y/b.png 2x"
        );
    }

    #[test]
    fn designed_html_stays_light_in_dark_app() {
        let designed = "<table bgcolor=\"#fff\"><tr><td style=\"color:#333\">Hi</td></tr></table>";
        let r = render_email(designed, "", true, &opts(Appearance::Dark));
        assert!(!r.plain && r.canvas == Appearance::Light);
        assert!(r.document.contains("color-scheme: light") && !r.document.contains("invert(1)"));
    }

    #[test]
    fn designed_html_preserves_image_aspect_ratio_but_keeps_1px_spacers() {
        let r = render_email(
            "<p>Hi</p><img src=\"https://x.com/a.jpg\" width=\"1200\" height=\"800\"><img src=\"https://x.com/s.gif\" width=\"1\" height=\"40\">",
            "",
            true,
            &opts(Appearance::Light),
        );
        assert!(r.document.contains(
            ":where(img:not([width=\"1\"]):not([height=\"1\"]), video) { height: auto; }"
        ));
    }

    #[test]
    fn strips_sender_dark_media_queries() {
        let css = "a{color:red}@media (prefers-color-scheme: dark){.x{color:#fff}.y{background:#000}}@media (max-width:600px){.z{width:100%}}";
        assert_eq!(
            strip_dark_media(css),
            "a{color:red}@media (max-width:600px){.z{width:100%}}"
        );
    }

    #[test]
    fn strips_scripts_handlers_and_upgrades_images() {
        let r = render_email(
            "<table><tr><td><script>alert(1)</script><img src=\"http://x.com/a.png\" onerror=\"bad()\"><a href=\"javascript:bad()\">x</a></td></tr></table>",
            "",
            true,
            &opts(Appearance::Light),
        );
        assert!(
            !r.document.contains("<script")
                && !r.document.contains("onerror")
                && !r.document.contains("javascript:")
        );
        assert!(r.document.contains("src=\"https://x.com/a.png\""));
    }

    fn light(html: &str) -> RenderedEmail {
        render_email(html, "", true, &opts(Appearance::Light))
    }

    #[test]
    fn invisible_and_known_trackers_are_left_out_and_named() {
        let r = light(
            "<table><tr><td>Hi<img src=\"https://cdn.x.com/hero.png\" width=\"600\"><img src=\"https://x.com/spacer.gif\" width=\"1\" height=\"40\">\
             <img src=\"http://p.example/o.gif?id=1\" width=\"1\" height=\"1\"><img src=\"https://q.example/i\" style=\"display: none\">\
             <img src=\"https://z.example/i\" style=\"width:0px; height:0px\"><img src=\"https://u1.ct.sendgrid.net/wf/open?upn=a&amp;b=c\">\
             <img class=\"mobile\" src=\"https://cdn.x.com/m.png\" style=\"display:none\">\
             <div style=\"background:url(&quot;https://m.list-manage.com/track/open.php?u=1&quot;)\">x</div>\
             <div style=\"background:url(https://w.example/bg?id=1);width:1px;height:1px\"></div></td></tr></table>",
        );
        assert_eq!(
            r.trackers,
            [
                "p.example",
                "q.example",
                "z.example",
                "SendGrid",
                "Mailchimp",
                "w.example"
            ]
        );
        for gone in [
            "p.example",
            "q.example",
            "z.example",
            "w.example",
            "wf/open",
            "track/open",
        ] {
            assert!(!r.document.contains(gone), "{gone}");
        }
        for kept in ["hero.png", "spacer.gif", "m.png"] {
            assert!(r.document.contains(kept), "{kept}");
        }
    }

    #[test]
    fn trackers_load_when_blocking_is_off_except_our_own() {
        let html = "<p>Hi</p><img src=\"https://p.example/o.gif\" width=\"1\" height=\"1\"><img src=\"https://relay.example/o/bolty/abc.gif\" width=\"1\" height=\"1\">";
        let mut options = opts(Appearance::Light);
        options.block_trackers = false;
        let r = render_email(html, "", true, &options);
        assert!(r.document.contains("p.example") && !r.document.contains("/o/bolty/"));
        assert!(r.trackers.is_empty());
        // Opening your own tracked mail isn't something to report either.
        assert_eq!(light(html).trackers, ["p.example"]);
    }

    #[test]
    fn form_contents_stay_readable() {
        let r = light(
            "<form action=\"https://x.com\"><p>Rate us</p><input value=\"5\"><button formaction=\"https://y\">Send</button></form><object data=\"x\">Fallback</object>",
        );
        assert!(!r.document.contains("<form") && !r.document.contains("<object"));
        assert!(
            r.document.contains("Rate us")
                && r.document.contains("Fallback")
                && !r.document.contains("formaction")
        );
    }

    #[test]
    fn our_head_comes_first_whatever_the_sender_wrote() {
        for html in [
            "<header>Top</header><body><table><tr><td>x</td></tr></table></body>",
            "<style>a{}</style><div>pre</div><!--[if mso]><head></head><![endif]--><html dir=\"rtl\"><head><title>t</title></head><body bgcolor=\"#fff\">x</body></html>",
        ] {
            let doc = light(html).document;
            assert!(
                doc.starts_with("<!doctype html>\n<html><head><meta charset"),
                "{doc}"
            );
            assert!(doc.contains("Top") || doc.contains("dir=\"rtl\""));
        }
    }

    #[test]
    fn viewport_heights_cannot_feed_back_into_the_reader() {
        assert_eq!(
            pin_viewport_units(
                "min-height:100vh;height:calc(50.5dvh - 1px);color:#12vh;width:50vw;x:a1vh"
            ),
            "min-height:800px;height:calc(404px - 1px);color:#12vh;width:50vw;x:a1vh"
        );
        assert!(
            light("<div style=\"height:100vh;color:red\">x</div>")
                .document
                .contains("height:800px")
        );
    }

    #[test]
    fn srcset_urls_may_hold_commas() {
        assert_eq!(
            upgrade_srcset(
                "http://x/w_1,h_2/a.png 1x,http://x/w_2,h_4/a.png 2x , data:image/png;base64,AA== 3x"
            ),
            "https://x/w_1,h_2/a.png 1x, https://x/w_2,h_4/a.png 2x, data:image/png;base64,AA== 3x"
        );
    }

    #[test]
    fn links_keep_ordinary_schemes_only() {
        for (href, expected) in [
            (
                "https://x.com/?a=1&amp;b=2",
                Some("https://x.com/?a=1&amp;b=2"),
            ),
            ("mailto:a@x.com", Some("mailto:a@x.com")),
            ("#top", Some("#top")),
            ("www.x.com/a", Some("https://www.x.com/a")),
            ("//x.com", Some("https://x.com")),
            ("java\nscript:alert(1)", None),
            ("&#106;avascript:alert(1)", None),
            ("file:///etc/passwd", None),
            ("data:text/html,x", None),
            ("{{unsubscribe}}", None),
        ] {
            assert_eq!(safe_href(href).as_deref(), expected, "{href:?}");
        }
    }

    #[test]
    fn plain_text_links_addresses_and_keeps_alignment() {
        assert_eq!(
            linkify("(see www.x.com/a_(b)), mail jo.d@x.co.uk. <https://y.com/?q=1&r=2>"),
            "(see <a href=\"https://www.x.com/a_(b)\">www.x.com/a_(b)</a>), mail <a href=\"mailto:jo.d@x.co.uk\">jo.d@x.co.uk</a>. &lt;<a href=\"https://y.com/?q=1&amp;r=2\">https://y.com/?q=1&amp;r=2</a>&gt;"
        );
        assert_eq!(linkify("a@b @c http:// 日本@"), "a@b @c http:// 日本@");
        assert_eq!(linkify("a    b\tc"), "a&nbsp; &nbsp; b&nbsp;&nbsp;&nbsp; c");
    }

    #[test]
    fn whitespace_only_lines_separate_paragraphs() {
        assert_eq!(
            plain_body("a\n  \nb"),
            "<div class=\"plain-body\"><p>a</p><p>b</p></div>"
        );
        assert!(
            plain_body("Oui\n\nLe 12 oct. 2026 à 9:00, Alex a écrit :\n> non")
                .contains("<p>Oui</p><details")
        );
    }

    #[test]
    fn a_photo_in_plain_mail_keeps_the_app_theme() {
        let r = render_email(
            "<p>Look</p>\n<p><img src=\"cid:bolty-part-1\" alt=\"\"></p>",
            "",
            true,
            &opts(Appearance::Dark),
        );
        assert!(r.plain && r.document.contains("cid:bolty-part-1"));
    }

    #[test]
    fn quoted_mail_leaves_its_page_and_trackers_behind() {
        assert_eq!(
            quotable_html(
                "<!DOCTYPE html><html><head><meta charset=\"x\"><title>T</title><style>p{}</style></head><body bgcolor=\"#eee\" dir=\"rtl\"><p>Hi</p><img src=\"https://p.example/x.gif\" width=\"1\" height=\"1\"><img src=\"https://r/o/bolty/x.gif\"></body></html>"
            ),
            "<style>p{}</style><div bgcolor=\"#eee\" dir=\"rtl\" style=\"background-color:#eee;\"><p>Hi</p></div>"
        );
    }
}
