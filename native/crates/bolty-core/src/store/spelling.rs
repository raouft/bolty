//! Second chances for a search that found nothing: words one letter away from the ones typed.

use std::collections::BTreeSet;

use bolty_model::search::{SearchTerm, SearchText};
use rusqlite::Connection;

use super::db::StoreResult;
use super::threads::indexed;

/// Shorter words are one letter away from too many others.
const MIN_LETTERS: usize = 4;
const MAX_LETTERS: usize = 32;
/// A pasted paragraph isn't worth thousands of lookups.
const MAX_WORDS: usize = 24;
/// Neighbours looked up at once.
const BATCH: usize = 32;

/// Whether some word in it may be misspelled. Quoted text means just what it says.
pub fn can_respell(term: &SearchTerm) -> bool {
    match term {
        SearchTerm::All(terms) | SearchTerm::Any(terms) => terms.iter().any(can_respell),
        SearchTerm::Text(t) => !t.exact && words(&t.text).next().is_some(),
        _ => false,
    }
}

/// Replaces the words no mail has, or `None` if there is nothing to replace them with.
pub fn respell_unknown(
    conn: &Connection,
    terms: &[SearchTerm],
) -> StoreResult<Option<Vec<SearchTerm>>> {
    let mut left = MAX_WORDS;
    unknown(conn, terms, &mut left)
}

fn unknown(
    conn: &Connection,
    terms: &[SearchTerm],
    left: &mut usize,
) -> StoreResult<Option<Vec<SearchTerm>>> {
    let mut out = terms.to_vec();
    let mut changed = false;
    for term in &mut out {
        let new = match term {
            SearchTerm::All(t) => unknown(conn, t, left)?.map(SearchTerm::All),
            SearchTerm::Any(t) => unknown(conn, t, left)?.map(SearchTerm::Any),
            SearchTerm::Text(t) if !t.exact => {
                let mut new = None;
                for word in words(&t.text) {
                    if *left > 0 && indexed(conn, t.field, &[word.into()], true)?.is_empty() {
                        *left -= 1;
                        new = respell(conn, t, word)?;
                        break;
                    }
                }
                new
            }
            _ => None,
        };
        if let Some(new) = new {
            *term = new;
            changed = true;
        }
    }
    Ok(changed.then_some(out))
}

/// Every word is in some mail, but no mail has them all: lets any one of them be misspelled.
pub fn respell_one_of(
    conn: &Connection,
    terms: &[SearchTerm],
) -> StoreResult<Option<Vec<SearchTerm>>> {
    let (texts, mut rest): (Vec<_>, Vec<_>) = terms
        .iter()
        .cloned()
        .partition(|t| matches!(t, SearchTerm::Text(_)));
    if texts.len() < 2 || texts.len() > MAX_WORDS {
        return Ok(None);
    }
    let mut any = Vec::new();
    for (i, term) in texts.iter().enumerate() {
        let SearchTerm::Text(t) = term else { continue };
        if t.exact {
            continue;
        }
        for word in words(&t.text) {
            if let Some(new) = respell(conn, t, word)? {
                let mut all = texts.clone();
                all[i] = new;
                any.push(SearchTerm::All(all));
            }
        }
    }
    if any.is_empty() {
        return Ok(None);
    }
    rest.push(SearchTerm::Any(any));
    Ok(Some(rest))
}

/// `text` with `word` in it replaced by each word one letter away that some mail has.
fn respell(conn: &Connection, text: &SearchText, word: &str) -> StoreResult<Option<SearchTerm>> {
    let near = one_letter_away(word, known_start(conn, text, word)?);
    // Whole words first; failing that, the start of one, as the word may be unfinished.
    for prefix in [false, true] {
        let mut found = Vec::new();
        for batch in near.chunks(BATCH) {
            for candidate in indexed(conn, text.field, batch, prefix)? {
                found.push(SearchTerm::Text(SearchText {
                    text: text.text.replacen(word, candidate, 1),
                    ..text.clone()
                }));
            }
        }
        if !found.is_empty() {
            return Ok(Some(SearchTerm::Any(found)));
        }
    }
    Ok(None)
}

/// How many of the word's first letters some mail's word starts with too. The slip is among them or
/// right after: past that point every correction would keep a start no word has.
fn known_start(conn: &Connection, text: &SearchText, word: &str) -> StoreResult<usize> {
    let letters: Vec<char> = word.to_lowercase().chars().collect();
    let (mut known, mut unknown) = (0, letters.len() + 1);
    while unknown - known > 1 {
        let middle = (known + unknown) / 2;
        let start: String = letters[..middle].iter().collect();
        if indexed(conn, text.field, &[start], true)?.is_empty() {
            unknown = middle;
        } else {
            known = middle;
        }
    }
    Ok(known)
}

/// Words as the index splits them, leaving out numbers: another number is another thing.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| {
        let letters = w.chars().count();
        let digits = w.chars().filter(|c| c.is_numeric()).count();
        (MIN_LETTERS..=MAX_LETTERS).contains(&letters) && digits * 2 < letters
    })
}

/// One letter missing, extra or wrong, or two neighbours swapped, after at most `last` right ones.
fn one_letter_away(word: &str, last: usize) -> Vec<String> {
    let letters: Vec<char> = word.to_lowercase().chars().collect();
    let mut near = BTreeSet::new();
    for i in 0..=letters.len().min(last) {
        let (before, after) = letters.split_at(i);
        let mut add = |middle: &[char], after: &[char]| {
            near.insert(before.iter().chain(middle).chain(after).collect());
        };
        for c in 'a'..='z' {
            add(&[c], after);
            if let [_, rest @ ..] = after {
                add(&[c], rest);
            }
        }
        if let [_, rest @ ..] = after {
            add(&[], rest);
        }
        if let [a, b, rest @ ..] = after {
            add(&[*b, *a], rest);
        }
    }
    near.remove(&letters.iter().collect::<String>());
    near.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_every_single_slip() {
        let near = one_letter_away("Invoice", 7);
        for slip in [
            "nvoice", "invoic", "invoicce", "invoicex", "inboice", "invoiec", "xinvoice",
        ] {
            assert!(near.iter().any(|n| n == slip), "{slip}");
        }
        for far in ["invoice", "nvoic", "inovcie"] {
            assert!(!near.iter().any(|n| n == far), "{far}");
        }
    }

    #[test]
    fn numbers_and_short_words_stay_as_typed() {
        let left: Vec<&str> = words("the 20260412 inv0ice a1234 bob@example.com").collect();
        assert_eq!(left, ["inv0ice", "example"]);
    }
}
