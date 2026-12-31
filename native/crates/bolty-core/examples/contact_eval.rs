//! Replays recipients of the newest sent mail against contact search, seeing only older mail.
//! Usage: cargo run --release -p bolty-core --example contact_eval -- <copy of bolty.sqlite3>
//! `N` sets how many sent messages to replay (default 300).
use std::path::Path;

use bolty_core::store::{Db, threads};
use bolty_model::snippets::parse_recipient;

fn main() {
    let path = std::env::args().nth(1).expect("db path");
    let db = Db::open(Path::new(&path)).unwrap();
    // `Q` prints what typing it shows now.
    if let Ok(q) = std::env::var("Q") {
        let found = db
            .read_blocking(move |c| {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_millis() as i64;
                threads::search_contacts(c, &q, 6, now)
            })
            .unwrap();
        for c in found {
            println!("{} <{}>", c.name, c.email);
        }
        return;
    }
    let n: u32 = std::env::var("N").map_or(300, |n| n.parse().unwrap());
    let sent: Vec<(String, i64)> = db
        .read_blocking(move |c| {
            let mut stmt = c.prepare(
                "SELECT to_addrs, received_at FROM messages
                 WHERE from_email IN (SELECT lower(email) FROM accounts)
                   AND label_ids LIKE '%\"SENT\"%' AND label_ids NOT LIKE '%\"DRAFT\"%'
                 ORDER BY received_at DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map([n], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .unwrap();

    // [typed letters][email, name] → (asks, top 1, top 6, reciprocal rank sum)
    let mut stats = [[(0u32, 0u32, 0u32, 0f64); 2]; 3];
    let mut misses = Vec::new();
    for (to, at) in sent {
        let to: Vec<String> = serde_json::from_str(&to).unwrap_or_default();
        let Some(first) = to.first() else { continue };
        let person = parse_recipient(first);
        let email = person.email.to_lowercase();
        if email.is_empty() {
            continue;
        }
        for (kind, source) in [email.clone(), person.first_name.to_lowercase()]
            .into_iter()
            .enumerate()
        {
            for k in 1..=3 {
                let typed: String = source.chars().take(k).collect();
                if typed.chars().count() < k {
                    continue;
                }
                let found = db
                    .read_blocking({
                        let typed = typed.clone();
                        move |c| threads::search_contacts(c, &typed, 6, at)
                    })
                    .unwrap();
                let rank = found.iter().position(|c| c.email.to_lowercase() == email);
                let s = &mut stats[k - 1][kind];
                s.0 += 1;
                if rank == Some(0) {
                    s.1 += 1;
                }
                if let Some(r) = rank {
                    s.2 += 1;
                    s.3 += 1.0 / (r + 1) as f64;
                }
                if k == 2 && kind == 0 && rank != Some(0) && misses.len() < 15 {
                    let shown: Vec<_> = found.iter().map(|c| c.email.as_str()).collect();
                    misses.push(format!("{typed:?} want {email} got {shown:?}"));
                }
            }
        }
    }
    for (k, row) in stats.iter().enumerate() {
        for (kind, &(asks, top1, top6, rr)) in row.iter().enumerate() {
            let asks = asks.max(1) as f64;
            println!(
                "{} letter(s) of {}: top1 {:.1}%  top6 {:.1}%  MRR {:.3}",
                k + 1,
                ["email", "first name"][kind],
                100.0 * top1 as f64 / asks,
                100.0 * top6 as f64 / asks,
                rr / asks
            );
        }
    }
    if std::env::var("MISSES").is_ok() {
        for m in misses {
            println!("  miss {m}");
        }
    }
}
