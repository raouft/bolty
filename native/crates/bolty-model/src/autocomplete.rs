//! Inline completions for the message body, learned from the user's own sent mail.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::snippets::parse_recipient;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct CompletionRequest {
    /// The draft's To field as typed.
    pub to: Vec<String>,
    /// The body up to the caret.
    pub text: String,
    /// The thread being answered, whose names and numbers can be finished.
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
}

/// One sent message: its To recipients and what the user wrote, quotes included.
pub struct SentMail {
    pub to: Vec<String>,
    pub body: String,
    pub account_id: String,
    pub thread_id: String,
    pub sent_at: crate::Timestamp,
}

/// A message in the thread being answered.
pub struct ThreadMail {
    pub from: String,
    pub body: String,
}

/// Names, numbers and codes from the thread being answered, to finish as they're typed.
#[derive(Default)]
pub struct ThreadWords {
    /// Parts of the senders' names.
    names: Vec<String>,
    words: HashMap<String, u32>,
}

impl ThreadWords {
    pub fn new(mail: &[ThreadMail]) -> Self {
        let mut words: HashMap<String, u32> = HashMap::new();
        let mut names = Vec::new();
        for m in mail {
            names.extend(name_parts(&m.from));
            let tokens = tokenize(own_text(&m.body));
            for (i, token) in tokens.iter().enumerate() {
                let prev = i.checked_sub(1).map(|p| tokens[p]);
                // Capitalised after another word is a name; elsewhere it may be any word.
                let name = token.chars().count() >= 4
                    && token.starts_with(char::is_uppercase)
                    && prev.is_some_and(is_word);
                let code = token.chars().count() >= 4 && token.chars().any(|c| c.is_ascii_digit());
                if name || code || is_value(token) {
                    *words.entry(token.to_string()).or_default() += 1;
                }
            }
        }
        names.sort();
        names.dedup();
        Self { names, words }
    }
}

/// The capitalised parts of a sender's or recipient's name.
/// Whether `recipient` names a person: not a name made up from the address ("Admin"), a
/// company's ("mymind,", "Every") or a team's ("Support").
fn is_person(recipient: &str) -> bool {
    let person = parse_recipient(recipient);
    let first = &person.first_name;
    recipient.contains('<')
        && first.starts_with(char::is_uppercase)
        && first.chars().all(char::is_alphabetic)
        && !person.full_name.split_whitespace().any(is_role)
        && !crate::snippets::is_automated(&person.email)
        && !is_brand(&person.full_name, &person.email)
}

/// A one-word name the address doesn't start with, like "Every <hello@every.to>": a company's.
/// A person's address usually starts with their name ("Thomas <thomas@…>"); with two words
/// there's a last name to go on, so "Carolyne Newman <cn@…>" stays a person.
fn is_brand(full_name: &str, email: &str) -> bool {
    let mut words = full_name.split_whitespace();
    let (Some(name), None) = (words.next(), words.next()) else {
        return false;
    };
    let local = email.split('@').next().unwrap_or_default().to_lowercase();
    !local.starts_with(&name.to_lowercase())
}

/// A word naming a team or inbox rather than a person ("Support", "Help Center").
fn is_role(word: &str) -> bool {
    const ROLES: &[&str] = &[
        "admin",
        "billing",
        "care",
        "center",
        "centre",
        "contact",
        "customer",
        "desk",
        "help",
        "info",
        "notifications",
        "office",
        "reservation",
        "reservations",
        "sales",
        "service",
        "services",
        "support",
        "team",
        "vip",
    ];
    ROLES.contains(&word.to_lowercase().as_str())
}

fn name_parts(address: &str) -> Vec<String> {
    let name = parse_recipient(address).full_name;
    tokenize(&name)
        .into_iter()
        .filter(|t| t.chars().count() >= 3 && t.starts_with(char::is_uppercase))
        .map(String::from)
        .collect()
}

/// The rest of the one word of `words` that starts with `typed`.
fn finish<'a>(typed: &str, words: impl IntoIterator<Item = &'a String>) -> Option<String> {
    if typed.chars().count() < 2 {
        return None;
    }
    let mut fits = words.into_iter().filter(|w| w.starts_with(typed));
    let word = fits.next()?;
    let mut others = fits.filter(|w| *w != word);
    (others.next().is_none() && word.len() >= typed.len() + 2)
        .then(|| word[typed.len()..].to_string())
}

const BODY_CHARS: usize = 3000;
const MIN_TYPED: usize = 3;
const MAX_ORDER: usize = 3;
const MAX_WORDS: usize = 8;
/// Bounds runs of punctuation, which don't count as words.
const MAX_TOKENS: usize = 16;
const GREETING_CHARS: usize = 40;
const BITS: u32 = 21;
const MAX_LID: u32 = (1 << BITS) - 2;
/// The start of the body or a line.
const BREAK: &str = "\n";

