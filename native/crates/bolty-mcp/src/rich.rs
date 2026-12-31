//! Turns what a client writes (Markdown or HTML) into the HTML Bolty's composers write: a div per
//! line, lists as lists, a few inline tags. The output is built from scratch out of known tags, so
//! nothing else in the input, scripts and remote pictures included, can get through.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, html::push_html};
use scraper::node::Element;
use scraper::{Html, Node};

/// Deeper than any real mail; the walk is recursive.
const MAX_DEPTH: usize = 100;
const QUOTE_STYLE: &str = "margin:0 0 0 .8ex;border-left:1px solid #ccc;padding-left:1ex";
const CELL_STYLE: &str = "border:1px solid #ccc;padding:4px 8px;text-align:left";

#[derive(Debug)]
pub struct Rich {
    pub html: String,
    /// The same as plain text, the way the composers write it: "• " and "1. " before list items.
    pub text: String,
    /// Holds something plain text can't say.
    pub formatted: bool,
}

#[derive(Debug)]
pub struct TooDeep;

/// Raw HTML in it stays visible as text, and a line break is a line break.
pub fn from_markdown(markdown: &str) -> Result<Rich, TooDeep> {
    let source = keep_dashes(markdown);
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES;
    let mut indented = false;
    let events = Parser::new_ext(&source, options).flat_map(|event| match event {
        Event::SoftBreak => vec![Event::HardBreak],
        Event::InlineHtml(html) => vec![Event::Text(html)],
        Event::Html(html) => vec![Event::Text(html), Event::HardBreak],
        Event::Start(Tag::HtmlBlock) => vec![Event::Start(Tag::Paragraph)],
        Event::End(TagEnd::HtmlBlock) => vec![Event::End(TagEnd::Paragraph)],
        // Indented text in a mail is just that; code is fenced.
        Event::Start(Tag::CodeBlock(CodeBlockKind::Indented)) => {
            indented = true;
            vec![Event::Start(Tag::Paragraph)]
        }
        Event::End(TagEnd::CodeBlock) if indented => {
            indented = false;
            vec![Event::End(TagEnd::Paragraph)]
        }
        Event::Text(text) if indented => text
            .lines()
            .flat_map(|line| [Event::Text(line.to_string().into()), Event::HardBreak])
            .collect(),
        event => vec![event],
    });
    let mut html = String::new();
    push_html(&mut html, events);
    from_html(&html)
}

/// A `--` line opens a signature; Markdown would make a heading of the line above it.
fn keep_dashes(markdown: &str) -> String {
    let mut fenced = false;
    markdown
        .lines()
        .map(|line| {
            let start = line.trim_start();
            fenced ^= start.starts_with("```") || start.starts_with("~~~");
            match line.trim_end() {
                "--" if !fenced => "\\--\n".to_string(),
                _ => format!("{line}\n"),
            }
        })
        .collect()
}

pub fn from_html(html: &str) -> Result<Rich, TooDeep> {
    let document = Html::parse_fragment(html);
    let blocks = blocks_in(document.tree.root(), &Format::default(), false, 0)?;
    Ok(Rich {
        html: block_html(&blocks),
        text: text_lines(&blocks).join("\n").trim_end().to_string(),
        formatted: blocks.iter().any(|b| match b {
            Block::Line(runs) => runs
                .iter()
                .any(|r| r.image.is_some() || r.format != Format::default()),
            Block::Gap => false,
            _ => true,
        }),
    })
}

#[derive(Clone, Default, PartialEq)]
struct Format {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    code: bool,
    link: Option<String>,
}

struct Run {
    format: Format,
    text: String,
    /// An `<img>`, with its description in `text`.
    image: Option<String>,
}

enum Block {
    Line(Vec<Run>),
    /// The space around a paragraph.
    Gap,
    List {
        /// The first number, for a numbered list.
        start: Option<i64>,
        items: Vec<Vec<Block>>,
    },
    Quote(Vec<Block>),
    Pre(String),
    Rule,
    Table(Vec<Vec<Cell>>),
}

struct Cell {
    header: bool,
    blocks: Vec<Block>,
}

type NodeRef<'a> = ego_tree::NodeRef<'a, Node>;

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    line: Vec<Run>,
    gap: bool,
}

