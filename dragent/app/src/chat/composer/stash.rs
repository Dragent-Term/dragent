//! Messages put aside for later: Cmd/Ctrl+S empties the box into the pile,
//! and in an empty box brings the last one back, or lists them. Each is a
//! file of its own on this computer and stays until the person takes it.

use std::path::{Path, PathBuf};

use uuid::Uuid;
use warpui::elements::{CrossAxisAlignment, Element, Expanded, Flex, Hoverable, ParentElement};
use warpui::platform::Cursor;
use warpui::ViewContext;

use super::draft::{self, Draft};
use super::menu::Menu;
use super::render::{click, ringed, shorten};
use super::view::OpenMenu;
use super::{ChatComposer, ComposerAction};
use crate::icons::{render_icon, AppIcon};
use crate::workspace::project_prompt::{entry_row, menu_card};

const WIDTH: f32 = 420.0;
const MAX_HEIGHT: f32 = 300.0;
/// A row's height, to keep the highlighted one in sight.
const ROW: f32 = 46.0;

/// A message put aside.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Kept {
    pub id: Uuid,
    pub at_ms: i64,
    #[serde(default)]
    pub draft: Draft,
}

#[cfg(not(test))]
fn folder() -> PathBuf {
    dragent_paths::home().join("agent-chats").join("put-aside")
}

/// Never the person's own.
#[cfg(test)]
fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("dragent-put-aside-tests-{}", std::process::id()))
}

fn file(folder: &Path, id: Uuid) -> PathBuf {
    folder.join(format!("{id}.json"))
}

fn put(folder: &Path, kept: &Kept) -> Result<(), String> {
    let bytes = serde_json::to_vec(kept).map_err(|e| e.to_string())?;
    let fresh = folder.join(format!("{}.new", kept.id));
    draft::write_private(&fresh, &bytes)?;
    std::fs::rename(fresh, file(folder, kept.id)).map_err(|e| e.to_string())
}

/// All of them, the last put aside first. One that can't be read stays where
/// it is and is left out.
fn list(folder: &Path) -> Vec<Kept> {
    let Ok(files) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut kept: Vec<Kept> = files
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|end| end == "json"))
        .filter_map(|path| serde_json::from_slice(&std::fs::read(path).ok()?).ok())
        .collect();
    kept.sort_by_key(|kept| std::cmp::Reverse((kept.at_ms, kept.id)));
    kept
}

fn take(folder: &Path, id: Uuid) -> Result<(), String> {
    std::fs::remove_file(file(folder, id)).map_err(|e| e.to_string())
}

/// What a message put aside is called in the list, and what goes with it.
fn label(draft: &Draft) -> (String, Option<String>) {
    let words = draft.shown.as_ref().unwrap_or(&draft.text);
    let mut title = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        title = draft
            .quotes
            .first()
            .map(|quote| match super::answers::read(quote) {
                Some(answer) => answer.line(),
                None => super::quotes::named_by(quote),
            })
            .unwrap_or_default();
    }
    let with = draft.files.len() + draft.links.len() + draft.quotes.len();
    let more = match with {
        0 => None,
        1 => Some(crate::i18n::translate(
            "chat.aside.with-one",
            "1 attachment",
        )),
        n => Some(crate::i18n::translate_fmt(
            "chat.aside.with-more",
            "{n} attachments",
            &[("n", &n.to_string())],
        )),
    };
    if title.is_empty() {
        title = crate::i18n::translate("chat.waiting.attached-files", "Attached files");
    }
    (shorten(&title, 90), more)
}

fn chord() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘S"
    } else {
        "Ctrl+S"
    }
}

