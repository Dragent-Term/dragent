//! Internal explorer drags copy file context into an agent composer.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use uuid::Uuid;
use warpui::elements::{AcceptedByDropTarget, Draggable, DraggableState, DropTargetData, Element};
use warpui::{EntityId, EventContext};

use crate::chat::composer::ComposerAction;
use crate::terminal::view::actions::TerminalAction;
use crate::workspace::WorkspaceAction;

#[derive(Debug, Clone)]
pub(crate) enum AgentInputDropTarget {
    Terminal(EntityId),
    Workspace {
        view_id: EntityId,
        action: fn(Vec<PathBuf>) -> WorkspaceAction,
    },
    /// An agent chat's message box.
    Chat(EntityId),
    /// An answer to an agent's question.
    Answer(TakeFile),
}

/// What becomes of a file let go there.
#[derive(Clone)]
pub(crate) struct TakeFile(Rc<dyn Fn(&mut EventContext, PathBuf)>);

impl TakeFile {
    pub(crate) fn new(take: impl Fn(&mut EventContext, PathBuf) + 'static) -> Self {
        Self(Rc::new(take))
    }
}

impl std::fmt::Debug for TakeFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TakeFile")
    }
}

impl DropTargetData for AgentInputDropTarget {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl AgentInputDropTarget {
    fn attach(&self, path: &std::path::Path, ctx: &mut EventContext) {
        match self {
            Self::Terminal(view_id) => ctx.dispatch_typed_action_for(
                *view_id,
                TerminalAction::AttachDroppedFiles {
                    paths: vec![path.to_string_lossy().into_owned()],
                },
            ),
            Self::Chat(view_id) => ctx.dispatch_typed_action_for(
                *view_id,
                ComposerAction::AttachPaths(vec![path.to_string_lossy().into_owned()]),
            ),
            Self::Answer(take) => (take.0)(ctx, path.to_path_buf()),
            Self::Workspace { view_id, action } => {
                ctx.dispatch_typed_action_for(*view_id, action(vec![path.to_path_buf()]));
            }
        }
    }
}

pub(crate) fn draggable_file(
    row: Box<dyn Element>,
    state: DraggableState,
    path: PathBuf,
) -> Box<dyn Element> {
    Draggable::new(state, row)
        .with_keep_original_visible(true)
        .with_drop_target_at_pointer()
        .use_copy_cursor_when_dragging_over_drop_target()
        .with_accepted_by_drop_target_fn(|data, _| {
            if data.as_any().is::<AgentInputDropTarget>() {
                AcceptedByDropTarget::Yes
            } else {
                AcceptedByDropTarget::No
            }
        })
        .on_drop(move |ctx, _, _, data| {
            if let Some(target) =
                data.and_then(|data| data.as_any().downcast_ref::<AgentInputDropTarget>())
            {
                target.attach(&path, ctx);
            }
        })
        .finish()
}

/// A chat's row in the sidebar, which a message box takes as a mention.
pub(crate) fn draggable_chat(row: Box<dyn Element>, chat: Uuid, title: String) -> Box<dyn Element> {
    thread_local! {
        static DRAGS: RefCell<HashMap<Uuid, DraggableState>> = RefCell::default();
    }
    let state = DRAGS.with(|drags| drags.borrow_mut().entry(chat).or_default().clone());
    let link = crate::chat::chat_links::link_to(chat);
    Draggable::new(state, row)
        .with_keep_original_visible(true)
        .with_drop_target_at_pointer()
        .use_copy_cursor_when_dragging_over_drop_target()
        .with_accepted_by_drop_target_fn(|data, _| {
            match data.as_any().downcast_ref::<AgentInputDropTarget>() {
                Some(AgentInputDropTarget::Chat(_)) => AcceptedByDropTarget::Yes,
                _ => AcceptedByDropTarget::No,
            }
        })
        .on_drop(move |ctx, _, _, data| {
            let target = data.and_then(|data| data.as_any().downcast_ref::<AgentInputDropTarget>());
            if let Some(AgentInputDropTarget::Chat(view_id)) = target {
                ctx.dispatch_typed_action_for(
                    *view_id,
                    ComposerAction::MentionChat { link: link.clone(), title: title.clone() },
                );
            }
        })
        .finish()
}