impl Builder {
    fn push(&mut self, block: Block) {
        let blank = |b: &Block| matches!(b, Block::Line(runs) if runs.is_empty());
        if self.gap && !blank(&block) && self.blocks.last().is_some_and(|b| !blank(b)) {
            self.blocks.push(Block::Gap);
        }
        self.gap = false;
        self.blocks.push(block);
    }

    fn end_line(&mut self) {
        let mut runs = std::mem::take(&mut self.line);
        if let Some(last) = runs.last_mut()
            && last.image.is_none()
        {
            last.text.truncate(last.text.trim_end_matches(' ').len());
        }
        runs.retain(|r| r.image.is_some() || !r.text.is_empty());
        if !runs.is_empty() {
            self.push(Block::Line(runs));
        }
    }

    fn line_break(&mut self) {
        if self.line.is_empty() {
            self.push(Block::Line(vec![]));
        } else {
            self.end_line();
        }
    }

    fn text(&mut self, text: &str, format: &Format) {
        for c in text.chars() {
            let space = c.is_whitespace() && c != '\u{a0}';
            let spaced = self
                .line
                .last()
                .is_none_or(|r| r.image.is_none() && r.text.ends_with(' '));
            if (space && spaced) || (c.is_control() && !space) {
                continue;
            }
            let c = if space { ' ' } else { c };
            match self.line.last_mut() {
                Some(run) if run.image.is_none() && run.format == *format => run.text.push(c),
                _ => self.line.push(Run {
                    format: format.clone(),
                    text: c.to_string(),
                    image: None,
                }),
            }
        }
    }

    fn walk(&mut self, node: NodeRef, format: &Format, depth: usize) -> Result<(), TooDeep> {
        if depth > MAX_DEPTH {
            return Err(TooDeep);
        }
        let element = match node.value() {
            Node::Text(text) => {
                self.text(text, format);
                return Ok(());
            }
            Node::Element(element) => element,
            Node::Document | Node::Fragment => return self.children(node, format, depth),
            _ => return Ok(()),
        };
        let format = &format_of(element, format);
        match element.name() {
            "applet" | "audio" | "canvas" | "embed" | "frameset" | "head" | "iframe" | "input"
            | "math" | "noembed" | "noframes" | "noscript" | "object" | "script" | "select"
            | "style" | "svg" | "template" | "textarea" | "title" | "video" => {}
            "br" => self.line_break(),
            // Pictures already in the draft; a remote one would tell its host when it's looked at.
            "img" => {
                if let Some(src) = element.attr("src")
                    && src.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("cid:"))
                {
                    let alt = element.attr("alt").unwrap_or_default();
                    let mut html = format!("<img src=\"{}\" alt=\"{}\"", escape(src), escape(alt));
                    for name in ["width", "height"] {
                        if let Some(size) = element.attr(name).and_then(|v| v.parse::<u32>().ok()) {
                            html.push_str(&format!(" {name}=\"{size}\""));
                        }
                    }
                    self.line.push(Run {
                        format: format.clone(),
                        text: alt.to_string(),
                        image: Some(html + ">"),
                    });
                }
            }
            "hr" => {
                self.end_line();
                self.push(Block::Rule);
            }
            "ul" | "ol" => {
                self.end_line();
                let mut items = vec![];
                for child in node.children() {
                    let is_item = name(child) == Some("li");
                    let blocks = blocks_in(child, format, !is_item, depth + 1)?;
                    if is_item {
                        items.push(blocks);
                    } else if !blocks.is_empty() {
                        // A list right inside a list belongs to the item above it.
                        match items.last_mut() {
                            Some(item) => item.extend(blocks),
                            None => items.push(blocks),
                        }
                    }
                }
                if !items.is_empty() {
                    let start = element.attr("start").and_then(|s| s.parse().ok());
                    self.push(Block::List {
                        start: (element.name() == "ol").then(|| start.unwrap_or(1)),
                        items,
                    });
                }
            }
            "blockquote" => {
                self.end_line();
                let blocks = blocks_in(node, format, false, depth + 1)?;
                if !blocks.is_empty() {
                    self.gap = true;
                    self.push(Block::Quote(blocks));
                    self.gap = true;
                }
            }
            "pre" => {
                self.end_line();
                let text: String = node
                    .descendants()
                    .filter_map(|n| n.value().as_text().map(|t| &**t))
                    .collect();
                self.push(Block::Pre(text.trim_end().to_string()));
            }
            "table" => {
                self.end_line();
                let mut rows = vec![];
                table_rows(node, format, depth + 1, &mut rows)?;
                if !rows.is_empty() {
                    self.gap = true;
                    self.push(Block::Table(rows));
                    self.gap = true;
                }
            }
            "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.end_line();
                self.gap = true;
                self.children(node, format, depth)?;
                self.end_line();
                self.gap = true;
            }
            "address" | "article" | "aside" | "center" | "dd" | "div" | "dl" | "dt"
            | "figcaption" | "figure" | "footer" | "header" | "li" | "main" | "nav" | "section" => {
                self.end_line();
                self.children(node, format, depth)?;
                self.end_line();
            }
            _ => self.children(node, format, depth)?,
        }
        Ok(())
    }

    fn children(&mut self, node: NodeRef, format: &Format, depth: usize) -> Result<(), TooDeep> {
        node.children()
            .try_for_each(|child| self.walk(child, format, depth + 1))
    }
}