#[derive(Default)]
struct Next {
    total: u32,
    /// (surface token, count), most frequent first.
    options: Vec<(u32, u32)>,
}

#[derive(Default)]
pub struct PhraseModel {
    vocab: Vec<String>,
    surface_ids: HashMap<String, u32>,
    /// Surface token → lowercase id used in contexts.
    lower_of: Vec<u32>,
    lower_ids: HashMap<String, u32>,
    next: HashMap<u64, Next>,
    /// (surface token, count) for words, most frequent first.
    words: Vec<(u32, u32)>,
    openings: Openings,
}

#[derive(Default)]
struct Openings {
    /// Recipient email → how the user opens mail to them alone.
    greetings: HashMap<String, Greetings>,
    /// Openings with the recipient's first name as `{first}`.
    templates: Tally,
}

#[derive(Default)]
struct Greetings {
    mails: u32,
    lines: Tally,
}

impl Greetings {
    /// Lines used in most mail to this person. One naming someone else (whoever answered a
    /// help desk) must have been used twice.
    fn likely<'a>(&'a self, first: &'a str) -> impl Iterator<Item = (&'a str, u32)> {
        self.lines.0.iter().filter_map(move |(line, &n)| {
            let other = templated(line, first).is_none()
                && tokenize(line)
                    .iter()
                    .skip(1)
                    .any(|t| t.starts_with(char::is_uppercase));
            (n * 2 > self.mails && (n >= 2 || !other)).then_some((line.as_str(), n))
        })
    }
}

#[derive(Default)]
struct Tally(HashMap<String, u32>);

impl Tally {
    fn add(&mut self, value: &str) {
        *self.0.entry(value.to_string()).or_default() += 1;
    }
}

impl PhraseModel {
    pub fn build(mail: Vec<SentMail>) -> Self {
        let mut model = Self::default();
        let mut pairs: HashMap<(u64, u32), u32> = HashMap::new();
        let mut totals: HashMap<u64, u32> = HashMap::new();
        let mut word_counts: HashMap<u32, u32> = HashMap::new();

        for SentMail { to, body, .. } in written(mail) {
            let body = own_text(&body);
            model.openings.learn(&to, body);
            let mut lids = vec![model.intern(BREAK).1];
            for token in tokenize(body) {
                let (sid, lid) = model.intern(token);
                if is_word(token) {
                    *word_counts.entry(sid).or_default() += 1;
                }
                for order in 1..=MAX_ORDER.min(lids.len()) {
                    if let Some(k) = key(&lids[lids.len() - order..]) {
                        *pairs.entry((k, sid)).or_default() += 1;
                        *totals.entry(k).or_default() += 1;
                    }
                }
                lids.push(lid);
            }
        }

        // A continuation seen once is never suggested on its own, so only values (addresses,
        // numbers), whose shared starts can be, keep single sightings.
        for ((k, sid), count) in pairs {
            if count >= 2 || is_value(&model.vocab[sid as usize]) {
                model.next.entry(k).or_default().options.push((sid, count));
            }
        }
        for (k, next) in &mut model.next {
            next.total = totals[k];
            next.options
                .sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        }
        model.words = word_counts.into_iter().filter(|w| w.1 >= 2).collect();
        model
            .words
            .sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        model
    }

    fn intern(&mut self, token: &str) -> (u32, u32) {
        if let Some(&sid) = self.surface_ids.get(token) {
            return (sid, self.lower_of[sid as usize]);
        }
        let lower = token.to_lowercase();
        let next_lid = self.lower_ids.len() as u32;
        let lid = *self.lower_ids.entry(lower).or_insert(next_lid);
        let sid = self.vocab.len() as u32;
        self.vocab.push(token.to_string());
        self.surface_ids.insert(token.to_string(), sid);
        self.lower_of.push(lid);
        (sid, lid)
    }

    /// The text to show after the caret, if a continuation is likely enough to be worth showing.
    pub fn complete(&self, request: &CompletionRequest, thread: &ThreadWords) -> Option<String> {
        let to: Vec<String> = request
            .to
            .iter()
            .flat_map(|field| crate::gmail::split_recipients(field))
            .collect();
        let openings = &self.openings;
        // A blank draft shows its placeholder; a word or two in, there's something to go on.
        if request.text.trim_start().chars().count() < MIN_TYPED {
            return None;
        }
        if let Some(rest) = openings.rest(&to, &request.text) {
            return Some(rest);
        }
        let mut names: Vec<String> = to
            .iter()
            .filter(|r| is_person(r))
            .flat_map(|r| name_parts(r))
            .collect();
        names.extend(thread.names.iter().cloned());
        self.continuation(&request.text, &names, thread)
    }

