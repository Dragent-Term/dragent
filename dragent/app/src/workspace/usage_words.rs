//! Plan limits in the person's language. The host names each window in
//! English ("Weekly · Opus"), and those names also tell windows apart, so
//! they are only translated here, where they are drawn.

use crate::i18n::{translate, translate_fmt};

/// A window's name: "Weekly", "Monthly · Other models", "12-hour"…
pub(crate) fn window_name(label: &str) -> String {
    label
        .split(" · ")
        .map(part)
        .collect::<Vec<_>>()
        .join(" · ")
}

fn part(name: &str) -> String {
    match name {
        "5-hour" => {
            return translate_fmt("workspace.status_awake.hours-short", "{hours}h", &[("hours", "5")])
        }
        "Weekly" => return translate("workspace.rail_usage_card.weekly-window", "Weekly"),
        "Daily" => return translate("workspace.rail_usage_card.daily-window", "Daily"),
        "Monthly" => return translate("workspace.usage_words.monthly", "Monthly"),
        "Limit" => return translate("workspace.usage_words.limit", "Limit"),
        "Spend" => return translate("workspace.usage_words.spend", "Spend"),
        "Auto" => return translate("workspace.usage_words.auto", "Auto"),
        "Other models" => return translate("workspace.usage_words.other-models", "Other models"),
        "Premium requests" => {
            return translate("workspace.usage_words.premium-requests", "Premium requests")
        }
        "Chat" => return translate("workspace.usage_words.chat", "Chat"),
        "Completions" => return translate("workspace.usage_words.completions", "Completions"),
        "Extra usage" => return translate("workspace.usage_words.extra-usage", "Extra usage"),
        "Credits" => return translate("workspace.usage_words.credits", "Credits"),
        _ => {}
    }
    if let Some(period) = name.strip_suffix(" spend") {
        let period = part(period);
        return translate_fmt("workspace.usage_words.period-spend", "{period} spend", &[("period", &period)]);
    }
    let length = |unit: &str| {
        name.strip_suffix(unit)
            .filter(|count| !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()))
    };
    if let Some(count) = length("-day") {
        return translate_fmt("workspace.usage_words.days", "{count}-day", &[("count", count)]);
    }
    if let Some(count) = length("-hour") {
        return translate_fmt("workspace.usage_words.hours", "{count}-hour", &[("count", count)]);
    }
    if let Some(count) = length("-minute") {
        return translate_fmt("workspace.usage_words.minutes", "{count}-minute", &[("count", count)]);
    }
    // A model's or a plan's own name.
    name.to_string()
}

/// An account's name: the computer's own sign-in is named by the app.
pub(crate) fn account_name(label: &str) -> String {
    if label == "System login" {
        translate("workspace.render_overlays.system-login", "System login")
    } else {
        label.to_string()
    }
}

/// "in 2h 10m", "in 3d 4h", "in 45m", "now".
pub(crate) fn resets_in(resets_at: i64, now: i64) -> String {
    let seconds = resets_at - now;
    if seconds <= 60 {
        return translate("workspace.usage_words.now", "now");
    }
    let when = super::rail_usage_card::duration(seconds);
    translate_fmt("workspace.usage_words.in-time", "in {when}", &[("when", &when)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_names_read_as_reported() {
        let _guard = crate::i18n::test_lock().lock().unwrap();
        crate::i18n::set_main_ui_language("en");
        for name in [
            "Weekly · Opus",
            "Monthly · Other models",
            "Monthly spend",
            "12-hour",
            "3-day",
            "Fable-5",
        ] {
            assert_eq!(window_name(name), name);
        }
        assert_eq!(window_name("5-hour"), "5h");
        assert_eq!(resets_in(1_000 + 2 * 3600 + 600, 1_000), "in 2h 10m");
    }

    #[test]
    fn no_english_is_left_in_another_language() {
        let _guard = crate::i18n::test_lock().lock().unwrap();
        crate::i18n::set_main_ui_language("zh-CN");
        let name = window_name("Monthly · Other models");
        let resets = resets_in(1_000 + 20 * 3600 - 60, 1_000);
        crate::i18n::set_main_ui_language("en");
        for text in [name, resets] {
            assert!(!text.bytes().any(|b| b.is_ascii_alphabetic()), "{text}");
        }
    }
}