fn name<'a>(node: NodeRef<'a>) -> Option<&'a str> {
    node.value().as_element().map(Element::name)
}

/// The blocks inside `node`, or `node` itself as blocks.
fn blocks_in(
    node: NodeRef,
    format: &Format,
    itself: bool,
    depth: usize,
) -> Result<Vec<Block>, TooDeep> {
    let mut builder = Builder::default();
    if itself {
        builder.walk(node, format, depth)?;
    } else {
        builder.children(node, format, depth)?;
    }
    builder.end_line();
    Ok(builder.blocks)
}

fn table_rows(
    node: NodeRef,
    format: &Format,
    depth: usize,
    rows: &mut Vec<Vec<Cell>>,
) -> Result<(), TooDeep> {
    for child in node.children() {
        match name(child) {
            Some("thead" | "tbody" | "tfoot") => table_rows(child, format, depth + 1, rows)?,
            Some("tr") => {
                let mut row = vec![];
                for cell in child.children() {
                    let Some(tag @ ("td" | "th")) = name(cell) else {
                        continue;
                    };
                    row.push(Cell {
                        header: tag == "th",
                        blocks: blocks_in(cell, format, false, depth + 1)?,
                    });
                }
                rows.push(row);
            }
            _ => {}
        }
    }
    Ok(())
}

fn format_of(element: &Element, outer: &Format) -> Format {
    let mut format = outer.clone();
    match element.name() {
        "b" | "strong" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => format.bold = true,
        "i" | "em" => format.italic = true,
        "u" | "ins" => format.underline = true,
        "s" | "strike" | "del" => format.strike = true,
        "code" | "kbd" | "samp" | "tt" => format.code = true,
        "a" => {
            if let Some(href) = element.attr("href").map(str::trim)
                && is_link(href)
            {
                format.link = Some(href.to_string());
            }
        }
        _ => {}
    }
    for rule in element.attr("style").unwrap_or_default().split(';') {
        let Some((name, value)) = rule.split_once(':') else {
            continue;
        };
        let value = value.trim().to_ascii_lowercase();
        match name.trim().to_ascii_lowercase().as_str() {
            "font-weight" => {
                format.bold =
                    value.starts_with("bold") || value.parse::<u32>().is_ok_and(|w| w >= 600);
            }
            "font-style" => format.italic = value.starts_with("italic"),
            "text-decoration" | "text-decoration-line" => {
                format.underline |= value.contains("underline");
                format.strike |= value.contains("line-through");
            }
            _ => {}
        }
    }
    format
}

fn is_link(href: &str) -> bool {
    !href.contains(char::is_control)
        && href.split_once(':').is_some_and(|(scheme, _)| {
            ["http", "https", "mailto", "tel"]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s))
        })
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\u{a0}', "&nbsp;")
}