    /// Whether the user often writes a word starting with `typed`, so it's no cue for a thread word.
    fn writes_word_like(&self, typed: &str) -> bool {
        let typed = typed.to_lowercase();
        self.words
            .iter()
            .any(|&(sid, n)| n >= 5 && self.vocab[sid as usize].to_lowercase().starts_with(&typed))
    }

    /// `names` are the people on the thread, whose names are finished as they're typed.
    fn continuation(&self, text: &str, names: &[String], thread: &ThreadWords) -> Option<String> {
        let tokens = tokenize(text);
        let context: Vec<u32> = std::iter::once(BREAK)
            .chain(tokens.iter().copied())
            .map(|t| {
                self.lower_ids
                    .get(&t.to_lowercase())
                    .copied()
                    .unwrap_or(u32::MAX)
            })
            .collect();
        let last = tokens.last().copied();
        if text.ends_with(char::is_whitespace) {
            return self.extend(context, None, None);
        }
        // A word right before the caret may still be being typed, or may be finished.
        // A capitalised word after another ("Hey Er", "Thanks Ram") is likely a name.
        let named = tokens.len() >= 2 && is_word(tokens[tokens.len() - 2]);
        if let Some(word) = last.filter(|w| named && w.starts_with(char::is_uppercase))
            && let Some(rest) = finish(word, names)
        {
            return Some(rest);
        }
        match last {
            Some(word) if is_word(word) => self
                .extend(context[..context.len() - 1].to_vec(), None, Some(word))
                .or_else(|| {
                    finish(word, thread.words.keys()).filter(|_| !self.writes_word_like(word))
                })
                .or_else(|| self.extend(context, last, None)),
            _ => self.extend(context, last, None),
        }
    }

    /// Chains confident predictions after `context`, finishing `prefix` first if given.
    fn extend<'a>(
        &'a self,
        mut context: Vec<u32>,
        mut prev: Option<&'a str>,
        mut prefix: Option<&'a str>,
    ) -> Option<String> {
        let mut out = String::new();
        let mut words = 0;
        for _ in 0..MAX_TOKENS {
            if words == MAX_WORDS {
                break;
            }
            let sid = match self.predict(&context, prefix, out.is_empty()) {
                Some(Guess::Token(sid)) => sid,
                Some(Guess::Start(start)) => {
                    match prefix {
                        Some(typed) => out.push_str(&start[typed.len()..]),
                        None => {
                            if prev.is_some_and(|p| spaced(p, &start)) {
                                out.push(' ');
                            }
                            out.push_str(&start);
                        }
                    }
                    break;
                }
                None => break,
            };
            let token = self.vocab[sid as usize].as_str();
            if token == BREAK {
                break;
            }
            match prefix.take() {
                Some(typed) => out.push_str(&token[typed.len()..]),
                None => {
                    if prev.is_some_and(|p| spaced(p, token)) {
                        out.push(' ');
                    }
                    out.push_str(token);
                }
            }
            if is_word(token) {
                words += 1;
            }
            context.push(self.lower_of[sid as usize]);
            prev = Some(token);
            if matches!(token, "." | "!" | "?") {
                break;
            }
        }
        out.chars().any(char::is_alphanumeric).then_some(out)
    }

    /// The likeliest next token after `context`, starting with `prefix` when one is being typed.
    fn predict(&self, context: &[u32], prefix: Option<&str>, first: bool) -> Option<Guess> {
        let (min_count, min_share) = if first { (4, 0.7) } else { (3, 0.9) };
        // The typed word may already be finished, so it competes with the longer words it starts.
        let shares = |sid: u32| prefix.is_none_or(|p| self.vocab[sid as usize].starts_with(p));
        let longer = |sid: u32| prefix.is_none_or(|p| self.vocab[sid as usize].len() > p.len());
        // A single word of context is too loose to guess the next word, but it narrows a word
        // that's already started.
        let lowest = if prefix.is_some() { 1 } else { 2 };
        for order in (lowest..=MAX_ORDER.min(context.len())).rev() {
            let Some(next) = key(&context[context.len() - order..]).and_then(|k| self.next.get(&k))
            else {
                continue;
            };
            let total = match prefix {
                Some(_) => next
                    .options
                    .iter()
                    .filter(|o| shares(o.0))
                    .map(|o| o.1)
                    .sum(),
                None => next.total,
            };
            // Too little evidence at this order backs off to a shorter context.
            if let Some(&(sid, count)) = next.options.iter().find(|o| shares(o.0) && longer(o.0))
                && (count >= min_count || count >= 2 && is_value(&self.vocab[sid as usize]))
                && count as f32 >= min_share * total as f32
            {
                return Some(Guess::Token(sid));
            }
            // No one favourite, but enough of them start the same way: a link's site, a number's
            // area code.
            let sharing: Vec<_> = next.options.iter().filter(|o| shares(o.0)).collect();
            let count: u32 = sharing.iter().map(|o| o.1).sum();
            let start = sharing
                .iter()
                .map(|o| self.vocab[o.0 as usize].as_str())
                .reduce(common_start)
                .unwrap_or_default();
            let typed = prefix.map_or(0, str::len);
            if start.len() >= typed + 3
                && count >= min_count
                && count as f32 >= min_share * next.total as f32
            {
                return Some(Guess::Start(start.to_string()));
            }
        }
        // No context for it: finish a word the user writes often, if it's the clear favourite.
        let typed = prefix.filter(|p| p.chars().count() >= 3)?;
        let matching: Vec<_> = self.words.iter().filter(|w| shares(w.0)).collect();
        let &&(sid, count) = matching.iter().find(|w| longer(w.0))?;
        let rest: u32 = matching.iter().filter(|w| w.0 != sid).map(|w| w.1).sum();
        let long_enough = self.vocab[sid as usize].len() >= typed.len() + 2;
        (long_enough && count >= 4 && count > rest).then_some(Guess::Token(sid))
    }
}

