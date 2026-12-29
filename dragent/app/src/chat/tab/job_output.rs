//! What a command in the background has printed, under its line over the
//! message box. Some agents pass it on as it comes; some write it to a file
//! and only say where.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use dragent_host::chat::{Job, JobKind};
use warpui::elements::{Container, CrossAxisAlignment, Element, Flex, ParentElement};
use warpui::fonts::FamilyId;
use warpui::r#async::Timer;
use warpui::ViewContext;
use warpui_core::scene::{CornerRadius, Radius};

use super::pinned::{small, words};
use super::view::{in_background, ChatTabView};
use super::welcome::Look;
use crate::chat::actions::ChatAction;
use crate::chat::detail_view::{painted, tidy};
use crate::chat::from_events::Conversation;
use crate::chat::step_detail::tail_lines;
use crate::chat::view::ink;
use crate::icons::AppIcon;
use crate::theme::type_scale;

/// Lines in sight.
const LINES: usize = 10;
/// Read from the end of the file.
const BYTES: u64 = 32 * 1024;
const AGAIN: Duration = Duration::from_secs(1);

/// The ends of the files being followed, by their path.
pub type Files = HashMap<PathBuf, String>;

pub fn key(job: &str) -> String {
    format!("job-output:{job}")
}

/// Whether there is, or will be, something to show for it.
pub fn has(job: &Job) -> bool {
    job.kind == JobKind::Command && job.call.is_some()
}

/// What the agent was told when the command went to the background.
fn said<'a>(job: &Job, chat: &'a Conversation) -> Option<&'a str> {
    chat.printed_by(job.call.as_deref()?)
}

/// The file `said` names as the place of the output.
fn named(said: &str) -> Option<PathBuf> {
    let (_, after) = said.split_once("Output is being written to: ")?;
    let (path, _) = after.split_once(".output")?;
    let path = PathBuf::from(format!("{path}.output"));
    (path.is_absolute() && !path.display().to_string().contains('\n')).then_some(path)
}

/// The end of the file, from a whole line on.
#[cfg(not(target_family = "wasm"))]
fn read_end(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let about = file.metadata().ok().filter(|about| about.is_file())?;
    let from = about.len().saturating_sub(BYTES);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut held = Vec::new();
    file.take(BYTES).read_to_end(&mut held).ok()?;
    let text = String::from_utf8_lossy(&held).into_owned();
    Some(match text.split_once('\n') {
        Some((_, whole)) if from > 0 => whole.to_string(),
        _ => text,
    })
}

#[cfg(target_family = "wasm")]
fn read_end(_: &Path) -> Option<String> {
    None
}

impl ChatTabView {
    /// The line of `job` was opened: read its file again and again while it is.
    pub(super) fn follow_output(&mut self, job: String, ctx: &mut ViewContext<Self>) {
        let chat = self.chat.conversation();
        let open = self.chat.is_open(&key(&job));
        let held = chat
            .background()
            .into_iter()
            .find(|held| held.id == job && open);
        let path = held.and_then(|held| named(said(held, chat)?));
        // A file on another machine isn't here to be read.
        let near = !self
            .chat
            .chat()
            .is_some_and(|chat| crate::remote_fs::is_remote(&chat.folder));
        let Some(path) = path.filter(|_| near && !self.is_share_guest()) else {
            return;
        };
        let file = path.clone();
        in_background(
            ctx,
            move || read_end(&file),
            move |view, text, ctx| {
                if let Some(text) = text {
                    if view.job_files.get(&path) != Some(&text) {
                        view.job_files.insert(path, text);
                        ctx.notify();
                    }
                }
                ctx.spawn(Timer::after(AGAIN), move |view, _, ctx| {
                    view.follow_output(job, ctx)
                });
            },
        );
    }
}

/// The last lines of it; opened, under the job's line.
pub fn render(
    look: &Look<'_>,
    mono: FamilyId,
    job: &Job,
    chat: &Conversation,
    files: &Files,
) -> Box<dyn Element> {
    let theme = look.theme;
    let said = said(job, chat).unwrap_or_default();
    let file = named(said);
    let printed = match &file {
        Some(path) => files.get(path).map_or("", String::as_str),
        None => said,
    };
    let (shown, _) = tail_lines(printed, LINES);
    let body = if shown.trim().is_empty() {
        let none = crate::i18n::translate("chat.pinned.no-output", "Nothing printed yet.");
        words(look, none, type_scale::small(), theme.sub_text())
    } else {
        painted(&tidy(shown), theme.sub_text(), theme, mono)
    };
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(body);
    if let Some(path) = file.filter(|path| files.contains_key(path)) {
        let name = crate::i18n::translate("chat.pinned.all-output", "Open all of it in the editor");
        let open = small(
            look,
            &format!("{}:file", key(&job.id)),
            AppIcon::ExternalLink,
            name,
            ChatAction::OpenFile(path),
        );
        column = column.with_child(Flex::row().with_child(open).finish());
    }
    Container::new(column.finish())
        .with_horizontal_padding(10.0)
        .with_vertical_padding(7.0)
        .with_background_color(ink(&theme, 0.06))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_taken_from_what_the_agent_was_told() {
        let said = "Command running in background with ID: b1. Output is being written to: \
                    /tmp/my tasks/b1.output. You will be notified when it completes.";
        assert_eq!(named(said), Some("/tmp/my tasks/b1.output".into()));
        assert_eq!(named("Output is being written to: b1.output"), None);
        assert_eq!(named("Listening on port 3000"), None);
    }

    #[test]
    fn a_long_file_is_read_from_a_whole_line_near_its_end() {
        let path = std::env::temp_dir().join(format!("job-output-{}", std::process::id()));
        let all: String = (0..20_000).map(|n| format!("line {n}\n")).collect();
        std::fs::write(&path, all).unwrap();
        let end = read_end(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(
            end.len() as u64 <= BYTES && end.starts_with("line ") && end.ends_with("line 19999\n")
        );
        assert_eq!(read_end(&path), None);
    }
}