fn block_html(blocks: &[Block]) -> String {
    // Mail clients put their own space around these.
    let spaced = |b: Option<&Block>| matches!(b, Some(Block::List { .. } | Block::Pre(_)));
    let mut html = String::new();
    for (i, block) in blocks.iter().enumerate() {
        match block {
            Block::Line(runs) if runs.is_empty() => html.push_str("<div><br></div>"),
            Block::Line(runs) => html.push_str(&format!("<div>{}</div>", line_html(runs))),
            Block::Gap if spaced(blocks.get(i + 1)) || spaced(blocks.get(i.wrapping_sub(1))) => {}
            Block::Gap => html.push_str("<div><br></div>"),
            Block::List { start, items } => {
                let (open, close) = match start {
                    None => ("<ul>".to_string(), "</ul>"),
                    Some(1) => ("<ol>".to_string(), "</ol>"),
                    Some(n) => (format!("<ol start=\"{n}\">"), "</ol>"),
                };
                html.push_str(&open);
                for item in items {
                    html.push_str(&format!("<li>{}</li>", inner_html(item)));
                }
                html.push_str(close);
            }
            Block::Quote(inner) => html.push_str(&format!(
                "<blockquote style=\"{QUOTE_STYLE}\">{}</blockquote>",
                block_html(inner)
            )),
            Block::Pre(text) => html.push_str(&format!("<pre>{}</pre>", escape(text))),
            Block::Rule => html.push_str("<hr>"),
            Block::Table(rows) => {
                html.push_str("<table style=\"border-collapse:collapse\"><tbody>");
                for row in rows {
                    html.push_str("<tr>");
                    for cell in row {
                        let tag = if cell.header { "th" } else { "td" };
                        html.push_str(&format!(
                            "<{tag} style=\"{CELL_STYLE}\">{}</{tag}>",
                            inner_html(&cell.blocks)
                        ));
                    }
                    html.push_str("</tr>");
                }
                html.push_str("</tbody></table>");
            }
        }
    }
    html
}

/// Inside a list item or a cell, where lines are parted by `<br>`.
fn inner_html(blocks: &[Block]) -> String {
    let mut html = String::new();
    let mut after_line = false;
    for (i, block) in blocks.iter().enumerate() {
        match block {
            Block::Line(runs) => {
                if after_line {
                    html.push_str("<br>");
                }
                html.push_str(&line_html(runs));
                after_line = true;
            }
            Block::Gap => {
                if after_line && matches!(blocks.get(i + 1), Some(Block::Line(_))) {
                    html.push_str("<br>");
                }
            }
            block => {
                html.push_str(&block_html(std::slice::from_ref(block)));
                after_line = false;
            }
        }
    }
    html
}

fn line_html(runs: &[Run]) -> String {
    runs.chunk_by(|a, b| a.format.link == b.format.link)
        .map(|runs| {
            let inner: String = runs.iter().map(run_html).collect();
            match &runs[0].format.link {
                Some(href) => format!("<a href=\"{}\">{inner}</a>", escape(href)),
                None => inner,
            }
        })
        .collect()
}

fn run_html(run: &Run) -> String {
    let f = &run.format;
    let mut html = run.image.clone().unwrap_or_else(|| escape(&run.text));
    for (on, tag) in [
        (f.code, "code"),
        (f.bold, "b"),
        (f.italic, "i"),
        (f.underline && f.link.is_none(), "u"),
        (f.strike, "s"),
    ] {
        if on {
            html = format!("<{tag}>{html}</{tag}>");
        }
    }
    html
}