impl Openings {
    fn learn(&mut self, to: &[String], body: &str) {
        let line = greeting_line(body).map(|l| l.replace('\u{a0}', " "));
        let line = line.as_deref();
        let [only] = to else { return };
        let person = parse_recipient(only);
        let known = self
            .greetings
            .entry(person.email.to_lowercase())
            .or_default();
        known.mails += 1;
        let Some(line) = line else { return };
        known.lines.add(line);
        if let Some(template) = templated(line, &person.first_name) {
            self.templates.add(&template);
        }
    }

    /// The rest of a greeting to this one person that `text` has begun ("Hey " → "Eric,").
    fn rest(&self, to: &[String], text: &str) -> Option<String> {
        let [only] = to else { return None };
        if text.contains('\n') || text.chars().count() > GREETING_CHARS {
            return None;
        }
        let person = parse_recipient(only);
        let known = self.greetings.get(&person.email.to_lowercase());
        let mut lines: Vec<(String, u32)> = known
            .into_iter()
            .flat_map(|g| {
                g.likely(&person.first_name)
                    .map(|(l, n)| (l.to_string(), n))
            })
            .collect();
        if self.greets_by_name(only) {
            let first = &person.first_name;
            lines.extend(
                self.templates
                    .0
                    .iter()
                    .map(|(t, &n)| (t.replace("{first}", first), n)),
            );
            // Typing an opener to someone is reason enough to offer their name.
            lines.extend(["Hi", "Hey", "Hello", "Dear"].map(|o| (format!("{o} {first},"), 0)));
        }
        let (line, _) = lines
            .iter()
            .filter(|(l, _)| l.len() > text.len() && l.starts_with(text))
            .max_by_key(|(_, n)| *n)?;
        // Just "H" could begin anything.
        text.contains(' ').then(|| line[text.len()..].to_string())
    }

    /// Whether `recipient` has a real first name the user calls them by: not one made up from
    /// the address, nor a company's name when the user greets whoever answers.
    fn greets_by_name(&self, recipient: &str) -> bool {
        if !is_person(recipient) {
            return false;
        }
        let person = parse_recipient(recipient);
        self.greetings
            .get(&person.email.to_lowercase())
            .is_none_or(|g| {
                g.lines.0.is_empty()
                    || g.lines
                        .0
                        .keys()
                        .any(|l| templated(l, &person.first_name).is_some())
            })
    }
}

enum Guess {
    Token(u32),
    /// The start shared by the likely tokens.
    Start(String),
}

fn common_start<'a>(a: &'a str, b: &str) -> &'a str {
    let end = a
        .char_indices()
        .zip(b.chars())
        .find(|((_, x), y)| x != y)
        .map_or(a.len().min(b.len()), |((i, _), _)| i);
    &a[..end]
}

