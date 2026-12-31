//! Typed times for send later and reminders: "8 am", "3 days", "aug 7", "fri 3pm", "tomorrow".
//! Local wall-clock time in and out, like the snooze presets, so this stays sans-IO.

use chrono::{
    Datelike, Days, Duration, Months, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Weekday,
};

/// When a day is named without a time.
const MORNING: u32 = 8;

#[derive(Debug, PartialEq)]
enum Token {
    Number(u32),
    /// "8:30" as hour and minute.
    Clock(u32, u32),
    /// "8/7" or "8/7/2027" as month, day and maybe year.
    Slash(u32, u32, Option<i32>),
    Word(String),
}

fn tokens(text: &str) -> Option<Vec<Token>> {
    let mut out = Vec::new();
    for word in text
        .to_lowercase()
        .split(|c: char| c.is_whitespace() || c == ',')
    {
        // "8am", "3d" and "7th" split where digits meet letters.
        let mut rest = word;
        while !rest.is_empty() {
            let digits = rest.starts_with(|c: char| c.is_ascii_digit());
            let end = rest
                .find(|c: char| {
                    if digits {
                        !(c.is_ascii_digit() || c == ':' || c == '/')
                    } else {
                        c.is_ascii_digit()
                    }
                })
                .unwrap_or(rest.len());
            let (part, tail) = rest.split_at(end);
            rest = tail;
            out.push(if digits {
                number(part)?
            } else {
                Token::Word(part.trim_matches('.').into())
            });
        }
    }
    Some(out)
}

fn number(part: &str) -> Option<Token> {
    if let Some((h, m)) = part.split_once(':') {
        return Some(Token::Clock(h.parse().ok()?, m.parse().ok()?));
    }
    let pieces: Vec<&str> = part.split('/').collect();
    match pieces[..] {
        [n] => Some(Token::Number(n.parse().ok()?)),
        [m, d] => Some(Token::Slash(m.parse().ok()?, d.parse().ok()?, None)),
        [m, d, y] => {
            let y: i32 = y.parse().ok()?;
            Some(Token::Slash(
                m.parse().ok()?,
                d.parse().ok()?,
                Some(if y < 100 { 2000 + y } else { y }),
            ))
        }
        _ => None,
    }
}

fn month(word: &str) -> Option<u32> {
    let months = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let full = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    months
        .iter()
        .zip(full)
        .position(|(short, long)| {
            word == *short || word == long || (word == "sept" && *short == "sep")
        })
        .map(|i| i as u32 + 1)
}

fn weekday(word: &str) -> Option<Weekday> {
    Some(match word {
        "mon" | "monday" => Weekday::Mon,
        "tue" | "tues" | "tuesday" => Weekday::Tue,
        "wed" | "weds" | "wednesday" => Weekday::Wed,
        "thu" | "thur" | "thurs" | "thursday" => Weekday::Thu,
        "fri" | "friday" => Weekday::Fri,
        "sat" | "saturday" => Weekday::Sat,
        "sun" | "sunday" => Weekday::Sun,
        _ => return None,
    })
}

enum Unit {
    Minutes,
    Hours,
    Days,
    Weeks,
    Months,
}

fn unit(word: &str) -> Option<Unit> {
    Some(match word {
        "m" | "min" | "mins" | "minute" | "minutes" => Unit::Minutes,
        "h" | "hr" | "hrs" | "hour" | "hours" => Unit::Hours,
        "d" | "day" | "days" => Unit::Days,
        "w" | "wk" | "wks" | "week" | "weeks" => Unit::Weeks,
        "mo" | "mos" | "month" | "months" => Unit::Months,
        _ => return None,
    })
}

/// The next `day` after `from`, a week on when `from` is that day.
fn next(from: NaiveDate, day: Weekday) -> Option<NaiveDate> {
    let ahead =
        (7 + day.num_days_from_monday() as u64 - from.weekday().num_days_from_monday() as u64) % 7;
    from.checked_add_days(Days::new(if ahead == 0 { 7 } else { ahead }))
}

/// A month and day without a year: this year, or next once it has passed.
fn upcoming(today: NaiveDate, month: u32, day: u32) -> Option<NaiveDate> {
    let this = NaiveDate::from_ymd_opt(today.year(), month, day)?;
    if this >= today {
        Some(this)
    } else {
        NaiveDate::from_ymd_opt(today.year() + 1, month, day)
    }
}

