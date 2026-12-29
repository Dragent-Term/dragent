//! Snooze times, in local time. Days are added as calendar days and the
//! hour is put back on the result, so a night when the clocks change still
//! lands at the hour asked for, not an hour off.

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveTime, TimeZone, Timelike};

/// One of the choices every snooze menu offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    InAnHour,
    ThisEvening,
    TomorrowMorning,
    NextWeek,
}

impl When {
    /// The choices, in menu order.
    pub const ALL: [When; 4] = [
        When::InAnHour,
        When::ThisEvening,
        When::TomorrowMorning,
        When::NextWeek,
    ];

    /// Its name.
    pub fn label(self) -> String {
        match self {
            When::InAnHour => crate::i18n::translate("chat.snooze.in-an-hour", "In 1 hour"),
            When::ThisEvening => crate::i18n::translate("chat.snooze.this-evening", "This evening"),
            When::TomorrowMorning => {
                crate::i18n::translate("chat.snooze.tomorrow-morning", "Tomorrow morning")
            }
            When::NextWeek => crate::i18n::translate("chat.snooze.next-week", "Next week"),
        }
    }

    /// When it comes, from `now`. This evening is only offered before
    /// 17:00, so `None` there.
    pub fn at(self, now: DateTime<Local>) -> Option<DateTime<Local>> {
        match self {
            When::InAnHour => Some(now + chrono::Duration::hours(1)),
            When::ThisEvening => (now.hour() < 17).then(|| at_time(now.date_naive(), time(18, 0))),
            When::TomorrowMorning => {
                Some(at_time(now.date_naive() + chrono::Days::new(1), time(9, 0)))
            }
            When::NextWeek => {
                let monday = now.weekday().num_days_from_monday();
                let in_days = (7 - monday) % 7;
                let in_days = if in_days == 0 { 7 } else { in_days };
                Some(at_time(
                    now.date_naive() + chrono::Days::new(in_days as u64),
                    time(9, 0),
                ))
            }
        }
    }

    /// The time beside its name: the hour today or tomorrow, the day and
    /// hour next week.
    pub fn time_label(self, at: DateTime<Local>) -> String {
        match self {
            When::NextWeek => at.format("%a %H:%M").to_string(),
            _ => at.format("%H:%M").to_string(),
        }
    }
}

/// The choices in the future from `now`, each with when it comes.
pub fn choices(now: DateTime<Local>) -> Vec<(When, DateTime<Local>)> {
    When::ALL
        .iter()
        .filter_map(|when| when.at(now).map(|at| (*when, at)))
        .collect()
}

fn time(hour: u32, minute: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(hour, minute, 0).expect("a time of day")
}

/// `day` at `time`, local. On the rare night the hour doesn't exist (or
/// exists twice), the nearest one that does.
fn at_time(day: NaiveDate, time: NaiveTime) -> DateTime<Local> {
    let naive = day.and_time(time);
    match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(at) => at,
        chrono::LocalResult::Ambiguous(at, _) => at,
        chrono::LocalResult::None => Local
            .from_local_datetime(&(naive + chrono::Duration::hours(1)))
            .single()
            .unwrap_or_else(|| Local::now()),
    }
}

/// `/snooze`'s words as a time: `2h`, `30m`, `2h30m`, `tomorrow`,
/// `evening`, `next week`, or a clock time like `14:30` (today if still
/// ahead, else tomorrow). `None` when the words name no future time.
pub fn parse_arg(words: &str, now: DateTime<Local>) -> Option<i64> {
    let words = words.trim().to_lowercase();
    let words = words.strip_prefix("in ").unwrap_or(words.as_str()).trim();
    let named = match words {
        "tomorrow" => When::TomorrowMorning.at(now),
        "evening" | "tonight" | "today" => Some(at_time(now.date_naive(), time(18, 0))),
        "nextweek" | "next week" => When::NextWeek.at(now),
        _ => None,
    };
    if named.is_some() {
        return named
            .map(|at| at.timestamp_millis())
            .filter(|at| *at > now.timestamp_millis());
    }
    if let Some(at) = duration(words).map(|span| now + span) {
        return Some(at.timestamp_millis());
    }
    clock_time(words, now).map(|at| at.timestamp_millis())
}

fn duration(words: &str) -> Option<chrono::Duration> {
    let (hours, minutes) = match words.split_once('h') {
        Some((before, after)) => {
            let hours: i64 = before.trim().parse().ok()?;
            let minutes = match after.trim() {
                "" => 0,
                rest => rest.strip_suffix('m')?.trim().parse().ok()?,
            };
            (hours, minutes)
        }
        None => (0, words.strip_suffix('m')?.trim().parse().ok()?),
    };
    ((hours > 0 || minutes > 0) && hours <= 24 * 366 && minutes < 60)
        .then(|| chrono::Duration::hours(hours) + chrono::Duration::minutes(minutes))
}

fn clock_time(words: &str, now: DateTime<Local>) -> Option<DateTime<Local>> {
    let (hour, minute) = words.split_once(':')?;
    let at = at_time(
        now.date_naive(),
        NaiveTime::from_hms_opt(hour.trim().parse().ok()?, minute.trim().parse().ok()?, 0)?,
    );
    Some(if at.timestamp_millis() > now.timestamp_millis() {
        at
    } else {
        at_time(now.date_naive() + chrono::Days::new(1), at.time())
    })
}