/// Drops mail sent in bulk or by a site on the user's behalf: the same opening, many times.
pub fn written(mail: Vec<SentMail>) -> Vec<SentMail> {
    const OPENING: usize = 40;
    let opening = |m: &SentMail| -> Option<String> {
        let opening: String = own_text(&m.body).trim().chars().take(OPENING).collect();
        (opening.chars().count() == OPENING).then_some(opening)
    };
    let mut seen: HashMap<String, u32> = HashMap::new();
    for m in &mail {
        if let Some(o) = opening(m) {
            *seen.entry(o).or_default() += 1;
        }
    }
    mail.into_iter()
        .filter(|m| opening(m).is_none_or(|o| seen[&o] < 3))
        .collect()
}

/// What the user wrote, without the quoted or forwarded mail below it.
pub fn own_text(body: &str) -> &str {
    let mut end = body.len().min(BODY_CHARS);
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    let body = &body[..end];
    let mut offset = 0;
    let mut prev: Option<(usize, &str)> = None;
    for line in body.split_inclusive('\n') {
        let t = line.trim();
        let cut = if t.starts_with('>')
            || t.contains("-----Original Message-----")
            || t.starts_with("---------- Forwarded message")
        {
            Some(offset)
        } else if t.ends_with("wrote:") || t.ends_with("a écrit :") || t.ends_with("schrieb:") {
            // The attribution can wrap after the "On …" part.
            Some(match prev {
                Some((start, p)) if !t.starts_with("On ") && p.trim().starts_with("On ") => start,
                _ => offset,
            })
        } else {
            None
        };
        if let Some(cut) = cut {
            return body[..cut].trim_end();
        }
        prev = Some((offset, line));
        offset += line.len();
    }
    body.trim_end()
}

fn greeting_line(body: &str) -> Option<&str> {
    const SIGN_OFFS: &[&str] = &[
        "best",
        "thanks",
        "thank you",
        "cheers",
        "regards",
        "sincerely",
    ];
    let line = body.trim_start().lines().next()?.trim();
    let short = line.chars().count() <= GREETING_CHARS && line.split_whitespace().count() <= 5;
    // A mail that's only a sign-off ("Best,\nRania") opens with no greeting.
    let words = line.trim_end_matches([',', '!']).to_lowercase();
    let sign_off = SIGN_OFFS.iter().any(|s| words.starts_with(s));
    (short && !sign_off && (line.ends_with(',') || line.ends_with('!'))).then_some(line)
}

fn templated(line: &str, first_name: &str) -> Option<String> {
    let name = first_name.to_lowercase();
    let count = first_name.chars().count();
    if count == 0 {
        return None;
    }
    let boundary = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    line.char_indices().find_map(|(start, _)| {
        let mut rest = line[start..].char_indices();
        let end = rest.nth(count).map_or(line.len(), |(i, _)| start + i);
        let fits = line[start..end].chars().count() == count
            && line[start..end].to_lowercase() == name
            && boundary(line[..start].chars().next_back())
            && boundary(line[end..].chars().next());
        fits.then(|| format!("{}{{first}}{}", &line[..start], &line[end..]))
    })
}

fn key(context: &[u32]) -> Option<u64> {
    context.iter().try_fold(0u64, |k, &lid| {
        (lid <= MAX_LID).then_some((k << BITS) | (lid as u64 + 1))
    })
}

fn is_word(token: &str) -> bool {
    token.chars().any(char::is_alphanumeric)
}

/// An address or number: rarer than phrases but worth suggesting once seen twice.
fn is_value(token: &str) -> bool {
    token.contains('@') || token.chars().filter(char::is_ascii_digit).count() >= 5
}

/// The length of a phone number starting `text`: 7 to 15 digits with the usual separators.
fn phone_end(text: &str) -> Option<usize> {
    let first = text.chars().next()?;
    if !(first.is_ascii_digit() || first == '+' || first == '(') {
        return None;
    }
    let (mut end, mut digits, mut prev) = (0, 0, ' ');
    // Bounded so a long run of separators can't make tokenizing quadratic.
    for (i, c) in text.char_indices().take_while(|&(i, _)| i < 24) {
        let next = text[i + c.len_utf8()..].chars().next();
        let ok = match c {
            '0'..='9' => true,
            '+' => i == 0,
            '(' | ')' | '-' | '.' => {
                next.is_some_and(|n| n.is_ascii_digit() || n == ' ' || n == '(')
            }
            ' ' => prev != ' ' && next.is_some_and(|n| n.is_ascii_digit() || n == '('),
            _ => false,
        };
        if !ok {
            break;
        }
        if c.is_ascii_digit() {
            digits += 1;
            end = i + 1;
        }
        prev = c;
    }
    // A run with spaces or brackets is a phone number only when it's long enough to be one.
    let spaced = text[..end].contains([' ', '(', ')', '+']);
    // Not the start of a longer code like "1234567890ABC" or "1234567890-ABC".
    let mut rest = text[end..].chars();
    let whole = match rest.next() {
        Some(c) if c.is_alphanumeric() => false,
        Some('\'' | '’' | '-' | '.' | '@' | '_') => {
            !rest.next().is_some_and(char::is_alphanumeric)
        }
        _ => true,
    };
    ((7..=15).contains(&digits) && (spaced || digits >= 10) && whole).then_some(end)
}