fn text_lines(blocks: &[Block]) -> Vec<String> {
    let mut lines = vec![];
    for block in blocks {
        match block {
            Block::Line(runs) => lines.push(
                runs.iter()
                    .map(|r| r.text.as_str())
                    .collect::<String>()
                    .replace('\u{a0}', " "),
            ),
            Block::Gap => lines.push(String::new()),
            Block::List { start, items } => {
                for (i, item) in items.iter().enumerate() {
                    let mut inner = text_lines(item);
                    if inner.is_empty() {
                        inner.push(String::new());
                    }
                    let marker = match start {
                        Some(n) => format!("{}. ", n.saturating_add(i as i64)),
                        None => "• ".to_string(),
                    };
                    inner[0].insert_str(0, &marker);
                    lines.extend(inner);
                }
            }
            Block::Quote(inner) => {
                lines.extend(text_lines(inner).iter().map(|l| format!("> {l}")));
            }
            Block::Pre(text) => lines.extend(text.lines().map(str::to_string)),
            Block::Rule => lines.push("---".to_string()),
            Block::Table(rows) => lines.extend(rows.iter().map(|row| {
                row.iter()
                    .map(|cell| text_lines(&cell.blocks).join(" "))
                    .collect::<Vec<_>>()
                    .join("\t")
            })),
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(markdown: &str) -> (String, String) {
        let rich = from_markdown(markdown).unwrap();
        (rich.html, rich.text)
    }

    fn html(html: &str) -> String {
        from_html(html).unwrap().html
    }

    #[test]
    fn markdown_becomes_composer_html() {
        assert_eq!(
            md("Hi **Dan**,\nTwo things:\n\n- One *now*\n- Two\n  1. a\n  2. b\n\nThanks,\nMe"),
            (
                "<div>Hi <b>Dan</b>,</div><div>Two things:</div>\
                 <ul><li>One <i>now</i></li><li>Two<ol><li>a</li><li>b</li></ol></li></ul>\
                 <div>Thanks,</div><div>Me</div>"
                    .into(),
                "Hi Dan,\nTwo things:\n\n• One now\n• Two\n1. a\n2. b\n\nThanks,\nMe".into()
            )
        );
        assert_eq!(
            md("a\n\nb").0,
            "<div>a</div><div><br></div><div>b</div>",
            "a blank line between paragraphs"
        );
        assert_eq!(
            md("# Plan\n[**the** doc](https://x.y/?a=1&b=2) ~~old~~ `x<y`").0,
            "<div><b>Plan</b></div><div><br></div><div>\
             <a href=\"https://x.y/?a=1&amp;b=2\"><b>the</b> doc</a> <s>old</s> <code>x&lt;y</code></div>"
        );
        assert_eq!(
            md("- a\n\n- b\n\n  c").0,
            "<ul><li>a</li><li>b<br><br>c</li></ul>"
        );
        assert_eq!(
            md("3. a\n4. b").0,
            "<ol start=\"3\"><li>a</li><li>b</li></ol>"
        );
        assert_eq!(md("| A | B |\n|---|---|\n| 1 | 2 |").1, "A\tB\n1\t2");
        assert_eq!(
            md("```\na  b\n--\n```"),
            ("<pre>a  b\n--</pre>".into(), "a  b\n--".into())
        );
    }

    #[test]
    fn markdown_keeps_ordinary_text() {
        for text in [
            "Hi Dan,\n\n<b>& so on",
            "<div>\nhello\n</div>",
            "5 * 3 * 2, a_file_name, #1 and 1 < 2",
            "Thanks\n--\nMe\nExample Inc",
            "Dear all\n\n--\nMe",
        ] {
            let rich = from_markdown(text).unwrap();
            assert_eq!(rich.text, text);
            assert!(!rich.formatted, "{text}");
        }
        assert_eq!(md("a\n\n    b\n    c").1, "a\n\nb\nc");
    }

    #[test]
    fn html_is_cut_down_to_what_mail_needs() {
        assert_eq!(
            html(
                "<p onclick=x>Hi <span style='font-weight:700;color:red'>you</span></p>\n<ul>\n <li>a</li>\n <li>b</li>\n</ul><p>Bye</p>"
            ),
            "<div>Hi <b>you</b></div><ul><li>a</li><li>b</li></ul><div>Bye</div>"
        );
        assert_eq!(
            html(
                "a<script>x()</script><style>p{}</style><form><button>b</button></form><svg><a href=x>c</a></svg>"
            ),
            "<div>ab</div>"
        );
        assert_eq!(
            html(
                "<a href='java\nscript:x'>a</a><a href=' JavaScript:x'>b</a><a href='data:x'>c</a><a href='https://x.y/\"&gt;<b>'>d</a>"
            ),
            "<div>abc<a href=\"https://x.y/&quot;&gt;&lt;b&gt;\">d</a></div>"
        );
        assert_eq!(
            html("<img src='https://x.y/p.gif'>a<img src='cid:p\"1' onerror=x width=20>"),
            "<div>a<img src=\"cid:p&quot;1\" alt=\"\" width=\"20\"></div>"
        );
        assert!(from_html(&"<div>".repeat(5000)).is_err());
    }

    #[test]
    fn its_own_html_comes_back_unchanged() {
        for markdown in [
            "a\nb\n\nc",
            "x\n\n- a\n- b\n  - c\n\ny",
            "> q\n> r\n\nafter",
            "| A |\n|---|\n| **1** |\n\nafter",
            "```\na\n\n  b\n```\nafter\n\n---\n",
            "[a *b*](mailto:a@b.c) **d *e***",
        ] {
            let once = from_markdown(markdown).unwrap();
            assert_eq!(html(&once.html), once.html, "{markdown}");
        }
        let composer = bolty_model::compose::composer_html("a  b <c>\n\n\nd");
        let rich = from_html(&composer).unwrap();
        assert_eq!((rich.html, rich.text), (composer, "a  b <c>\n\n\nd".into()));
    }
}
