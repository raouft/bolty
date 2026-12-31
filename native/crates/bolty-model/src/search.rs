//! Search box grammar: words match by prefix and must all occur, `"exact phrase"`, `a OR b`
//! (tighter than the space between terms, as in Gmail) and `(groups)`. Operators: `from:`, `to:`,
//! `subject:`, `label:`/`-label:`, `before:`/`after:`, `is:unread|read|starred`, `has:attachment`,
//! `in:<mailbox>`; their values may be quoted, and `from:`, `to:` and `subject:` take groups.

use std::iter::Peekable;
use std::str::CharIndices;

use chrono::NaiveDate;

/// Deeper groups are read as if their parentheses weren't there.
const MAX_DEPTH: usize = 16;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub mailbox: Option<String>,
    /// Every one of these has to match.
    pub terms: Vec<SearchTerm>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchTerm {
    All(Vec<SearchTerm>),
    Any(Vec<SearchTerm>),
    Text(SearchText),
    Label {
        name: String,
        excluded: bool,
    },
    /// Inclusive lower bound.
    After(NaiveDate),
    /// Exclusive upper bound.
    Before(NaiveDate),
    Unread(bool),
    Starred,
    HasAttachment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchText {
    /// Everywhere when `None`.
    pub field: Option<SearchField>,
    pub text: String,
    /// Quoted: whole words, in this order, spelled just so.
    pub exact: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchField {
    From,
    To,
    Subject,
}

impl SearchQuery {
    pub fn parse(query: &str) -> Self {
        let mut parser = Parser {
            query,
            chars: query.char_indices().peekable(),
            mailbox: None,
        };
        let terms = parser.terms(None, 0);
        Self {
            mailbox: parser.mailbox,
            terms,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.mailbox.is_none() && self.terms.is_empty()
    }

    /// The words and phrases to look for, wherever they are in the query.
    pub fn texts(&self) -> Vec<&SearchText> {
        fn collect<'a>(terms: &'a [SearchTerm], out: &mut Vec<&'a SearchText>) {
            for term in terms {
                match term {
                    SearchTerm::All(t) | SearchTerm::Any(t) => collect(t, out),
                    SearchTerm::Text(t) => out.push(t),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        collect(&self.terms, &mut out);
        out
    }
}

enum Token {
    Term(SearchTerm),
    Mailbox { name: String, typed: String },
    Or,
    And,
    Close,
}

struct Parser<'a> {
    query: &'a str,
    chars: Peekable<CharIndices<'a>>,
    mailbox: Option<String>,
}

fn is_quote(c: char) -> bool {
    matches!(c, '"' | '“' | '”')
}

impl Parser<'_> {
    /// Terms up to the end of the query, or of the group when `depth` isn't 0.
    fn terms(&mut self, field: Option<SearchField>, depth: usize) -> Vec<SearchTerm> {
        // Each entry is a run of terms joined by OR.
        let mut runs: Vec<Vec<Token>> = Vec::new();
        let mut joined = false;
        while let Some(token) = self.token(field, depth) {
            match token {
                Token::Close => break,
                Token::And => joined = false,
                Token::Or => joined = !runs.is_empty(),
                token => {
                    match runs.last_mut() {
                        Some(run) if joined => run.push(token),
                        _ => runs.push(vec![token]),
                    }
                    joined = false;
                }
            }
        }
        let mut terms = Vec::new();
        for run in runs {
            let alone = run.len() == 1;
            let mut any = Vec::new();
            for token in run {
                match token {
                    Token::Mailbox { name, .. } if alone && depth == 0 => self.mailbox = Some(name),
                    // A list shows one mailbox, so there is no choosing between several.
                    Token::Mailbox { typed, .. } => any.push(text(None, typed, false)),
                    Token::Term(term) => any.push(term),
                    Token::Or | Token::And | Token::Close => {}
                }
            }
            match any.len() {
                0 => {}
                1 => terms.extend(any),
                _ => terms.push(SearchTerm::Any(any)),
            }
        }
        terms
    }

    fn token(&mut self, field: Option<SearchField>, depth: usize) -> Option<Token> {
        loop {
            let &(start, c) = self.chars.peek()?;
            if c.is_whitespace() {
                self.chars.next();
            } else if c == ')' && depth > 0 {
                self.chars.next();
                return Some(Token::Close);
            } else if c == '(' {
                self.chars.next();
                if depth < MAX_DEPTH
                    && let Some(group) = self.group(field, depth)
                {
                    return Some(Token::Term(group));
                }
            } else if is_quote(c) {
                match self.quoted() {
                    Some((phrase, closed)) => {
                        return Some(Token::Term(text(field, phrase, closed)));
                    }
                    None => continue,
                }
            } else {
                return Some(self.word(start, field, depth));
            }
        }
    }

    fn group(&mut self, field: Option<SearchField>, depth: usize) -> Option<SearchTerm> {
        let mut terms = self.terms(field, depth + 1);
        match terms.len() {
            0 => None,
            1 => terms.pop(),
            _ => Some(SearchTerm::All(terms)),
        }
    }

    /// The phrase at an opening quote and whether its closing one was there; without it, as while
    /// typing, the last word may be unfinished.
    fn quoted(&mut self) -> Option<(String, bool)> {
        self.chars.next();
        let mut phrase = String::new();
        let mut closed = false;
        for (_, c) in self.chars.by_ref() {
            if is_quote(c) {
                closed = true;
                break;
            }
            phrase.push(c);
        }
        let phrase = phrase.trim();
        (!phrase.is_empty()).then(|| (phrase.to_string(), closed))
    }

    fn word(&mut self, start: usize, field: Option<SearchField>, depth: usize) -> Token {
        let mut opened = 0usize;
        let mut op: Option<String> = None;
        while let Some(&(at, c)) = self.chars.peek() {
            if c.is_whitespace() || (c == ')' && depth > 0 && opened == 0) {
                break;
            }
            if op.is_some()
                && self.query[start..at].ends_with(':')
                && let Some(token) = self.value(op.as_deref().unwrap_or(""), c, depth)
            {
                return token;
            }
            match c {
                '(' => opened += 1,
                ')' => opened = opened.saturating_sub(1),
                ':' if op.is_none() => op = Some(self.query[start..at].to_ascii_lowercase()),
                _ => {}
            }
            self.chars.next();
        }
        let end = self.chars.peek().map_or(self.query.len(), |&(at, _)| at);
        let typed = &self.query[start..end];
        match typed {
            "OR" => return Token::Or,
            "AND" => return Token::And,
            _ => {}
        }
        if let Some((op, value)) = typed.split_once(':')
            && !value.is_empty()
            && let Some(token) = operator(&op.to_ascii_lowercase(), value, false, typed)
        {
            return token;
        }
        Token::Term(text(field, typed.to_string(), false))
    }

    /// A quoted or grouped operator value starting at `next`.
    fn value(&mut self, op: &str, next: char, depth: usize) -> Option<Token> {
        if is_quote(next) && operator(op, "2000-01-01", true, "").is_some() {
            let Some((value, closed)) = self.quoted() else {
                return Some(Token::And);
            };
            return operator(op, &value, closed, &value)
                .or_else(|| Some(Token::Term(text(None, value, closed))));
        }
        let field = text_field(op)?;
        if next == '(' && depth < MAX_DEPTH {
            self.chars.next();
            let group = self.group(Some(field), depth);
            return Some(group.map_or(Token::And, Token::Term));
        }
        None
    }
}

fn text(field: Option<SearchField>, text: String, exact: bool) -> SearchTerm {
    SearchTerm::Text(SearchText { field, text, exact })
}

fn text_field(op: &str) -> Option<SearchField> {
    match op {
        "from" => Some(SearchField::From),
        "to" => Some(SearchField::To),
        "subject" => Some(SearchField::Subject),
        _ => None,
    }
}

fn operator(op: &str, value: &str, exact: bool, typed: &str) -> Option<Token> {
    if let Some(field) = text_field(op) {
        return Some(Token::Term(text(Some(field), value.to_string(), exact)));
    }
    let term = match op {
        "label" | "-label" => SearchTerm::Label {
            name: value.to_string(),
            excluded: op == "-label",
        },
        "before" => SearchTerm::Before(parse_date(value)?),
        "after" => SearchTerm::After(parse_date(value)?),
        "is" => match value.to_ascii_lowercase().as_str() {
            "unread" => SearchTerm::Unread(true),
            "read" => SearchTerm::Unread(false),
            "starred" => SearchTerm::Starred,
            _ => return None,
        },
        "has" if value.eq_ignore_ascii_case("attachment") => SearchTerm::HasAttachment,
        "in" => {
            return Some(Token::Mailbox {
                name: value.to_ascii_lowercase(),
                typed: typed.to_string(),
            });
        }
        _ => return None,
    };
    Some(Token::Term(term))
}

fn parse_date(value: &str) -> Option<NaiveDate> {
    let normalized = value.replace('/', "-");
    let mut parts = normalized.splitn(3, '-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if !(1000..=9999).contains(&year) {
        return None;
    }
    NaiveDate::from_ymd_opt(year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(w: &str) -> SearchTerm {
        text(None, w.into(), false)
    }

    fn phrase(w: &str) -> SearchTerm {
        text(None, w.into(), true)
    }

    fn within(field: SearchField, w: &str) -> SearchTerm {
        text(Some(field), w.into(), false)
    }

    fn label(name: &str, excluded: bool) -> SearchTerm {
        SearchTerm::Label {
            name: name.into(),
            excluded,
        }
    }

    fn terms(query: &str) -> Vec<SearchTerm> {
        SearchQuery::parse(query).terms
    }

    #[test]
    fn parses_operators_and_text() {
        assert_eq!(
            terms("from:alice label:Work -label:Promo is:unread has:attachment hello world"),
            [
                within(SearchField::From, "alice"),
                label("Work", false),
                label("Promo", true),
                SearchTerm::Unread(true),
                SearchTerm::HasAttachment,
                word("hello"),
                word("world"),
            ]
        );
    }

    #[test]
    fn dates_normalize_and_invalid_fall_back_to_text() {
        assert_eq!(
            terms("after:2026/1/5 before:2026-13-01"),
            [
                SearchTerm::After(NaiveDate::from_ymd_opt(2026, 1, 5).unwrap()),
                word("before:2026-13-01"),
            ]
        );
    }

    #[test]
    fn negation_only_applies_to_labels() {
        let q = SearchQuery::parse("-from:bob in:Sent");
        assert_eq!(q.terms, [word("-from:bob")]);
        assert_eq!(q.mailbox.as_deref(), Some("sent"));
    }

    #[test]
    fn quotes_hold_a_phrase_together() {
        assert_eq!(
            terms("\"signed contract\" acme"),
            [phrase("signed contract"), word("acme")]
        );
        assert_eq!(terms("“signed contract”"), [phrase("signed contract")]);
        assert_eq!(
            terms("subject:\"Q3 plan\" label:\"Big Trips\" from:\"Bob Jones\" x"),
            [
                text(Some(SearchField::Subject), "Q3 plan".into(), true),
                label("Big Trips", false),
                text(Some(SearchField::From), "Bob Jones".into(), true),
                word("x"),
            ]
        );
        assert_eq!(terms("\"from:bob OR\""), [phrase("from:bob OR")]);
        // Still being typed.
        assert_eq!(terms("\"signed contr"), [word("signed contr")]);
        assert_eq!(terms("\""), []);
        assert_eq!(terms("\"\" a"), [word("a")]);
        assert_eq!(terms("a\"b*"), [word("a\"b*")]);
        assert_eq!(terms("subject:\"\" from:() a"), [word("a")]);
    }

    #[test]
    fn or_joins_its_neighbours() {
        assert_eq!(
            terms("stripe invoice OR receipt OR \"tax bill\" 2026"),
            [
                word("stripe"),
                SearchTerm::Any(vec![word("invoice"), word("receipt"), phrase("tax bill")]),
                word("2026"),
            ]
        );
        assert_eq!(
            terms("from:amy OR is:starred"),
            [SearchTerm::Any(vec![
                within(SearchField::From, "amy"),
                SearchTerm::Starred
            ])]
        );
        for dangling in ["OR a", "a OR", "a AND", "a OR OR"] {
            assert_eq!(terms(dangling), [word("a")], "{dangling}");
        }
        assert_eq!(terms("a AND b or c").len(), 4);
        assert_eq!(terms("OR"), []);
    }

    #[test]
    fn groups_nest() {
        assert_eq!(
            terms("(a b) OR (c (d OR e)) f(x)"),
            [
                SearchTerm::Any(vec![
                    SearchTerm::All(vec![word("a"), word("b")]),
                    SearchTerm::All(vec![word("c"), SearchTerm::Any(vec![word("d"), word("e")])]),
                ]),
                word("f(x)"),
            ]
        );
        assert_eq!(
            terms("from:(amy OR \"Bob Jones\") hi"),
            [
                SearchTerm::Any(vec![
                    within(SearchField::From, "amy"),
                    text(Some(SearchField::From), "Bob Jones".into(), true),
                ]),
                word("hi"),
            ]
        );
        assert_eq!(terms("(x"), [word("x")]);
        assert_eq!(terms("()"), []);
        assert_eq!(terms("a)"), [word("a)")]);
        assert_eq!(terms(&"(".repeat(10_000)), []);
        assert_eq!(terms(&format!("{}a", "(".repeat(10_000))), [word("a")]);
    }

    #[test]
    fn a_choice_of_mailboxes_is_words() {
        let q = SearchQuery::parse("in:inbox OR in:sent");
        assert_eq!(q.mailbox, None);
        assert_eq!(
            q.terms,
            [SearchTerm::Any(vec![word("in:inbox"), word("in:sent")])]
        );
    }
}
