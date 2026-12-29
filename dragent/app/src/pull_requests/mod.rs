//! Organisation-scoped pull request inbox, review and publishing workflow.
mod avatars;
mod body;
mod check_log;
pub(crate) mod data;
mod describe;
mod file_tree;
mod images;
mod local;
mod menus;
mod page;
pub(crate) mod preview;
use crate::setup::git_provider::GitProvider;
use crate::{
    theme::Theme,
    workspace::{InputEditor, InputMode},
};
use data::*;
use dragent_host::pull_requests::{LineComment, MergeMethod, MetadataField, Operation, ReviewKind};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::{Duration, Instant},
};
use warpui::elements::ClippedScrollStateHandle;
use warpui::fonts::FamilyId;
use warpui::{
    AppContext, Element, Entity, EntityId, TypedActionView, UpdateView, View, ViewContext,
    ViewHandle,
};
use warpui_core::elements::MouseStateHandle;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tab {
    Overview,
    Files,
    Commits,
    Checks,
    Activity,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Filter {
    All,
    Mine,
    ReviewRequested,
    Attention,
    Ready,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picker {
    Project,
    FormProject,
    State,
    Scope,
    Base,
    Source,
    Template,
    Merge,
}
#[derive(Clone, Debug)]
pub enum Action {
    Refresh,
    FocusSearch,
    BackToInbox,
    ExtendLine,
    ShowDrafts,
    Escape,
    PrimarySubmit,
    LoadMore,
    Select(String),
    Project(Option<usize>),
    State(String),
    Filter(Filter),
    Tab(Tab),
    Search,
    File(String),
    Commit(Option<String>),
    Split,
    PreviewImage,
    Tree,
    ToggleDirectory(String),
    Viewed(String),
    HideViewed,
    Link(String),
    Copy(String),
    Connections,
    ConnectProvider(GitProvider),
    InstallProviderTools,
    New,
    Edit,
    Cancel,
    Base(String),
    Source(String),
    /// Start the description from a template; `None` for a blank one.
    Template(Option<usize>),
    /// Write (`false`) or preview (`true`) the description.
    DescriptionTab(bool),
    Describe,
    UndoDescription,
    ToggleBaseMenu,
    ToggleDraft,
    SubmitForm,
    ToggleProjects,
    TogglePicker(Picker),
    ClosePicker,
    ClearPickerSearch,
    MoreDiff,
    Ask(Operation),
    Confirm,
    AcknowledgeOverride,
    Run(Operation),
    MergeMethod(MergeMethod),
    AutoMerge,
    ReviewKind(ReviewKind),
    SubmitReview,
    SendComment,
    Line {
        path: String,
        line: u32,
        side: String,
    },
    RemoveLine(usize),
    AddLine,
    Reply {
        comment: u64,
    },
    CancelReply,
    Resolve {
        thread: String,
        resolved: bool,
    },
    Metadata(MetadataField),
    RemoveMetadata(MetadataField, String),
    SubmitMetadata,
    Handoff(String),
    OpenWorkspace,
    ShowError,
    /// Close the failed check's log.
    CloseLog,
    /// Copy the whole failed check's log.
    CopyLog,
    Close,
}
/// A branch of the project's checkout, from the repository's
/// `localBranches`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LocalBranch {
    pub(crate) name: String,
    pub(crate) upstream: String,
    pub(crate) unpushed: u64,
}
/// A description template from the project's provider.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PrTemplate {
    pub(crate) name: String,
    pub(crate) body: String,
    /// "repository" or "organisation".
    pub(crate) source: String,
}
#[derive(Clone, Debug)]
pub struct ReviewSetup {
    pub target: Target,
    pub number: u64,
    pub head: String,
    pub source: String,
    pub base: String,
    pub title: String,
    pub url: String,
    pub gitlab: bool,
    pub instructions: String,
    pub launch_agent: bool,
}

