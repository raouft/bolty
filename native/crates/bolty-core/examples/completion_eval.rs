//! Replays the newest 100 sent messages against a model learned from older ones.
//! Usage: cargo run --release -p bolty-core --example completion_eval -- <copy of bolty.sqlite3>
//! `N` sets how many sent messages to read (default 900).
use std::path::Path;
use std::time::Instant;

use bolty_core::store::{Db, threads};
use bolty_model::autocomplete::{CompletionRequest, PhraseModel, ThreadWords, own_text, written};

fn main() {
    let path = std::env::args().nth(1).expect("db path");
    let db = Db::open(Path::new(&path)).unwrap();
    let n = std::env::var("N").map_or(900, |n| n.parse().unwrap());
    let sent = || db.read_blocking(|c| threads::sent_mail(c, n)).unwrap();
    let mut mail = written(sent());
    println!("written: {}", mail.len());
    // `OFF` tests an older window, learning only from mail older still.
    let off = std::env::var("OFF").map_or(0, |n| n.parse().unwrap());
    let test: Vec<_> = mail.drain(..off + 100).skip(off).collect();
    let cutoff = test.iter().map(|m| m.sent_at).min().unwrap();
    // Unfiltered, as the engine gives it, so the model sees what was sent first in each thread.
    let train: Vec<_> = sent().into_iter().filter(|m| m.sent_at < cutoff).collect();
    let t = Instant::now();
    let model = PhraseModel::build(train);
    println!("build: {:?}", t.elapsed());

    let (mut asks, mut shown, mut right, mut saved, mut typed) = (0, 0, 0, 0, 0);
    let (mut facts_shown, mut facts_right, mut facts_saved) = (0, 0, 0);
    let (mut thread_shown, mut thread_right, mut thread_saved) = (0, 0, 0);
    let mut worst = std::time::Duration::ZERO;
    let mut total = std::time::Duration::ZERO;
    let mut samples = Vec::new();
    for m in &test {
        // Pasted or HTML mail has no-break spaces the user typed as spaces.
        let body = own_text(&m.body).replace('\u{a0}', " ");
        let body = body.as_str();
        typed += body.len();
        // The thread as it stood when this reply was sent.
        let thread = ThreadWords::new(
            &db.read_blocking(|c| threads::thread_mail(c, &m.account_id, &m.thread_id, m.sent_at))
                .unwrap(),
        );
        let none = ThreadWords::default();
        let ask_with = |text: &str, thread: &ThreadWords| {
            model.complete(
                &CompletionRequest {
                    to: m.to.clone(),
                    text: text.into(),
                    ..Default::default()
                },
                thread,
            )
        };
        let ask = |text: &str| ask_with(text, &thread);
        let mut i = 0;
        while i < body.len() {
            let c = body[i..].chars().next().unwrap();
            i += c.len_utf8();
            let before = &body[..i];
            let at_space = c == ' ' || c == '\n';
            let mid = c.is_alphanumeric()
                && body[..i]
                    .chars()
                    .rev()
                    .take_while(|c| c.is_alphanumeric())
                    .count()
                    == 2;
            if !(at_space || mid) {
                continue;
            }
            asks += 1;
            let t = Instant::now();
            let s = ask(before);
            let e = t.elapsed();
            total += e;
            worst = worst.max(e);
            if let Some(s) = s {
                shown += 1;
                let from_thread = ask_with(before, &none).as_ref() != Some(&s);
                if from_thread {
                    thread_shown += 1;
                    if std::env::var("THREAD").is_ok() {
                        let left: String = before
                            .chars()
                            .rev()
                            .take(25)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect();
                        println!(
                            "  thread {left:?} -> {s:?} ok={}",
                            body[i..].starts_with(&s)
                        );
                    }
                }
                let fact = s.contains('@')
                    || s.contains("://")
                    || s.chars().filter(char::is_ascii_digit).count() >= 5;
                if fact {
                    facts_shown += 1;
                    if std::env::var("FACTS").is_ok() {
                        let left: String = before
                            .chars()
                            .rev()
                            .take(25)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect();
                        println!("  fact {left:?} -> {s:?} ok={}", body[i..].starts_with(&s));
                    }
                }
                if body[i..].starts_with(&s) {
                    if std::env::var("DUMP").is_ok() {
                        println!(
                            "  right {:?} -> {s:?}",
                            before.chars().rev().take(20).collect::<String>()
                        );
                    }
                    right += 1;
                    saved += s.len();
                    if from_thread {
                        thread_right += 1;
                        thread_saved += s.len();
                    }
                    if fact {
                        facts_right += 1;
                        facts_saved += s.len();
                    }
                    // Accepted: the writer continues after it.
                    i += s.len();
                } else if samples.len() < std::env::var("MISSES").map_or(12, |n| n.parse().unwrap())
                {
                    let left: String = before
                        .chars()
                        .rev()
                        .take(30)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    let actual: String = body[i..].chars().take(30).collect();
                    samples.push(format!("{left:?} -> {s:?} (actual {actual:?})"));
                }
            }
        }
    }
    println!(
        "asks {asks}, shown {shown} ({:.1}%), right {right} ({:.1}% of shown)",
        100.0 * shown as f64 / asks as f64,
        100.0 * right as f64 / shown.max(1) as f64
    );
    println!(
        "chars saved {saved} of {typed} typed ({:.2}%)",
        100.0 * saved as f64 / typed as f64
    );
    println!("facts shown {facts_shown}, right {facts_right}, chars saved {facts_saved}");
    println!("thread shown {thread_shown}, right {thread_right}, chars saved {thread_saved}");
    println!(
        "latency avg {:?}, worst {:?}",
        total / asks.max(1) as u32,
        worst
    );
    for s in samples {
        println!("  miss: {s}");
    }
}