/// `at_ms` as a short local time, for a snoozed chat's row.
pub fn when_label(at_ms: i64) -> String {
    match Local.timestamp_millis_opt(at_ms).single() {
        Some(at) => at.format("%a %H:%M").to_string(),
        None => String::new(),
    }
}

/// Now, local.
pub fn now() -> DateTime<Local> {
    Local::now()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(year, month, day, hour, minute, 0)
            .unwrap()
    }

    #[test]
    fn an_hour_and_the_days_land_on_their_hours() {
        // 2026-12-21 is a Monday.
        let now = at(2026, 12, 21, 10, 30);
        assert_eq!(
            When::InAnHour.at(now).unwrap().format("%H:%M").to_string(),
            "11:30"
        );
        let evening = When::ThisEvening.at(now).unwrap();
        assert_eq!(
            (evening.date_naive(), evening.hour()),
            (now.date_naive(), 18)
        );
        let tomorrow = When::TomorrowMorning.at(now).unwrap();
        assert_eq!((tomorrow.date_naive() - now.date_naive()).num_days(), 1);
        assert_eq!(tomorrow.hour(), 9);
        let next = When::NextWeek.at(now).unwrap();
        assert_eq!(next.weekday(), chrono::Weekday::Mon);
        assert_eq!((next.date_naive() - now.date_naive()).num_days(), 7);
        assert_eq!(next.hour(), 9);
    }

    #[test]
    fn next_week_is_the_coming_monday() {
        // Sunday 2026-12-27 -> tomorrow; Tuesday 2026-12-22 -> six days.
        for (day, ahead) in [(22, 6), (23, 5), (24, 4), (25, 3), (26, 2), (27, 1)] {
            let now = at(2026, 12, day, 8, 0);
            let next = When::NextWeek.at(now).unwrap();
            assert_eq!(next.weekday(), chrono::Weekday::Mon, "from the {day}th");
            assert_eq!(
                (next.date_naive() - now.date_naive()).num_days(),
                ahead,
                "from the {day}th"
            );
        }
    }

    #[test]
    fn this_evening_goes_away_at_five() {
        assert!(When::ThisEvening.at(at(2026, 12, 21, 16, 59)).is_some());
        assert!(When::ThisEvening.at(at(2026, 12, 21, 17, 0)).is_none());
        let names: Vec<When> = choices(at(2026, 12, 21, 18, 0))
            .iter()
            .map(|(when, _)| *when)
            .collect();
        assert_eq!(
            names,
            [When::InAnHour, When::TomorrowMorning, When::NextWeek]
        );
    }

    #[test]
    fn tomorrow_morning_keeps_nine_on_a_clock_change_weekend() {
        // The assertion is on the wall clock, which is what a person sees:
        // adding a day of hours would land an hour out when clocks change.
        for now in [
            at(2026, 3, 28, 20, 0),
            at(2026, 3, 29, 20, 0),
            at(2026, 10, 24, 20, 0),
            at(2026, 10, 25, 20, 0),
        ] {
            let tomorrow = When::TomorrowMorning.at(now).unwrap();
            assert_eq!((tomorrow.hour(), tomorrow.minute()), (9, 0), "from {now}");
            assert_eq!((tomorrow.date_naive() - now.date_naive()).num_days(), 1);
            let evening = at_time(now.date_naive(), time(18, 0));
            assert_eq!(evening.hour(), 18);
        }
    }

    #[test]
    fn words_read_as_times() {
        let now = at(2026, 12, 21, 10, 0);
        let ms = |at: DateTime<Local>| at.timestamp_millis();
        assert_eq!(
            parse_arg("2h", now),
            Some(ms(When::InAnHour.at(now).unwrap()) + 3_600_000)
        );
        assert_eq!(
            parse_arg("in 30m", now),
            Some(ms(now + chrono::Duration::minutes(30)))
        );
        assert_eq!(
            parse_arg("2h30m", now),
            Some(ms(now + chrono::Duration::minutes(150)))
        );
        assert_eq!(
            parse_arg("tomorrow", now),
            When::TomorrowMorning.at(now).map(ms)
        );
        assert_eq!(parse_arg("next week", now), When::NextWeek.at(now).map(ms));
        assert_eq!(parse_arg("14:30", now), Some(ms(at(2026, 12, 21, 14, 30))));
        assert_eq!(
            parse_arg("09:00", now),
            Some(ms(at(2026, 12, 22, 9, 0))),
            "already past today: tomorrow"
        );
        assert_eq!(parse_arg("evening", now), Some(ms(at(2026, 12, 21, 18, 0))));
        assert_eq!(parse_arg("whenever", now), None);
        assert_eq!(parse_arg("0h", now), None);
        assert_eq!(parse_arg("25:99", now), None);
    }

    #[test]
    fn words_for_a_past_evening_name_nothing() {
        assert_eq!(parse_arg("evening", at(2026, 12, 21, 19, 0)), None);
    }
}
