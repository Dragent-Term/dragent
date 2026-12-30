//! A sheet's numbers as the sheet shows them: a date is kept as a count of
//! days, and a percentage as a fraction, with a style that says which it is.

use roxmltree::Document;

/// What a style makes of a number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Style {
    date: bool,
    time: bool,
    /// Decimals, for a percentage.
    percent: Option<usize>,
}

impl Style {
    /// The styles every sheet knows by number alone.
    fn known(id: u32) -> Self {
        let (date, time) = match id {
            14..=17 => (true, false),
            18..=21 | 45..=47 => (false, true),
            22 => (true, true),
            _ => (false, false),
        };
        let percent = match id {
            9 => Some(0),
            10 => Some(2),
            _ => None,
        };
        Self {
            date,
            time,
            percent,
        }
    }

    /// One written out, such as `yyyy-mm-dd h:mm` or `0.0%`.
    fn written(code: &str) -> Self {
        // The first part is for numbers above zero. Words in quotes, a letter
        // after a backslash and what is in brackets don't stand for a value;
        // only `[h]` and its like do.
        let mut letters = String::new();
        let mut chars = code.chars();
        while let Some(c) = chars.next() {
            match c {
                ';' => break,
                '"' => while chars.next().is_some_and(|c| c != '"') {},
                '[' => {
                    let held: String = chars.by_ref().take_while(|c| *c != ']').collect();
                    if held.chars().all(|c| "hmsHMS".contains(c)) {
                        letters += &held.to_ascii_lowercase();
                    }
                }
                '\\' | '_' | '*' => {
                    chars.next();
                }
                _ => letters.push(c.to_ascii_lowercase()),
            }
        }
        if letters.contains('%') {
            let decimals = letters.split('.').nth(1).unwrap_or_default();
            let decimals = decimals
                .chars()
                .take_while(|c| matches!(c, '0' | '#'))
                .count();
            return Self {
                percent: Some(decimals),
                ..Self::default()
            };
        }
        let letters = letters.replace("general", "");
        let time = letters.contains(['h', 's']);
        Self {
            date: letters.contains(['y', 'd']) || (letters.contains('m') && !time),
            time,
            percent: None,
        }
    }

    /// `value` as this style shows it, or as it is when it isn't a number.
    pub(super) fn show(self, value: &str, from_1904: bool) -> String {
        let Ok(number) = value.trim().parse::<f64>() else {
            return value.to_string();
        };
        if let Some(decimals) = self.percent {
            return format!("{:.decimals$}%", number * 100.0);
        }
        if self.date || self.time {
            if let Some(shown) = self.moment(number, from_1904) {
                return shown;
            }
        }
        // 0.1 + 0.2 is kept as 0.30000000000000004.
        if value.len() > 12 && number.is_finite() && number.abs() >= 1e-6 && number.abs() < 1e15 {
            let short = format!("{number:.10}");
            return short
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string();
        }
        value.to_string()
    }

    fn moment(self, number: f64, from_1904: bool) -> Option<String> {
        // Up to the year 9999.
        if !(0.0..2_958_466.0).contains(&number) {
            return None;
        }
        let minutes = (number * 1440.0).round() as i64;
        let (days, minute) = (minutes / 1440, minutes % 1440);
        let time = format!("{:02}:{:02}", minute / 60, minute % 60);
        if !self.date {
            return Some(match days {
                0 => time,
                // A length of time, longer than a day.
                _ => format!("{}:{:02}", minutes / 60, minutes % 60),
            });
        }
        // Day 60 is a 29 February 1900 that never was.
        let first = match (from_1904, days) {
            (true, _) => chrono::NaiveDate::from_ymd_opt(1904, 1, 1)?,
            (false, ..60) => chrono::NaiveDate::from_ymd_opt(1899, 12, 31)?,
            (false, _) => chrono::NaiveDate::from_ymd_opt(1899, 12, 30)?,
        };
        let day = first
            .checked_add_signed(chrono::Duration::days(days))?
            .format("%Y-%m-%d");
        Some(match self.time {
            true => format!("{day} {time}"),
            false => day.to_string(),
        })
    }
}

/// The styles of a book, in the order its cells count them.
pub(super) fn styles(sheet: &str) -> Vec<Style> {
    let Ok(xml) = Document::parse(sheet) else {
        return Vec::new();
    };
    let named = |name: &'static str| {
        let all = xml.descendants();
        all.filter(move |node| node.is_element() && node.tag_name().name() == name)
    };
    let written: std::collections::HashMap<u32, Style> = named("numFmt")
        .filter_map(|node| {
            let id = node.attribute("numFmtId")?.parse().ok()?;
            Some((id, Style::written(node.attribute("formatCode")?)))
        })
        .collect();
    named("cellXfs")
        .flat_map(|all| all.children().filter(|node| node.is_element()))
        .map(|node| {
            let id = node
                .attribute("numFmtId")
                .and_then(|id| id.parse().ok())
                .unwrap_or(0);
            written
                .get(&id)
                .copied()
                .unwrap_or_else(|| Style::known(id))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_times_and_percentages_are_told_from_their_style() {
        let show = |code: &str, value: &str| Style::written(code).show(value, false);
        assert_eq!(show("yyyy-mm-dd", "46357"), "2026-12-01");
        assert_eq!(show("d. mmm", "46357"), "2026-12-01");
        assert_eq!(
            show("dd/mm/yyyy h:mm", "46359.60416666666"),
            "2026-12-03 14:30"
        );
        assert_eq!(show("h:mm AM/PM", "0.75"), "18:00");
        assert_eq!(show("[h]:mm", "1.5"), "36:00");
        assert_eq!(show("0.0%", "0.256"), "25.6%");
        assert_eq!(show("0%", "0.25"), "25%");
        // Money and words aren't dates.
        assert_eq!(show("[$USD] #,##0.00", "1250.5"), "1250.5");
        assert_eq!(show("0 \"days\"", "3"), "3");
        assert_eq!(show("General", "0.30000000000000004"), "0.3");
        assert_eq!(show("yyyy", "soon"), "soon");
        assert_eq!(show("yyyy", "-4"), "-4");
    }

    #[test]
    fn days_count_from_the_year_the_book_says() {
        let date = Style::known(14);
        assert_eq!(date.show("1", false), "1900-01-01");
        assert_eq!(date.show("61", false), "1900-03-01");
        assert_eq!(date.show("0", true), "1904-01-01");
    }

    #[test]
    fn a_cells_style_is_found_by_its_place() {
        let sheet = r#"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="yyyy-mm-dd"/></numFmts>
<cellStyleXfs><xf numFmtId="9"/></cellStyleXfs>
<cellXfs><xf numFmtId="0"/><xf numFmtId="164"/><xf numFmtId="9"/></cellXfs></styleSheet>"#;
        let shown: Vec<String> = styles(sheet)
            .iter()
            .map(|style| style.show("1", false))
            .collect();
        assert_eq!(shown, ["1", "1900-01-01", "100%"]);
    }
}