impl ChatComposer {
    /// Cmd/Ctrl+S.
    pub(super) fn put_aside(&mut self, ctx: &mut ViewContext<Self>) {
        if self.guest {
            return;
        }
        if self.menu.is_some_and(|open| open.menu == Menu::Aside) {
            return self.close_menu(ctx);
        }
        if !self.has_draft(ctx) {
            return self.look_aside(ctx);
        }
        if self.attachments.writing() {
            self.notice = Some(crate::i18n::translate(
                "chat.aside.still-saving",
                "What you pasted is still being saved. Try again in a moment.",
            ));
            return ctx.notify();
        }
        let draft = self.take_draft(ctx);
        let kept = Kept {
            id: Uuid::new_v4(),
            at_ms: chrono::Utc::now().timestamp_millis(),
            draft: draft.clone(),
        };
        let done = crate::bg::run_result(move || put(&folder(), &kept));
        ctx.spawn(done, move |view, result, ctx| {
            view.notice = Some(match result {
                Ok(()) => crate::i18n::translate_fmt(
                    "chat.aside.put",
                    "Put aside. {keys} in an empty box brings it back.",
                    &[("keys", chord())],
                ),
                Err(error) => {
                    log::warn!("[chat] couldn't put a message aside: {error}");
                    if view.has_draft(ctx) {
                        view.take_back(&draft.text, draft.files, ctx);
                        view.links.extend(draft.links);
                        view.quotes.extend(draft.quotes);
                    } else {
                        view.restore_draft(draft, ctx);
                    }
                    crate::i18n::translate(
                        "chat.aside.failed",
                        "It couldn't be put aside, so it is still here.",
                    )
                }
            });
            view.changed(ctx);
        });
        self.focus_field(ctx);
    }

    /// The box is empty: bring the only one back, or show them.
    fn look_aside(&mut self, ctx: &mut ViewContext<Self>) {
        let done = crate::bg::run_result(|| Ok(list(&folder())));
        ctx.spawn(done, |view, kept, ctx| {
            view.aside = kept.unwrap_or_default();
            match view.aside.len() {
                0 => {
                    view.notice = Some(crate::i18n::translate_fmt(
                        "chat.aside.none",
                        "Nothing is put aside. {keys} keeps what you wrote for later.",
                        &[("keys", chord())],
                    ));
                    view.changed(ctx);
                }
                1 => view.bring_back(0, ctx),
                _ => view.open_aside(ctx),
            }
        });
    }

    fn open_aside(&mut self, ctx: &mut ViewContext<Self>) {
        self.notice = None;
        self.menu = Some(OpenMenu {
            menu: Menu::Aside,
            highlight: 0,
        });
        self.show_aside(0);
        ctx.focus_self();
        self.redraw_fields(ctx);
        self.changed(ctx);
    }

    /// For the preview window: these put aside, the list open.
    pub(crate) fn preview_aside(&mut self, drafts: Vec<Draft>, ctx: &mut ViewContext<Self>) {
        let now = chrono::Utc::now().timestamp_millis();
        self.aside = drafts
            .into_iter()
            .enumerate()
            .map(|(n, draft)| Kept {
                id: Uuid::from_u128(n as u128),
                at_ms: now - n as i64 * 4_000_000,
                draft,
            })
            .collect();
        self.open_aside(ctx);
    }

    pub(super) fn show_aside(&self, at: usize) {
        use warpui::units::IntoPixels;
        let top = (at as f32 * ROW - MAX_HEIGHT / 2.0).max(0.0);
        self.menu_scroll.scroll_to(top.into_pixels());
    }

    /// Put it back in the box. What was typed since goes after it.
    pub(super) fn bring_back(&mut self, at: usize, ctx: &mut ViewContext<Self>) {
        if at >= self.aside.len() {
            return;
        }
        let Kept { id, mut draft, .. } = self.aside.remove(at);
        self.close_menu(ctx);
        let done = crate::bg::run_result(move || {
            let before = draft.files.len();
            draft.files.retain(|path| path.exists());
            // Gone from the pile only now that the box has it. If it was
            // taken in another window meanwhile, it isn't here twice.
            Ok((
                take(&folder(), id).is_ok(),
                before - draft.files.len(),
                draft,
            ))
        });
        ctx.spawn(done, |view, result, ctx| {
            let Ok((there, gone, draft)) = result else {
                return;
            };
            if !there {
                return;
            }
            view.notice = (gone > 0).then(|| {
                crate::i18n::translate(
                    "chat.aside.files-gone",
                    "Some of its files are no longer there.",
                )
            });
            if view.has_draft(ctx) {
                let mut quotes = draft.quotes;
                quotes.append(&mut view.quotes);
                view.quotes = quotes;
                view.links.extend(draft.links);
                view.take_back(&draft.text, draft.files, ctx);
            } else {
                view.restore_draft(draft, ctx);
            }
            view.focus(ctx);
            view.changed(ctx);
        });
    }