/// Whether a space goes between `prev` and `token`.
fn spaced(prev: &str, token: &str) -> bool {
    if is_word(token) || matches!(token, "(" | "[") {
        !matches!(prev, BREAK | "(" | "[" | "/" | "$" | "#" | "@" | "\"" | "'")
    } else {
        false
    }
}

/// Words (with inner apostrophes, hyphens, dots and @), phone numbers whole, single
/// punctuation marks, and one break per run of newlines.
fn tokenize(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if let Some(end) = phone_end(&text[i..]) {
            out.push(&text[i..i + end]);
            while chars.peek().is_some_and(|&(j, _)| j < i + end) {
                chars.next();
            }
        } else if c == '\n' {
            if out.last() != Some(&BREAK) {
                out.push(&text[i..i + 1]);
            }
        } else if c.is_alphanumeric() {
            let mut end = i + c.len_utf8();
            while let Some(&(j, d)) = chars.peek() {
                if d.is_alphanumeric() {
                    end = j + d.len_utf8();
                    chars.next();
                } else if matches!(d, '\'' | '’' | '-' | '.' | '@' | '_') {
                    let mut ahead = chars.clone();
                    ahead.next();
                    if ahead.peek().is_some_and(|&(_, e)| e.is_alphanumeric()) {
                        chars.next();
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            out.push(&text[i..end]);
        } else if !c.is_whitespace() {
            out.push(&text[i..i + c.len_utf8()]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(to: &str, body: &str) -> SentMail {
        SentMail {
            to: vec![to.into()],
            body: body.into(),
            account_id: "a".into(),
            thread_id: "t".into(),
            sent_at: 0,
        }
    }

    fn ask(model: &PhraseModel, to: &str, text: &str) -> Option<String> {
        model.complete(
            &CompletionRequest {
                to: vec![to.into()],
                text: text.into(),
                ..Default::default()
            },
            &ThreadWords::default(),
        )
    }

    fn sample() -> PhraseModel {
        PhraseModel::build(vec![
            mail(
                "Sam Lee <sam@x.com>",
                "Hey Sam,\n\nLet me know if you have any questions.\n\nThanks,\nRania",
            ),
            mail(
                "Alex Kim <alex@x.com>",
                "Hi Alex,\n\nAttached is the invoice. Let me know if you have any questions.\n\nThanks,\nRania",
            ),
            mail(
                "Jo Park <jo@x.com>",
                "Hi Jo,\n\nLet me know if you have any questions.\n\nThanks,\nRania\n\nOn Mon, Oct 12, Jo wrote:\n> Can you send the deck?",
            ),
            mail(
                "Mia Chen <mia@x.com>",
                "Hi Mia,\n\nSounds good. Let me know if you have any questions.\n\nThanks,\nRania",
            ),
        ])
    }

    #[test]
    fn continues_a_phrase_the_user_writes_often() {
        let model = sample();
        assert_eq!(
            ask(&model, "ben@x.com", "Hi Ben,\n\nLet me").as_deref(),
            Some(" know if you have any questions.")
        );
    }

    #[test]
    fn finishes_the_word_being_typed() {
        let model = sample();
        assert_eq!(
            ask(&model, "ben@x.com", "Let me kn").as_deref(),
            Some("ow if you have any questions.")
        );
    }

    #[test]
    fn signs_off_with_the_users_name() {
        let model = sample();
        assert_eq!(
            ask(&model, "ben@x.com", "Done.\n\nThanks,\n").as_deref(),
            Some("Rania")
        );
    }

    #[test]
    fn stays_quiet_when_unsure() {
        let model = sample();
        assert_eq!(ask(&model, "ben@x.com", "The weather"), None);
        // A blank draft keeps its placeholder; two letters are too few to go on.
        assert_eq!(ask(&model, "Sam Lee <sam@x.com>", ""), None);
        assert_eq!(ask(&model, "Sam Lee <sam@x.com>", "He"), None);
    }

    #[test]
    fn finishes_a_known_recipients_greeting() {
        let model = sample();
        assert_eq!(
            ask(&model, "Sam Lee <sam@x.com>", "Hey ").as_deref(),
            Some("Sam,")
        );
    }

    #[test]
    fn finishes_a_new_recipients_greeting_with_the_usual_template() {
        let model = sample();
        assert_eq!(
            ask(&model, "Ben Ito <ben@x.com>", "Hi ").as_deref(),
            Some("Ben,")
        );
        assert_eq!(
            ask(&model, "Ben Ito <ben@x.com>, Sam <sam@x.com>", "Hi "),
            None
        );
        // A name guessed from the address isn't one to greet.
        assert_eq!(ask(&model, "admin@x.com", "Hi "), None);
    }

    #[test]
    fn templates_names_whose_case_changes_byte_length() {
        assert_eq!(
            templated("Hi ȺȺ K,", "ȺȺ").as_deref(),
            Some("Hi {first} K,")
        );
        assert_eq!(templated("Hi Sam,", "sam").as_deref(), Some("Hi {first},"));
        assert_eq!(templated("Hi Samantha,", "Sam"), None);
    }

    #[test]
    fn keeps_short_replies_in_any_script() {
        let reply = "ありがとうございます。よろしくお願いします。";
        let sent = (0..3).map(|_| mail("a@x.com", reply)).collect();
        assert_eq!(written(sent).len(), 3);
    }

    #[test]
    fn stops_on_endless_punctuation() {
        let sent = (0..3)
            .map(|i| mail("a@x.com", &format!("Note {i}\n----------")))
            .collect();
        assert_eq!(ask(&PhraseModel::build(sent), "a@x.com", "---"), None);
    }

    #[test]
    fn learns_nothing_from_mail_sent_in_bulk() {
        let notice =
            "Howdy! Your site at https://example.com has been updated to the latest version.";
        let model = PhraseModel::build((0..5).map(|_| mail("admin@x.com", notice)).collect());
        assert_eq!(ask(&model, "admin@x.com", "Howdy! Your"), None);
    }

    #[test]
    fn ignores_quoted_mail() {
        let model = sample();
        assert_eq!(ask(&model, "ben@x.com", "Can you send"), None);
        assert_eq!(
            own_text("Sure.\n\nOn Mon, Oct 12, 2026 at 9:00 AM Jo Park <jo@x.com>\nwrote:\n> hi"),
            "Sure."
        );
        assert_eq!(
            own_text("Yes\n---------- Forwarded message ---------\nFrom: a"),
            "Yes"
        );
    }

    #[test]
    fn tokenizes_phone_numbers_whole() {
        assert_eq!(
            tokenize("Call +1 (514) 555-0199 today."),
            ["Call", "+1 (514) 555-0199", "today", "."]
        );
        assert_eq!(
            tokenize("on Oct 12 2026 at 3"),
            ["on", "Oct", "12", "2026", "at", "3"]
        );
        assert_eq!(tokenize("514-555-0199"), ["514-555-0199"]);
    }

    #[test]
    fn suggests_a_number_the_user_gave_twice() {
        let sent = (0..2)
            .map(|i| {
                mail(
                    "a@x.com",
                    &format!("Note {i}. You can reach me at 514-555-0199 anytime."),
                )
            })
            .collect();
        let model = PhraseModel::build(sent);
        assert_eq!(
            ask(&model, "b@x.com", "You can reach me at").as_deref(),
            Some(" 514-555-0199")
        );
    }

    #[test]
    fn suggests_where_numbers_agree() {
        let sent = (0..4)
            .map(|i| mail("a@x.com", &format!("Dial 514-555-01{i}9 today")))
            .collect();
        let model = PhraseModel::build(sent);
        assert_eq!(
            ask(&model, "b@x.com", "Dial").as_deref(),
            Some(" 514-555-01")
        );
    }

    #[test]
    fn suggests_where_links_agree() {
        let sent = (0..4)
            .map(|i| {
                mail(
                    "a@x.com",
                    &format!("Here: https://drive.google.com/file/d/{i}abc/view"),
                )
            })
            .collect();
        let model = PhraseModel::build(sent);
        assert_eq!(
            ask(&model, "b@x.com", "Here: https://dr").as_deref(),
            Some("ive.google.com/file/d/")
        );
    }

    #[test]
    fn keeps_a_code_that_starts_like_a_phone_number_whole() {
        assert_eq!(
            tokenize("Ref 1234567890ABC."),
            ["Ref", "1234567890ABC", "."]
        );
        assert_eq!(tokenize("Ref 1234567890-ABC"), ["Ref", "1234567890-ABC"]);
        assert_eq!(tokenize(&"(".repeat(50)).len(), 50);
    }

    #[test]
    fn tokenizes_words_with_inner_marks() {
        assert_eq!(
            tokenize("Don't e-mail sam@x.com, ok?\n\n3.5"),
            ["Don't", "e-mail", "sam@x.com", ",", "ok", "?", "\n", "3.5"]
        );
    }

    #[test]
    fn finishes_names_and_codes_from_the_thread() {
        let thread = ThreadWords::new(&[ThreadMail {
            from: "Priya Ramanathan <priya@acme.com>".into(),
            body: "Hello. Mark from Hargreaves asked about invoice INV-20931.\n\nThanks".into(),
        }]);
        let model = PhraseModel::default();
        let ask = |text: &str| {
            model.complete(
                &CompletionRequest {
                    text: text.into(),
                    ..Default::default()
                },
                &thread,
            )
        };
        assert_eq!(ask("Thanks Pri").as_deref(), Some("ya"));
        assert_eq!(ask("I told Harg").as_deref(), Some("reaves"));
        assert_eq!(ask("Paid INV").as_deref(), Some("-20931"));
        // Sentence-start words aren't names; one letter is too little to go on.
        assert_eq!(ask("Hel"), None);
        assert_eq!(ask("Thanks P"), None);
    }

    #[test]
    fn finishes_the_recipients_name() {
        // The user writes "error" often, which mustn't hide a name.
        let model = PhraseModel::build(
            (0..6)
                .map(|_| mail("x@y.com", "There was an error in the export."))
                .collect(),
        );
        let ask = |text: &str| {
            model.complete(
                &CompletionRequest {
                    to: vec!["Eric Broad <eric@acme.com>".into()],
                    text: text.into(),
                    ..Default::default()
                },
                &ThreadWords::default(),
            )
        };
        assert_eq!(ask("Hey Er").as_deref(), Some("ic,"));
        assert_eq!(ask("Thanks Bro").as_deref(), Some("ad"));
        // At a sentence start it's more likely another word.
        assert_eq!(ask("Done.\n\nEr"), None);
    }

    #[test]
    fn finishes_a_greeting_once_its_begun() {
        let model = PhraseModel::build(
            (0..4)
                .map(|i| mail(&format!("Sam <s{i}@x.com>"), "Hey Sam!\n\nSee you then."))
                .collect(),
        );
        let ask = |text: &str| {
            model.complete(
                &CompletionRequest {
                    to: vec!["Eric Broad <eric@acme.com>".into()],
                    text: text.into(),
                    ..Default::default()
                },
                &ThreadWords::default(),
            )
        };
        assert_eq!(ask("Hey ").as_deref(), Some("Eric!"));
        assert_eq!(ask("Hey Er").as_deref(), Some("ic!"));
        assert_eq!(ask("Hello ").as_deref(), Some("Eric,"));
    }

    #[test]
    fn doesnt_greet_a_team_by_name() {
        let model = PhraseModel::default();
        let ask = |to: &str| {
            let request = CompletionRequest {
                to: vec![to.into()],
                text: "Hi ".into(),
                ..Default::default()
            };
            model.complete(&request, &ThreadWords::default())
        };
        assert_eq!(ask("Eric Broad <eric@acme.com>").as_deref(), Some("Eric,"));
        assert_eq!(ask("Wealthsimple Support <support@ws.com>"), None);
        assert_eq!(
            ask("Google Ad Manager <admanager-noreply@google.com>"),
            None
        );
        assert_eq!(ask("\"mymind, Inc.\" <help@mymind.com>"), None);
        assert_eq!(ask("Every <hello@every.to>"), None);
        assert_eq!(
            ask("Thomas <thomas@roaniris.co>").as_deref(),
            Some("Thomas,")
        );
    }

    #[test]
    fn finishes_the_recipients_name_over_other_names() {
        let mut sent: Vec<_> = (0..5)
            .map(|_| mail("Rolen <rolen@x.com>", "Hey Rolen,\n\nok"))
            .collect();
        sent.push(mail("Rania Haddad <rania@x.com>", "Best,\nRania H."));
        let model = PhraseModel::build(sent);
        let request = CompletionRequest {
            to: vec!["Rania Haddad <rania@x.com>,".into()],
            text: "Hey R".into(),
            ..Default::default()
        };
        assert_eq!(
            model.complete(&request, &ThreadWords::default()).as_deref(),
            Some("ania,")
        );
    }

    #[test]
    fn leaves_a_word_that_fits_two_thread_words() {
        let thread = ThreadWords::new(&[ThreadMail {
            from: "a@b.com".into(),
            body: "Ask Marcus or Martina.".into(),
        }]);
        let request = CompletionRequest {
            text: "Tell Mar".into(),
            ..Default::default()
        };
        assert_eq!(PhraseModel::default().complete(&request, &thread), None);
    }
}
