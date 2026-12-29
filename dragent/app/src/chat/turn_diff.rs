//! What a turn changed in one file, under its row of the changed-files card.

use warpui::elements::{Container, CrossAxisAlignment, Element, Flex, ParentElement};

use super::actions::ChatAction;
use super::detail_view;
use super::view::{line_text, small_button, ChatView, Extras};
use crate::icons::AppIcon;
use crate::theme::type_scale;

/// Lines of one change shown before "Show all".
const ROWS: usize = 60;
/// Changes of one file drawn at most: the newest say how it ended up.
const CHANGES: usize = 12;

/// In [`ChatView::open`] while the row of `path` is open.
fn key(turn: u64, path: &str) -> String {
    format!("turn-diff:{turn}:{path}")
}

/// The button that opens a file's changes under its row; `None` when what
/// changed isn't known, as in a chat from before that was kept.
pub(super) fn button(
    turn: u64,
    path: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Option<Box<dyn Element>> {
    extras.chat?.changes_in(turn, path).next()?;
    let key = key(turn, path);
    let open = view.open.contains(&key);
    Some(small_button(
        &format!("{key}:button"),
        if open {
            AppIcon::ChevronDown
        } else {
            AppIcon::ChevronRight
        },
        &if open {
            crate::i18n::translate("chat.changes.hide", "Hide these changes")
        } else {
            crate::i18n::translate("chat.changes.show", "Show what this turn changed")
        },
        open,
        ChatAction::Toggle(key.clone()),
        view,
        extras,
    ))
}

/// The turn's changes to `path`, one after the other, while its row is open.
pub(super) fn under(
    turn: u64,
    path: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Option<Box<dyn Element>> {
    let key = key(turn, path);
    if !view.open.contains(&key) {
        return None;
    }
    let mut changes: Vec<_> = extras.chat?.changes_in(turn, path).collect();
    let skipped = changes.len().saturating_sub(CHANGES);
    changes.drain(..skipped);
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.0);
    if skipped > 0 {
        let words = crate::i18n::translate_fmt(
            "chat.changes.earlier",
            "{n} earlier changes to this file aren’t shown here.",
            &[("n", &skipped.to_string())],
        );
        column = column.with_child(line_text(
            words,
            view.ui,
            type_scale::small(),
            view.theme.sub_text(),
        ));
    }
    for (id, diff) in changes {
        column = column.with_child(detail_view::diff(
            diff,
            path,
            &format!("{key}:{id}"),
            ROWS,
            view,
            extras,
        ));
    }
    Some(
        Container::new(column.finish())
            .with_horizontal_padding(10.0)
            .with_padding_top(2.0)
            .with_padding_bottom(10.0)
            .finish(),
    )
}