#[derive(Clone, Debug)]
pub enum Event {
    Error(String),
    OpenUrl(String),
    Copy(String),
    ConnectProvider {
        root: PathBuf,
        provider: GitProvider,
    },
    InstallProviderTools {
        root: PathBuf,
    },
    ReviewSetup(ReviewSetup),
    Close,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Form {
    Connections,
    ReviewDrafts,
    Create,
    Edit,
    Metadata(MetadataField),
}
pub struct PullRequestsView {
    /// A failed check's log, open over the page.
    pub(crate) check_log: Option<check_log::CheckLog>,
    pub(crate) id: EntityId,
    pub(crate) ui: FamilyId,
    pub(crate) mono: FamilyId,
    pub(crate) theme: Theme,
    pub(crate) targets: Vec<Target>,
    pub(crate) project: Option<usize>,
    pub(crate) items: Vec<Item>,
    last_list_query: Option<(String, String)>,
    detail_cache: HashMap<String, (Instant, DetailSnapshot)>,
    pub(crate) selected: Option<String>,
    pub(crate) detail: Option<Item>,
    pub(crate) files: Vec<Value>,
    pub(crate) repository: Value,
    pub(crate) picker: Option<Picker>,
    pub(crate) diff_limit: usize,
    pub(crate) outdated_comments: Vec<LineComment>,
    pub(crate) threads: Vec<Value>,
    pub(crate) selected_file: Option<String>,
    pub(crate) commit: Option<String>,
    pub(crate) commit_files: Option<Vec<Value>>,
    pub(crate) tab: Tab,
    pub(crate) filter: Filter,
    pub(crate) state: String,
    pub(crate) limit: u32,
    pub(crate) query: String,
    pub(crate) server_query: String,
    pub(crate) search: ViewHandle<InputEditor>,
    pub(crate) composer: ViewHandle<InputEditor>,
    pub(crate) title_editor: ViewHandle<InputEditor>,
    /// The pull request description's own editor: the comment box's
    /// composer belongs to the selected review, whose refreshes and drafts
    /// rewrite it.
    pub(crate) description_editor: ViewHandle<InputEditor>,
    pub(crate) description: String,
    pub(crate) base_search: ViewHandle<InputEditor>,
    /// Narrows the Files tab's tree.
    pub(crate) file_filter: ViewHandle<InputEditor>,
    pub(crate) file_query: String,
    pub(crate) body: String,
    pub(crate) title: String,
    pub(crate) base_query: String,
    pub(crate) picker_scroll: ClippedScrollStateHandle,
    pub(crate) base: String,
    /// The branch with the changes; empty until the person picks one.
    pub(crate) form_head: String,
    /// The project's checked-out branch, offered as the source.
    pub(crate) form_current: String,
    pub(crate) form_default: String,
    pub(crate) form_is_gitlab: bool,
    /// Branches on the remote.
    pub(crate) branches: Vec<String>,
    /// The checkout's own branches, most recent first.
    pub(crate) local_branches: Vec<LocalBranch>,
    /// What the chosen branches would make (`Operation::Compare`).
    pub(crate) comparison: Option<Value>,
    pub(crate) comparing: bool,
    compare_generation: u64,
    /// The title filled in from the source branch, replaced when the
    /// source changes unless the person edited it.
    title_auto: Option<String>,
    /// The team's description templates for the project.
    pub(crate) templates: Vec<PrTemplate>,
    pub(crate) template: Option<usize>,
    pub(crate) description_preview: bool,
    pub(crate) describing: bool,
    pub(crate) describe_error: Option<String>,
    describe_generation: u64,
    /// The description Dragent last put in (template or AI); while it is
    /// unchanged, `body_undo` can bring back what it replaced.
    body_auto: Option<String>,
    pub(crate) body_undo: Option<String>,
    pub(crate) draft: bool,
    pub(crate) form: Option<Form>,
    pub(crate) review: ReviewKind,
    pub(crate) reply: Option<u64>,
    pub(crate) line: Option<LineComment>,
    pub(crate) pending: Vec<LineComment>,
    pub(crate) pending_head: String,
    pub(crate) confirmation: Option<Operation>,
    pub(crate) merge_method: MergeMethod,
    pub(crate) auto_merge: bool,
    pub(crate) split: bool,
    pub(crate) image_preview: bool,
    /// The Files tab shows its file tree.
    pub(crate) tree: bool,
    pub(crate) collapsed_dirs: HashSet<String>,
    pub(crate) viewed: HashSet<String>,
    pub(crate) hide_viewed: bool,
    pub(crate) busy: bool,
    pub(crate) loading: bool,
    pub(crate) detail_loading: bool,
    pub(crate) message: Option<String>,
    pub(crate) errors: Vec<String>,
    pub(crate) mouse: RefCell<HashMap<String, MouseStateHandle>>,
    pub(crate) list_scroll: ClippedScrollStateHandle,
    pub(crate) detail_scroll: ClippedScrollStateHandle,
    pub(crate) files_scroll: ClippedScrollStateHandle,
    pub(crate) diff_scroll: ClippedScrollStateHandle,
    pub(crate) form_scroll: ClippedScrollStateHandle,
    pub(crate) width: Cell<f32>,
    review_drafts: HashMap<String, local::Draft>,
    draft_generation: u64,
    /// An unsent new pull request's title and description, kept when its
    /// dialog closes and brought back when it opens again.
    create_draft: Option<(String, String)>,
    created_url: Option<String>,
    scope: String,
    visible: bool,
    generation: u64,
    detail_generation: u64,
    form_generation: u64,
    poll_scheduled: bool,
    pub(crate) preview: bool,
    pub(crate) list_only: bool,
    pub(crate) extend_line: bool,
}
impl Entity for PullRequestsView {
    type Event = Event;
}
impl PullRequestsView {
    pub fn new(ctx: &mut ViewContext<Self>, ui: FamilyId, mono: FamilyId, theme: Theme) -> Self {
        let make = |ctx: &mut ViewContext<Self>, key: &str, placeholder: &str, multi: bool| {
            let key = key.to_string();
            let placeholder = placeholder.to_string();
            ctx.add_typed_action_view(move |c| {
                InputEditor::new(
                    &placeholder,
                    ui,
                    crate::theme::type_scale::body(),
                    theme.main_text(),
                    theme.disabled_text(),
                    theme.accent,
                    theme,
                    if multi {
                        InputMode::MultiLine {
                            key,
                            max_height: 180,
                        }
                    } else {
                        InputMode::Plain { key }
                    },
                    c.focus_handle(),
                )
            })
        };
        let search = make(
            ctx,
            "pr_search",
            &crate::i18n::translate("reviews.search.placeholder", "Search title, branch, author, #number…"),
            false,
        );
        let composer = make(ctx, "pr_composer", &crate::i18n::translate("reviews.composer.placeholder", "Write a comment or review…"), true);
        let title_editor = make(ctx, "pr_title", &crate::i18n::translate("reviews.title.placeholder", "Pull request title"), false);
        let description_editor = make(
            ctx,
            "pr_description",
            &crate::i18n::translate("reviews.description.placeholder", "What changed, why, and how to check it…"),
            true,
        );
        let base_search = make(ctx, "pr_base_search", &crate::i18n::translate("reviews.picker.search_placeholder", "Search…"), false);
        let file_filter = make(ctx, "pr_file_filter", &crate::i18n::translate("reviews.files.filter_placeholder", "Filter files…"), false);
        ctx.subscribe_to_view(&search, |v, e, _, ctx| {
            v.query = ctx.update_view(&e, |e, _| e.get_text().into());
            ctx.notify();
        });
        ctx.subscribe_to_view(&composer, |v, e, _, ctx| {
            v.body = ctx.update_view(&e, |e, _| e.get_text().into());
            ctx.notify();
        });
        ctx.subscribe_to_view(&title_editor, |v, e, _, ctx| {
            v.title = ctx.update_view(&e, |e, _| e.get_text().into());
            ctx.notify();
        });
        ctx.subscribe_to_view(&description_editor, |v, e, _, ctx| {
            v.description = ctx.update_view(&e, |e, _| e.get_text().into());
            ctx.notify();
        });
        ctx.subscribe_to_view(&base_search, |v, e, _, ctx| {
            v.base_query = ctx.update_view(&e, |e, _| e.get_text().into());
            ctx.notify();
        });
        ctx.subscribe_to_view(&file_filter, |v, e, _, ctx| {
            v.file_query = ctx.update_view(&e, |e, _| e.get_text().into());
            ctx.notify();
        });
        Self {
            id: ctx.view_id(),
            ui,
            mono,
            theme,
            targets: vec![],
            project: None,
            items: vec![],
            last_list_query: None,
            detail_cache: HashMap::new(),
            selected: None,
            detail: None,
            files: vec![],
            repository: Value::Null,
            picker: None,
            diff_limit: 500,
            outdated_comments: vec![],
            threads: vec![],
            selected_file: None,
            commit: None,
            commit_files: None,
            tab: Tab::Overview,
            filter: Filter::All,
            state: crate::i18n::translate("tasks.link.state-open", "open").into(),
            limit: 30,
            query: String::new(),
            server_query: String::new(),
            search,
            composer,
            title_editor,
            description_editor,
            description: String::new(),
            base_search,
            file_filter,
            file_query: String::new(),
            body: String::new(),
            title: String::new(),
            base_query: String::new(),
            picker_scroll: ClippedScrollStateHandle::new(),
            base: String::new(),
            form_head: String::new(),
            form_current: String::new(),
            form_default: String::new(),
            local_branches: vec![],
            comparison: None,
            comparing: false,
            compare_generation: 0,
            title_auto: None,
            templates: vec![],
            template: None,
            description_preview: false,
            describing: false,
            describe_error: None,
            describe_generation: 0,
            body_auto: None,
            body_undo: None,
            form_is_gitlab: false,
            branches: vec![],
            draft: false,
            form: None,
            review: ReviewKind::Comment,
            reply: None,
            line: None,
            pending: vec![],
            pending_head: String::new(),
            confirmation: None,
            check_log: None,
            merge_method: MergeMethod::Squash,
            auto_merge: false,
            split: false,
            image_preview: false,
            tree: true,
            collapsed_dirs: HashSet::new(),
            viewed: HashSet::new(),
            hide_viewed: false,
            busy: false,
            loading: false,
            detail_loading: false,
            message: None,
            errors: vec![],
            mouse: RefCell::new(HashMap::new()),
            list_scroll: ClippedScrollStateHandle::new(),
            detail_scroll: ClippedScrollStateHandle::new(),
            files_scroll: ClippedScrollStateHandle::new(),
            diff_scroll: ClippedScrollStateHandle::new(),
            form_scroll: ClippedScrollStateHandle::new(),
            width: Cell::new(1200.0),
            review_drafts: HashMap::new(),
            draft_generation: 0,
            create_draft: None,
            created_url: None,
            scope: String::new(),
            visible: false,
            generation: 0,
            detail_generation: 0,
            form_generation: 0,
            poll_scheduled: false,
            preview: false,
            list_only: false,
            extend_line: false,
        }
    }
}

mod actions;
mod detail;
mod form;
mod handle_action;
mod lifecycle;
mod render;

use actions::*;
use detail::*;
use form::*;
use handle_action::*;
use lifecycle::*;
use render::*;