/// The hour and minute typed, and whether am or pm was said.
struct Time {
    hour: u32,
    minute: u32,
    meridiem: Option<bool>,
}

impl Time {
    /// "5" means 5 pm and "9" means 9 am, as people book their day.
    fn guess(&self) -> Option<NaiveTime> {
        let hour = match self.meridiem {
            Some(_) if !(1..=12).contains(&self.hour) => return None,
            Some(pm) => (self.hour % 12) + if pm { 12 } else { 0 },
            None if (1..=7).contains(&self.hour) => self.hour + 12,
            None => self.hour,
        };
        NaiveTime::from_hms_opt(hour, self.minute, 0)
    }

    /// The other reading of an hour without am or pm, if it has one.
    fn other(&self) -> Option<NaiveTime> {
        if self.meridiem.is_some() || !(1..=12).contains(&self.hour) {
            return None;
        }
        NaiveTime::from_hms_opt((self.guess()?.hour() + 12) % 24, self.minute, 0)
    }
}

/// What a typed time means: a wall-clock time, or a stretch from now ("2 hours").
#[derive(Debug, PartialEq)]
pub enum When {
    At(NaiveDateTime),
    In(Duration),
}

/// When `text` means at local time `now`. `ahead` says whether a wall-clock time is still to
/// come, which only the caller's timezone knows around a clock change. None for anything it
/// doesn't understand or that's past.
pub fn parse_when(
    text: &str,
    now: NaiveDateTime,
    ahead: impl Fn(NaiveDateTime) -> bool,
) -> Option<When> {
    let tokens = tokens(text)?;
    let today = now.date();
    let mut date: Option<NaiveDate> = None;
    let mut time: Option<Time> = None;
    // "1 hour 30 min" and "2 weeks 3 days" add up.
    let mut months = 0u32;
    let mut days = 0u64;
    let mut span = Duration::zero();
    let mut add = |unit: Unit, n: u32| -> Option<()> {
        match unit {
            Unit::Minutes => span = span.checked_add(&Duration::try_minutes(n.into())?)?,
            Unit::Hours => span = span.checked_add(&Duration::try_hours(n.into())?)?,
            Unit::Days => days = days.checked_add(n.into())?,
            Unit::Weeks => days = days.checked_add(u64::from(n).checked_mul(7)?)?,
            Unit::Months => months = months.checked_add(n)?,
        }
        Some(())
    };
    let mut i = 0;
    let word = |i: usize| match tokens.get(i) {
        Some(Token::Word(w)) => Some(w.as_str()),
        _ => None,
    };
    let meridiem = |i: usize| match word(i) {
        Some("am" | "a") => Some(false),
        Some("pm" | "p") => Some(true),
        _ => None,
    };
    while i < tokens.len() {
        match &tokens[i] {
            Token::Number(n) => {
                let n = *n;
                if let Some(u) = word(i + 1).and_then(unit) {
                    add(u, n)?;
                    i += 2;
                } else if let Some(m) = word(i + 1).and_then(month) {
                    date = Some(upcoming(today, m, n)?);
                    i += 2;
                } else if let Some(pm) = meridiem(i + 1) {
                    time = Some(Time {
                        hour: n,
                        minute: 0,
                        meridiem: Some(pm),
                    });
                    i += 2;
                } else if matches!(word(i + 1), Some("st" | "nd" | "rd" | "th")) {
                    // "the 7th": that day of this month, or next.
                    let first = today.with_day(1)?;
                    let this = first.with_day(n);
                    date = match this {
                        Some(d) if d >= today => Some(d),
                        _ => first.checked_add_months(Months::new(1))?.with_day(n),
                    };
                    i += 2;
                } else {
                    time = Some(Time {
                        hour: n,
                        minute: 0,
                        meridiem: None,
                    });
                    i += 1;
                }
            }
            Token::Clock(h, m) => {
                time = Some(Time {
                    hour: *h,
                    minute: *m,
                    meridiem: meridiem(i + 1),
                });
                i += if meridiem(i + 1).is_some() { 2 } else { 1 };
            }
            Token::Slash(m, d, y) => {
                date = Some(match y {
                    Some(y) => NaiveDate::from_ymd_opt(*y, *m, *d)?,
                    None => upcoming(today, *m, *d)?,
                });
                i += 1;
            }
            Token::Word(w) => {
                let w = w.as_str();
                if let Some(m) = month(w) {
                    let Some(Token::Number(d)) = tokens.get(i + 1) else {
                        return None;
                    };
                    if let Some(Token::Number(y)) = tokens.get(i + 2)
                        && *y >= 1000
                    {
                        date = Some(NaiveDate::from_ymd_opt(*y as i32, m, *d)?);
                        i += 3;
                    } else {
                        date = Some(upcoming(today, m, *d)?);
                        i += 2;
                    }
                    continue;
                }
                if let Some(day) = weekday(w) {
                    date = Some(next(today, day)?);
                } else if let Some(u) =
                    unit(w).filter(|_| matches!(word(i.wrapping_sub(1)), Some("a" | "an" | "next")))
                {
                    // "a week", "next month"; next week starts on Monday.
                    match u {
                        Unit::Weeks if word(i.wrapping_sub(1)) == Some("next") => {
                            date = Some(next(today, Weekday::Mon)?)
                        }
                        u => add(u, 1)?,
                    }
                } else {
                    match w {
                        "today" => date = Some(today),
                        "tonight" => {
                            date = Some(today);
                            time.get_or_insert(Time {
                                hour: 8,
                                minute: 0,
                                meridiem: Some(true),
                            });
                        }
                        "tomorrow" | "tmrw" | "tmr" | "tom" => date = Some(today.succ_opt()?),
                        "weekend" => date = Some(next(today, Weekday::Sat)?),
                        "noon" => {
                            time = Some(Time {
                                hour: 12,
                                minute: 0,
                                meridiem: Some(true),
                            })
                        }
                        "midnight" => {
                            date = Some(date.unwrap_or(today).succ_opt()?);
                            time = Some(Time {
                                hour: 12,
                                minute: 0,
                                meridiem: Some(false),
                            });
                        }
                        "morning" => {
                            time = Some(Time {
                                hour: MORNING,
                                minute: 0,
                                meridiem: Some(false),
                            })
                        }
                        "afternoon" => {
                            time = Some(Time {
                                hour: 1,
                                minute: 0,
                                meridiem: Some(true),
                            })
                        }
                        "evening" => {
                            time = Some(Time {
                                hour: 6,
                                minute: 0,
                                meridiem: Some(true),
                            })
                        }
                        "night" => {
                            time = Some(Time {
                                hour: 8,
                                minute: 0,
                                meridiem: Some(true),
                            })
                        }
                        "at" | "in" | "on" | "next" | "this" | "the" | "of" | "a" | "an" | "st"
                        | "nd" | "rd" | "th" | "" => {}
                        _ => return None,
                    }
                }
                i += 1;
            }
        }
    }

    if months > 0 || days > 0 || !span.is_zero() {
        // A span counts from now; it can't also name a date.
        if date.is_some() {
            return None;
        }
        if !span.is_zero() && time.is_some() {
            return None;
        }
        if months == 0 && days == 0 {
            return Some(When::In(span));
        }
        let shifted = now
            .checked_add_months(Months::new(months))?
            .checked_add_days(Days::new(days))?;
        if !span.is_zero() {
            // Hours or minutes make it exact: "1 day 2 hours" from now.
            return shifted
                .checked_add_signed(span)
                .filter(|at| ahead(*at))
                .map(When::At);
        }
        date = Some(shifted.date());
    }

    let when = {
        match (date, time) {
            (None, None) => return None,
            (Some(d), None) => d.and_time(NaiveTime::from_hms_opt(MORNING, 0, 0)?),
            (Some(d), Some(t)) => {
                let guess = d.and_time(t.guess()?);
                // "today 5" past 5 pm reads as a morning hour only if that's still ahead.
                match t.other().map(|o| d.and_time(o)) {
                    Some(o) if !ahead(guess) && ahead(o) => o,
                    _ => guess,
                }
            }
            (None, Some(t)) => {
                let readings = [t.guess(), t.other()];
                readings
                    .iter()
                    .flatten()
                    .map(|r| today.and_time(*r))
                    .find(|at| ahead(*at))
                    .or_else(|| Some(today.succ_opt()?.and_time(t.guess()?)))?
            }
        }
    };
    ahead(when).then_some(When::At(when))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Thursday 8 Oct 2026, 2:30 pm.
    fn now() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 10, 8)
            .unwrap()
            .and_hms_opt(14, 30, 0)
            .unwrap()
    }

    fn at(m: u32, d: u32, h: u32, min: u32) -> Option<NaiveDateTime> {
        Some(
            NaiveDate::from_ymd_opt(2026, m, d)
                .unwrap()
                .and_hms_opt(h, min, 0)
                .unwrap(),
        )
    }

    fn parse(text: &str) -> Option<NaiveDateTime> {
        match parse_when(text, now(), |at| at > now())? {
            When::At(at) => Some(at),
            When::In(span) => Some(now() + span),
        }
    }

    #[test]
    fn times_today_or_tomorrow() {
        assert_eq!(parse("8 am"), at(10, 9, 8, 0));
        assert_eq!(parse("8am"), at(10, 9, 8, 0));
        assert_eq!(parse("5pm"), at(10, 8, 17, 0));
        assert_eq!(parse("5"), at(10, 8, 17, 0));
        assert_eq!(parse("4:45"), at(10, 8, 16, 45));
        assert_eq!(parse("9"), at(10, 8, 21, 0));
        assert_eq!(parse("noon"), at(10, 9, 12, 0));
        assert_eq!(parse("tonight"), at(10, 8, 20, 0));
    }

    #[test]
    fn spans_from_now() {
        assert_eq!(parse("3 days"), at(10, 11, 8, 0));
        assert_eq!(parse("in 3d"), at(10, 11, 8, 0));
        assert_eq!(parse("2 hours"), at(10, 8, 16, 30));
        assert_eq!(parse("30 min"), at(10, 8, 15, 0));
        assert_eq!(parse("2 weeks"), at(10, 22, 8, 0));
        assert_eq!(parse("a week"), at(10, 15, 8, 0));
        assert_eq!(parse("next week"), at(10, 12, 8, 0));
        assert_eq!(parse("3 days 5pm"), at(10, 11, 17, 0));
        assert_eq!(parse("1 hour 30 min"), at(10, 8, 16, 0));
        assert_eq!(parse("1 week 2 days"), at(10, 17, 8, 0));
        assert_eq!(parse("next month"), at(11, 8, 8, 0));
    }

    #[test]
    fn named_days_and_dates() {
        assert_eq!(parse("tomorrow"), at(10, 9, 8, 0));
        assert_eq!(parse("tomorrow 2"), at(10, 9, 14, 0));
        assert_eq!(parse("tomorrow afternoon"), at(10, 9, 13, 0));
        assert_eq!(parse("fri 3pm"), at(10, 9, 15, 0));
        assert_eq!(parse("thursday"), at(10, 15, 8, 0));
        assert_eq!(parse("next monday morning"), at(10, 12, 8, 0));
        assert_eq!(
            parse("aug 7"),
            Some(
                NaiveDate::from_ymd_opt(2027, 8, 7)
                    .unwrap()
                    .and_hms_opt(8, 0, 0)
                    .unwrap()
            )
        );
        assert_eq!(parse("Oct 20, 9:30am"), at(10, 20, 9, 30));
        assert_eq!(parse("20 oct"), at(10, 20, 8, 0));
        assert_eq!(parse("12/24"), at(12, 24, 8, 0));
        assert_eq!(parse("the 20th"), at(10, 20, 8, 0));
        assert_eq!(parse("weekend"), at(10, 10, 8, 0));
    }

    #[test]
    fn nonsense_and_the_past_are_none() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("whenever"), None);
        assert_eq!(parse("today 8am"), None);
        assert_eq!(parse("1/1/2020"), None);
        assert_eq!(parse("feb 30"), None);
        assert_eq!(parse("25:00"), None);
        assert_eq!(parse("25pm"), None);
        assert_eq!(parse("13am"), None);
        assert_eq!(parse("100000000 days"), None);
        assert_eq!(parse("4000000000 weeks"), None);
        assert_eq!(parse("aug 7 3 days"), None);
        assert_eq!(parse("12/31/262142 midnight"), None);
    }
}
