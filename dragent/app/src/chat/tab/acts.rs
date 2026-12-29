//! What the tab's elements ask it to do. Some of them (picture tiles, the
//! viewer) have no way to reach a view directly, so all go through one queue
//! the tab empties on the interface thread.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use warpui::geometry::vector::Vector2F;

use super::find::FindAct;
use super::highlight::HighlightAct;
use super::side::SideAct;
use crate::chat::actions::{ChatAction, Emit};
use crate::chat::media::{TileState, VideoInfo, ViewerAction};

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Row(ChatAction),
    /// The text now highlighted.
    Selected(Option<String>),
    /// Copy the highlighted text, by the keyboard.
    CopySelected,
    /// A button of the bar over the highlighted text.
    Highlight(HighlightAct),
    /// Show more of the past.
    Earlier,
    /// Back to the newest message.
    Latest,
    /// Draw again: the pane has another size.
    Redraw,
    /// A picture came into view.
    LoadPicture(PathBuf),
    /// With its bytes when they came over the network.
    PictureLoaded(PathBuf, TileState, Option<Arc<Vec<u8>>>),
    /// The person lets these pictures of `site` load; `always`: and any other.
    AllowPictures {
        all: Vec<PathBuf>,
        site: String,
        always: bool,
    },
    OpenPicture {
        all: Vec<PathBuf>,
        at: usize,
    },
    Viewer(ViewerAction),
    /// A button of the file being looked at.
    Preview(crate::chat::file_preview::PreviewAct),
    /// Video and audio in a reply.
    Media(MediaAct),
    /// Install the agent or sign in, in a terminal.
    Repair,
    /// Sign in to Dragent, which the agent needs; or not now.
    Account(bool),
    /// Allow what a worker of its team asks, or not: the team, the task, yes.
    AnswerWorker(String, String, bool),
    /// The person's answer to what this lead asked: the team, its message, the words.
    AnswerLead(String, u64, String),
    /// Open the menu of a picture, file or link, where the pointer is.
    Menu(super::menu::MenuOn, Vector2F),
    MenuPick(super::menu::MenuItem),
    MenuClose,
    /// The page of the team it leads.
    OpenTeam(String),
    /// Keep the agent the chat has.
    HandOverCancel,
    /// Have the conversation summed up, then send what is in the box.
    CompactAndSend,
    /// Don't offer that again for now.
    KeepWhole,
    TryAgain,
    /// Letters for the message, which did not have the keyboard.
    Typed(String),
    /// Number key: that choice of the open question.
    Choose(usize),
    HideNotice,
    /// A reply being read aloud is at another word, at its end, or couldn't be
    /// read.
    ReadOut(Option<String>),
    /// A button of the player.
    Reader(super::reading::ReaderAct),
    Find(FindAct),
    /// Show this row of the conversation.
    GoTo(String),
    Page(uuid::Uuid, crate::chat::pages::element::PageAct),
    /// Open this page of the chat beside it.
    ReopenPage(uuid::Uuid),
    /// The person scrolled.
    Scrolled,
    /// The side chat beside the conversation.
    Side(SideAct),
    /// A button of the goal bar.
    Goal(super::goal::GoalAct),
    /// The share panel's buttons.
    #[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
    Share(super::share::ShareAct),
}

#[derive(Clone, Debug, PartialEq)]
pub enum MediaAct {
    /// A video came into view: find its length and a still.
    LoadVideo(PathBuf),
    VideoLoaded(PathBuf, VideoInfo),
    /// An audio file came into view: read its size.
    LoadAudio(PathBuf),
    AudioLoaded(PathBuf, Option<u64>),
    /// Note on a frame of this video: open the frame viewer on it.
    NoteOnFrame(PathBuf),
    /// The frame read, or `None` when none could be read.
    FrameLoaded {
        path: PathBuf,
        at_ms: u64,
        png: Option<Arc<Vec<u8>>>,
        size: Option<(u32, u32)>,
    },
    /// Play this audio file, or stop it if it is playing.
    ToggleAudio(PathBuf),
    /// It ended, or no player could play it.
    AudioEnded(PathBuf, Result<(), ()>),
    /// A sent file came into view: is it still there?
    LookFor(PathBuf),
    LookedFor(PathBuf, bool),
    /// Open this file in the system player.
    Open(PathBuf),
}

#[derive(Clone)]
pub struct Tell(async_channel::Sender<Act>);

impl Tell {
    pub fn new() -> (Self, async_channel::Receiver<Act>) {
        let (sender, acts) = async_channel::unbounded();
        (Tell(sender), acts)
    }

    pub fn act(&self, act: Act) {
        let _ = self.0.try_send(act);
    }

    /// For the conversation's rows.
    pub fn emit(&self) -> Emit {
        let tell = self.clone();
        Rc::new(move |_, action| tell.act(Act::Row(action)))
    }
}
