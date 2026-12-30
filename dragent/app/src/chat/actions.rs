//! What the chat's rows ask for. A row never does work itself: it emits one
//! of these and the screen around it acts.

use std::path::PathBuf;
use std::rc::Rc;

use dragent_host::chat::Successor;
use warpui::geometry::vector::Vector2F;
use warpui_core::EventContext;

use super::form_files::Place;
use dragent_viewer::terminal::render::cards::choices::Pick;
use crate::terminal::view::actions::TerminalAction;

#[derive(Clone, Debug, PartialEq)]
pub enum ChatAction {
    /// Open or close whatever this key names: flip it in the set the view is
    /// given as `open`.
    Toggle(String),
    /// Copy `text`; `key` names the button, for its confirmation tick.
    Copy {
        key: String,
        text: String,
    },
    /// Copy a link that opens Dragent with `text` written.
    CopyPromptLink {
        key: String,
        text: String,
    },
    /// Read this reply aloud, or stop.
    ReadAloud {
        key: String,
        text: String,
    },
    Answer {
        question: String,
        choice: String,
    },
    /// Send a message that wasn't delivered again.
    Retry {
        id: String,
    },
    /// Take up an interrupted turn.
    Continue,
    /// Continue by itself at that time; `None`: not after all.
    GoOnAt(Option<i64>),
    /// Go on with this chat under `to`: another agent, or another account.
    HandOver(Successor),
    /// Take this message of yours and all that followed out of the chat.
    GoBack {
        id: String,
    },
    /// Going back, and putting the agent's files back first.
    GoBackUndo {
        id: String,
    },
    /// Say this message of yours in a new chat; this one stays as it is.
    SayAfresh {
        id: String,
    },
    /// The pointer came into a turn's changed-files card: ask what can be undone.
    UndoAsk {
        turn: u64,
    },
    /// Undo this turn's files, after the person confirmed.
    Undo {
        turn: u64,
    },
    /// A new chat that starts with this one up to the end of `turn`.
    Branch {
        turn: u64,
    },
    /// Ask a question beside the conversation, quoting these words.
    AskAside {
        quote: Option<String>,
    },
    /// Option number `0…` of the form being filled in.
    Pick(usize),
    /// On to the form's next question, or send it.
    FormNext,
    FormBack,
    /// Choose files to go with an answer.
    FormPickFiles(Place),
    /// These go with it.
    FormAttach {
        to: Place,
        paths: Vec<PathBuf>,
    },
    /// The paste key in its field; `only_words` leaves files out.
    FormPaste {
        to: Place,
        only_words: bool,
    },
    FormRemoveFile {
        from: Place,
        path: PathBuf,
    },
    FormSkip {
        question: String,
    },
    /// Open the web page a service asks for.
    OpenPage(String),
    SavePlan(String),
    CarryOutPlan,
    /// Show the conversation of the subagent this call started.
    OpenAgent(String),
    /// Show a worker of the team this chat leads, by its session and where
    /// that works.
    OpenWorker {
        session: String,
        folder: Option<PathBuf>,
    },
    /// Open the board of a team this chat led.
    OpenTeam(String),
    /// Back to the conversation itself.
    CloseAgent,
    StopJob(String),
    /// Sign in to an outside service the agent wants to use.
    SignIn(String),
    /// Not to be asked again to sign in to it.
    HideSignIn(String),
    /// Run a command of a reply in a terminal beside the chat.
    RunCommand(String),
    /// An answer clicked in a reply: it goes with the next message.
    PickAnswer(Pick),
    /// Send the answers picked.
    SendAnswers,
    /// Open an attached file or image.
    OpenFile(PathBuf),
    /// Open a file at a line: a search match, the first line read.
    OpenFileAt {
        path: PathBuf,
        line: Option<u32>,
    },
    /// The menu of a file, where the pointer is in the window.
    FileMenu {
        path: String,
        at: Vector2F,
    },
    /// The menu of a reply, where the pointer is in the window.
    ReplyMenu {
        id: String,
        at: Vector2F,
    },
    /// Open a web address.
    OpenLink(String),
    /// Comment on lines of a diff in the conversation: from this row of it,
    CommentFrom {
        diff: String,
        row: usize,
    },
    /// to this one,
    CommentTo {
        diff: String,
        row: usize,
    },
    /// the button let go: write it now.
    CommentWrite,
    CommentCancel,
    /// Into the message box, with what was written.
    CommentAdd(super::line_comment::LineComment),
    /// Open a changed file's diff.
    OpenDiff {
        path: String,
    },
}

pub type Emit = Rc<dyn Fn(&mut EventContext, ChatAction)>;

/// For the terminal tabs, which only open, close and copy.
pub fn terminal_emit() -> Emit {
    Rc::new(|event, action| match action {
        ChatAction::Toggle(key) => {
            event.dispatch_typed_action(TerminalAction::ToggleChatLine { key })
        }
        ChatAction::Copy { key, text } => {
            event.dispatch_typed_action(TerminalAction::CopyWithConfirmation { key, text })
        }
        _ => {}
    })
}
