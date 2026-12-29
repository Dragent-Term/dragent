//! When a usage limit resets, out of the words an agent says it with.

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, TimeZone};

/// "resets 10pm", "resets Mar 5 at 3:30pm", "try again in 2 days 4 hours",
/// "try again at 3:05 PM". `None` when it doesn't say.
pub(super) fn said_in(message: &str, now: DateTime<Local>) -> Option<i64> {
    let words = message.to_lowercase();
    let after = ["resets", "reset at", "reset on", "try again"]
        .into_iter()
        .find_map(|says| words.split_once(says).map(|(_, after)| after))?;
    let words: Vec<&str> = after
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')'))
        .map(|word| word.trim_end_matches('.'))
        .filter(|word| !word.is_empty() && !matches!(*word, "at" | "on" | "around"))
        .take(12)
        .collect();
    let at = match words.first()? {
        &"in" => now + how_long(&words[1..])?,
        _ => on_the_clock(&words, now)?,
    };
    Some(at.timestamp_millis())
}

/// "2 days 4 hours 10 minutes", "3h 5m".
fn how_long(words: &[&str]) -> Option<Duration> {
    let mut total = Duration::zero();
    let mut number: Option<i64> = None;
    for word in words {
        let digits = word.len() - word.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let (count, unit) = word.split_at(digits);
        if let Ok(count) = count.parse::<i64>() {
            number = Some(count.min(10_000));
        }
        if unit.is_empty() || *word == "and" {
            continue;
        }
        let Some(count) = number.take() else { break };
        total += match unit {
            "d" | "day" | "days" => Duration::days(count),
            "h" | "hr" | "hrs" | "hour" | "hours" => Duration::hours(count),
            "m" | "min" | "mins" | "minute" | "minutes" => Duration::minutes(count),
            "s" | "sec" | "secs" | "second" | "seconds" => Duration::seconds(count),
            _ => break,
        };
    }
    (!total.is_zero()).then_some(total)
}

/// "10pm", "mar 5 3:30 pm": the next time that is.
fn on_the_clock(words: &[&str], now: DateTime<Local>) -> Option<DateTime<Local>> {
    let day = words
        .first()
        .zip(words.get(1))
        .and_then(|(month, day)| Some((month_of(month)?, number_of(day)?)));
    let words = if day.is_some() { &words[2..] } else { words };
    let time = time_of(words)?;
    let at = |day: NaiveDate| Local.from_local_datetime(&day.and_time(time)).earliest();
    if let Some((month, day)) = day {
        let this_year = at(NaiveDate::from_ymd_opt(now.year(), month, day)?)?;
        // In December it may name a day of January.
        return match this_year < now - Duration::days(30) {
            true => at(NaiveDate::from_ymd_opt(now.year() + 1, month, day)?),
            false => Some(this_year),
        };
    }
    let today = at(now.date_naive())?;
    if today > now {
        return Some(today);
    }
    at(now.date_naive().succ_opt()?)
}

fn month_of(word: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let at = MONTHS.iter().position(|month| word.starts_with(month))?;
    Some(at as u32 + 1)
}

/// "5", "5th".
fn number_of(word: &str) -> Option<u32> {
    word.trim_end_matches(|c: char| c.is_ascii_alphabetic())
        .parse()
        .ok()
}

/// "10pm", "3:30", "3:05 pm", "15:00".
fn time_of(words: &[&str]) -> Option<NaiveTime> {
    let first = *words.first()?;
    let half = |word: &str| match word {
        "am" | "a.m" => Some(false),
        "pm" | "p.m" => Some(true),
        _ => None,
    };
    let digits = first.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '.');
    let afternoon = half(&first[digits.len()..]).or_else(|| half(words.get(1)?));
    let (hour, minute) = digits.split_once(':').unwrap_or((digits, ""));
    // "resets 5" could be anything.
    if afternoon.is_none() && minute.is_empty() {
        return None;
    }
    let hour: u32 = hour.parse().ok()?;
    let minute: u32 = if minute.is_empty() {
        0
    } else {
        minute.parse().ok()?
    };
    let hour = match afternoon {
        Some(afternoon) if (1..=12).contains(&hour) => hour % 12 + if afternoon { 12 } else { 0 },
        Some(_) => return None,
        None => hour,
    };
    NaiveTime::from_hms_opt(hour, minute, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(message: &str) -> Option<String> {
        let now = Local.with_ymd_and_hms(2026, 12, 28, 18, 0, 0).unwrap();
        let at = Local.timestamp_millis_opt(said_in(message, now)?).unwrap();
        Some(at.format("%Y-%m-%d %H:%M").to_string())
    }

    #[test]
    fn the_time_is_read_out_of_the_words() {
        let is =
            |message: &str, at: &str| assert_eq!(said(message).as_deref(), Some(at), "{message}");
        is(
            "You've hit your limit · resets 10pm (Africa/Lagos)",
            "2026-12-28 22:00",
        );
        is("You've hit your limit · resets 3:30am", "2026-12-29 03:30");
        is(
            "Weekly limit reached ∙ resets Jan 5 at 12pm",
            "2027-01-05 12:00",
        );
        is(
            "Usage limit reached. Try again at 6:05 PM.",
            "2026-12-28 18:05",
        );
        is("Try again in 1 day 2 hours 5 minutes.", "2026-12-29 20:05");
        is("Please try again in 3h 5m", "2026-12-28 21:05");
    }

    #[test]
    fn nothing_is_made_up() {
        for message in [
            "Usage limit reached",
            "Your limit resets soon",
            "resets 5",
            "resets 25:00",
            "resets 13pm",
            "try again in a while",
            "try again later",
        ] {
            assert_eq!(said(message), None, "{message}");
        }
    }
}
