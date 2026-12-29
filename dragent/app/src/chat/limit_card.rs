//! The agent's usage limit was reached: when it resets, and the ways to go on.

use warpui::elements::{Container, CrossAxisAlignment, Element, Expanded, Flex, ParentElement};

use super::actions::ChatAction;
use super::ask_card::{button, column, framed, stopped, Weighting};
use super::layout::day_of;
use super::view::{clock_time, text, ChatView, Extras};
use crate::i18n::{translate, translate_fmt};
use crate::icons::{render_icon, AppIcon};

/// Narrower than this the ways to go on stand under each other.
const NARROW: f32 = 560.0;

pub(super) fn draw(
    message: &str,
    resets_at_ms: Option<i64>,
    open: bool,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let resets = resets_at_ms.map_or_else(String::new, |at| resets_words(at, view.now_ms));
    if !open {
        return stopped(message, &resets, None, view);
    }
    let theme = view.theme;
    let waits = extras.chat.and_then(|chat| chat.goes_on_at());
    let mut words =
        column(2.0).with_child(text(message.to_string(), view.ui, 14.0, theme.main_text()));
    let below = match waits {
        Some(at) => translate_fmt(
            "chat.limit.goes-on",
            "Continues by itself {when}.",
            &[("when", &when(at, view.now_ms))],
        ),
        None => resets,
    };
    if !below.is_empty() {
        words = words.with_child(text(below, view.ui, 12.0, theme.sub_text()));
    }
    let head = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0)
        .with_child(render_icon(AppIcon::TriangleAlert, theme.ui_yellow(), 15.0))
        .with_child(Expanded::new(1.0, words.finish()).finish());

    let mut ways: Vec<Box<dyn Element>> = Vec::new();
    // A side chat and a subagent's page only show how it went.
    if extras.chat.is_some_and(|chat| !chat.is_beside()) {
        let later = |key: &str, label: String, at| {
            button(
                key,
                &label,
                None,
                Weighting::Plain,
                ChatAction::GoOnAt(at),
                view,
                extras,
            )
        };
        let ahead = resets_at_ms.filter(|at| *at > view.now_ms);
        match (waits, ahead) {
            (Some(_), _) => ways.push(later(
                "chat-limit:not-by-itself",
                translate("chat.limit.not-by-itself", "Don’t continue by itself"),
                None,
            )),
            (None, Some(at)) => ways.push(later(
                "chat-limit:by-itself",
                translate("chat.limit.by-itself", "Continue when it resets"),
                Some(at),
            )),
            // It has reset, or the agent didn't say when it does.
            (None, None) => ways.push(button(
                "chat-limit:now",
                &translate("chat.limit.try-now", "Try again now"),
                None,
                Weighting::Plain,
                ChatAction::GoOnAt(Some(view.now_ms - 60_000)),
                view,
                extras,
            )),
        }
    }
    ways.extend(crate::chat::tab::hand_over::limit_buttons(view, extras));
    if ways.is_empty() {
        return framed(head.finish(), view);
    }
    let ways = if view.ctx.content_width_px < NARROW {
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(8.0)
            .with_children(ways)
            .finish()
    } else {
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_children(ways)
            .finish()
    };
    // Under the words, not under the icon.
    let ways = Container::new(ways)
        .with_padding_left(27.0)
        .with_padding_top(8.0);
    framed(
        column(0.0)
            .with_child(head.finish())
            .with_child(ways.finish())
            .finish(),
        view,
    )
}

fn resets_words(at_ms: i64, now_ms: i64) -> String {
    let when = when(at_ms, now_ms);
    if at_ms <= now_ms {
        return translate_fmt(
            "chat.limit.has-reset",
            "It reset {when}.",
            &[("when", &when)],
        );
    }
    translate_fmt("chat.limit.resets", "Resets {when}.", &[("when", &when)])
}

/// "at 3:07 PM", "tomorrow at 3:07 PM", "on Jan 5 at 3:07 PM".
fn when(at_ms: i64, now_ms: i64) -> String {
    let time = clock_time(at_ms);
    let (Some(day), Some(today)) = (day_of(at_ms), day_of(now_ms)) else {
        return time;
    };
    if day == today {
        return translate_fmt("chat.limit.at", "at {time}", &[("time", &time)]);
    }
    if today.succ_opt() == Some(day) {
        return translate_fmt(
            "chat.limit.tomorrow",
            "tomorrow at {time}",
            &[("time", &time)],
        );
    }
    let day = day.format("%b %-d").to_string();
    translate_fmt(
        "chat.limit.on-day",
        "on {day} at {time}",
        &[("day", &day), ("time", &time)],
    )
}

#[cfg(test)]
mod tests {
    use chrono::{Local, TimeZone};

    use super::*;

    #[test]
    fn a_reset_on_another_day_says_which() {
        let at = |day, hour| {
            Local
                .with_ymd_and_hms(2026, 12, day, hour, 7, 0)
                .unwrap()
                .timestamp_millis()
        };
        let now = at(28, 18);
        assert_eq!(resets_words(at(28, 22), now), "Resets at 10:07 PM.");
        assert_eq!(resets_words(at(29, 3), now), "Resets tomorrow at 3:07 AM.");
        assert_eq!(
            resets_words(at(31, 12), now),
            "Resets on Dec 31 at 12:07 PM."
        );
        assert_eq!(resets_words(at(28, 17), now), "It reset at 5:07 PM.");
    }
}
