//! Files that go with an answer to an agent's question: the row under the
//! field that shows them, and the ways into it (the +, a paste, a drop).

use std::path::PathBuf;

use warpui::elements::{
    Container, CrossAxisAlignment, DispatchEventResult, DropTarget, Element, EventHandler,
    Expanded, Flex, Hoverable, MainAxisSize, ParentElement, Wrap,
};
use warpui::platform::Cursor;
use warpui::{ReadView as _, ViewHandle};
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::actions::ChatAction;
use super::composer::{file_icon, PasteCatcher};
use super::form::GivenFile;
use super::view::{ink, line_text, ChatView, Extras};
use crate::agent::file_drag::{AgentInputDropTarget, TakeFile};
use crate::icons::{render_icon, AppIcon};
use crate::workspace::project_prompt::prompt_plus;
use crate::workspace::InputEditor;

/// Which question of which form files are for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub question: String,
    pub at: usize,
}

/// The field with its +, taking a paste before the text field does.
pub(super) fn field(
    inside: Box<dyn Element>,
    editor: &ViewHandle<InputEditor>,
    place: &Place,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let editor = editor.clone();
    let (emit, to) = (extras.emit.clone(), place.clone());
    let inside = PasteCatcher::new(inside, move |app| {
        editor.read(app, |editor, app| editor.is_focused(app))
    })
    .on_paste(move |event, only_words| {
        emit(
            event,
            ChatAction::FormPaste {
                to: to.clone(),
                only_words,
            },
        )
    })
    .finish();
    let (emit, to) = (extras.emit.clone(), place.clone());
    let key = format!("chat-form:files:{}:{}", place.question, place.at);
    let plus = prompt_plus(&view.theme, view.ctx.mouse_state(&key), move |event| {
        emit(event, ChatAction::FormPickFiles(to.clone()))
    });
    Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(Expanded::new(1.0, inside).finish())
        .with_child(plus)
        .finish()
}

/// What goes with this answer; a click opens it, the cross takes it off.
pub(super) fn chips(
    files: &[GivenFile],
    place: &Place,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Option<Box<dyn Element>> {
    if files.is_empty() {
        return None;
    }
    let theme = view.theme;
    let mut row = Wrap::row().with_spacing(6.0).with_run_spacing(6.0);
    for file in files {
        let key = format!(
            "chat-form:file:{}:{}:{}",
            place.question,
            place.at,
            file.path.display()
        );
        let color = if file.writing {
            ink(&theme, 0.45)
        } else {
            theme.main_text()
        };
        let name = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(file_icon(&file.path, file.folder, &theme))
            .with_child(line_text(file.name(), view.ui, 12.5, color))
            .finish();
        let (emit, path) = (extras.emit.clone(), file.path.clone());
        let name = Hoverable::new(view.ctx.mouse_state(&key), move |_| name)
            .with_cursor(Cursor::PointingHand)
            .on_click(move |event, _, _| emit(event, ChatAction::OpenFile(path.clone())))
            .finish();
        let (emit, path, to) = (extras.emit.clone(), file.path.clone(), place.clone());
        let remove = Hoverable::new(
            view.ctx.mouse_state(&format!("{key}:remove")),
            move |state| {
                let color = if state.is_hovered() {
                    theme.main_text()
                } else {
                    ink(&theme, 0.5)
                };
                Container::new(render_icon(AppIcon::XClose, color, 10.0))
                    .with_uniform_padding(2.0)
                    .finish()
            },
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| {
            emit(
                event,
                ChatAction::FormRemoveFile {
                    from: to.clone(),
                    path: path.clone(),
                },
            )
        })
        .finish();
        let chip = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(name)
            .with_child(remove);
        row = row.with_child(
            Container::new(chip.finish())
                .with_horizontal_padding(8.0)
                .with_vertical_padding(4.0)
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .finish(),
        );
    }
    Some(row.finish())
}

/// Files let go anywhere on the card, from the computer or the file explorer.
pub(super) fn takes_drops(
    card: Box<dyn Element>,
    place: &Place,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let (emit, to) = (extras.emit.clone(), place.clone());
    let take = TakeFile::new(move |event, path| {
        emit(
            event,
            ChatAction::FormAttach {
                to: to.clone(),
                paths: vec![path],
            },
        )
    });
    let (emit, to) = (extras.emit.clone(), place.clone());
    EventHandler::new(DropTarget::new(card, AgentInputDropTarget::Answer(take)).finish())
        .on_files_dropped(move |event, _, paths, _| {
            let paths = paths.iter().map(PathBuf::from).collect();
            emit(
                event,
                ChatAction::FormAttach {
                    to: to.clone(),
                    paths,
                },
            );
            DispatchEventResult::StopPropagation
        })
        .finish()
}