    /// Delete one of them for good, with what was pasted into it.
    pub(super) fn drop_aside(&mut self, at: usize, ctx: &mut ViewContext<Self>) {
        if at >= self.aside.len() {
            return;
        }
        let kept = self.aside.remove(at);
        if self.aside.is_empty() {
            self.close_menu(ctx);
        } else if let Some(open) = &mut self.menu {
            open.highlight = open.highlight.min(self.aside.len() - 1);
        }
        crate::bg::detach(move || {
            if take(&folder(), kept.id).is_ok() {
                let pastes = draft::paste_dir();
                for path in kept
                    .draft
                    .files
                    .iter()
                    .filter(|path| path.starts_with(&pastes))
                {
                    draft::delete_paste(path);
                }
            }
        });
        self.changed(ctx);
    }

    pub(super) fn render_aside_menu(&self) -> Box<dyn Element> {
        let theme = self.theme;
        let highlight = self.menu.map(|open| open.highlight);
        let now = chrono::Utc::now().timestamp_millis();
        let mut rows = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (at, kept) in self.aside.iter().enumerate() {
            let (title, with) = label(&kept.draft);
            let when = crate::workspace::task_detail::relative_time(now, kept.at_ms);
            let about = match with {
                Some(with) => format!("{when} · {with}"),
                None => when,
            };
            let row = entry_row(
                self.view_id(),
                &theme,
                self.ui_font(),
                &self.hovers,
                &format!("aside-{}", kept.id),
                render_icon(AppIcon::Inbox, theme.sub_text(), 14.0),
                &title,
                Some(about),
                false,
                ComposerAction::BringBack(at),
            );
            let remove = Hoverable::new(self.hover(format!("aside-x-{}", kept.id)), move |state| {
                let color = if state.is_hovered() {
                    theme.main_text()
                } else {
                    theme.sub_text()
                };
                warpui::elements::Container::new(render_icon(AppIcon::Trash, color, 12.0))
                    .with_uniform_padding(6.0)
                    .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .finish();
            let line = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(Expanded::new(1.0, row).finish())
                .with_child(click(remove, ComposerAction::DropAside(at)))
                .finish();
            rows = rows.with_child(ringed(line, highlight == Some(at), 7.0, &theme));
        }
        let list =
            crate::workspace::picker_list(&theme, &self.menu_scroll, rows.finish(), MAX_HEIGHT);
        menu_card(&theme, list, WIDTH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(at_ms: i64, text: &str) -> Kept {
        Kept {
            id: Uuid::new_v4(),
            at_ms,
            draft: Draft {
                text: text.into(),
                ..Default::default()
            },
        }
    }

    #[test]
    fn the_last_put_aside_comes_first_and_each_goes_only_when_taken() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("aside");
        assert!(list(&folder).is_empty());
        let (one, two) = (kept(1, "one"), kept(2, "two"));
        put(&folder, &one).unwrap();
        put(&folder, &two).unwrap();
        std::fs::write(folder.join("broken.json"), "{").unwrap();
        assert_eq!(list(&folder), [two.clone(), one.clone()]);
        take(&folder, two.id).unwrap();
        assert!(take(&folder, two.id).is_err(), "it is taken once");
        assert_eq!(list(&folder), [one]);
        assert!(folder.join("broken.json").exists());
    }

    #[test]
    fn a_message_is_named_by_its_words_or_what_goes_with_it() {
        let mut draft = Draft {
            text: "Fix\n  the login".into(),
            ..Default::default()
        };
        assert_eq!(label(&draft), ("Fix the login".into(), None));
        draft.text.clear();
        draft.files = vec!["/a".into(), "/b".into()];
        assert_eq!(
            label(&draft),
            ("Attached files".into(), Some("2 attachments".into()))
        );
    }
}
