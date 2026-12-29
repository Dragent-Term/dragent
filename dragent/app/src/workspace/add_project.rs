//! Add Project dialog: where the project lives (this Mac or a saved
//! machine), how to start it (existing folder, new repository, clone), and
//! the folder. Remote locations browse the machine's folders in a folder
//! picker. Local projects reuse the existing open / create / clone flows.
use super::project_naming::{clone_target_name, default_projects_dir, valid_project_name};
use super::view::WorkspaceView;
use super::{InputEditor, InputEditorEvent, InputMode, ProjectFolderIntent, WorkspaceAction};
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{self as mui, Segment, Size, Tone, Variant};
use crate::process_ext::NoWindow;
use crate::settings::machines_store::{endpoint_label, MachineStatus, MachinesStore};
use crate::shared_input::{shared_input, SharedInputIcon, SharedInputOpts};
use crate::theme::Theme;
use dragent_host::development::{
    DevelopmentRequest as Request, DevelopmentResponse as Response, FileEntry,
};
use std::path::PathBuf;
mod add_project_render;
use add_project_render::*;
use warpui::color::ColorU;
use warpui::elements::{
    Align, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container,
    CrossAxisAlignment, DispatchEventResult, Element, EventHandler, Expanded, Flex, MainAxisSize,
    ParentElement, ScrollbarWidth,
};
use warpui::{ReadView, SingletonEntity, UpdateModel, UpdateView, ViewContext, ViewHandle};
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::{Cursor, FilePickerConfiguration};
use warpui_core::scene::{Border, CornerRadius, Radius};

const DIALOG_WIDTH: f32 = 600.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddProjectMode {
    Pick,
    Create,
    Clone,
}

#[derive(Clone, Debug)]
pub enum BrowserAction {
    Navigate(String),
    Select(String),
    Back,
    Forward,
    Go,
    NewFolder,
    CommitFolder,
    CancelFolder,
    Confirm,
    Cancel,
}

#[derive(Clone, Debug)]
pub enum AddProjectAction {
    Open {
        machine: Option<String>,
    },
    Close,
    ToggleLocationMenu,
    CloseMenus,
    SelectLocal,
    SelectMachine(String),
    ManageMachines,
    Connect,
    /// Trust the host key the chosen machine presented, then connect.
    TrustHostKey,
    Mode(AddProjectMode),
    ChooseDirectory,
    LocalDirectory(PathBuf),
    Browser(BrowserAction),
    ToggleInitGit,
    Submit,
}

#[derive(Clone, Debug)]
pub(crate) enum Inspection {
    Idle,
    Checking,
    Ready { root: String, git: bool },
    Failed(String),
}

#[derive(Clone, Debug)]
pub(crate) enum Listing {
    Loading,
    Failed(String),
    Ready(Vec<FileEntry>),
}

pub(crate) struct DirectoryBrowser {
    pub path: String,
    pub history: Vec<String>,
    pub cursor: usize,
    pub listing: Listing,
    pub selected: Option<String>,
    pub creating_folder: bool,
    pub generation: u64,
    /// The folder list's scroll position.
    pub scroll: ClippedScrollStateHandle,
    /// The dialog body's scroll position.
    pub dialog_scroll: ClippedScrollStateHandle,
}

pub(crate) struct AddProjectEditors {
    pub name: ViewHandle<InputEditor>,
    pub url: ViewHandle<InputEditor>,
    pub folder: ViewHandle<InputEditor>,
    pub search: ViewHandle<InputEditor>,
    pub location: ViewHandle<InputEditor>,
    pub new_folder: ViewHandle<InputEditor>,
}

pub(crate) struct AddProjectDialog {
    pub machine: Option<String>,
    pub mode: AddProjectMode,
    /// Picked directory (Pick) or parent directory (Create / Clone).
    pub path: String,
    pub location_menu_open: bool,
    pub inspection: Inspection,
    pub init_git: bool,
    pub busy: Option<String>,
    pub error: Option<String>,
    pub browser: Option<DirectoryBrowser>,
    /// Browse or submit once the selected machine finishes connecting.
    pub after_connect: Option<AddProjectAction>,
    pub generation: u64,
    pub editors: AddProjectEditors,
    pub search_text: String,
    /// The dialog body's scroll position.
    pub scroll: ClippedScrollStateHandle,
}

fn act(action: AddProjectAction) -> WorkspaceAction {
    WorkspaceAction::AddProject(action)
}

fn browse(action: BrowserAction) -> WorkspaceAction {
    act(AddProjectAction::Browser(action))
}

/// Remote paths are POSIX strings owned by the machine, never local paths.
fn join(parent: &str, name: &str) -> String {
    if parent.ends_with('/') {
        format!("{parent}{name}")
    } else {
        format!("{parent}/{name}")
    }
}

fn parent_of(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some(("", _)) | None => "/".into(),
        Some((parent, _)) => parent.into(),
    }
}

fn basename(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
        .to_string()
}

impl WorkspaceView {
    pub(crate) fn mouse(&self, key: &str) -> MouseStateHandle {
        self.new_tab_picker_mouse_states
            .borrow_mut()
            .entry(key.to_string())
            .or_default()
            .clone()
    }

    fn add_project_editor(
        &self,
        placeholder: &str,
        key: &str,
        size: f32,
        ctx: &mut ViewContext<Self>,
    ) -> ViewHandle<InputEditor> {
        let (ui, theme) = (self.ui_font, self.theme);
        let placeholder = placeholder.to_string();
        let key = format!("add_project_{key}");
        ctx.add_typed_action_view(move |inner| {
            InputEditor::new(
                &placeholder,
                ui,
                crate::theme::text_size(size),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain { key },
                inner.focus_handle(),
            )
        })
    }

    pub(crate) fn handle_add_project_action(
        &mut self,
        action: &AddProjectAction,
        ctx: &mut ViewContext<Self>,
    ) {
        use AddProjectAction::*;
        if let Open { machine } = action {
            self.open_add_project(machine.clone(), ctx);
            ctx.notify();
            return;
        }
        let Some(dialog) = self.add_project.as_mut() else {
            return;
        };
        if !matches!(action, ToggleLocationMenu) {
            dialog.location_menu_open = false;
        }
        match action {
            Open { .. } => {}
            Close => {
                if dialog.busy.is_none() && !self.clone_busy {
                    self.add_project = None;
                }
            }
            ToggleLocationMenu => dialog.location_menu_open = !dialog.location_menu_open,
            CloseMenus => {}
            SelectLocal => {
                if dialog.machine.is_some() {
                    dialog.machine = None;
                    dialog.path = if dialog.mode == AddProjectMode::Pick {
                        String::new()
                    } else {
                        default_projects_dir().to_string_lossy().into_owned()
                    };
                    dialog.inspection = Inspection::Idle;
                    dialog.error = None;
                    dialog.browser = None;
                    dialog.after_connect = None;
                }
            }
            SelectMachine(id) => {
                let id = id.clone();
                dialog.machine = Some(id.clone());
                dialog.inspection = Inspection::Idle;
                dialog.error = None;
                dialog.browser = None;
                dialog.after_connect = None;
                dialog.path = String::new();
                self.ensure_add_project_machine(ctx);
                self.reset_remote_default_path(ctx);
            }
            ManageMachines => {
                self.add_project = None;
                self.show_machines(None, ctx);
            }
            Connect => {
                if let Some(id) = dialog.machine.clone() {
                    let store = MachinesStore::handle(ctx);
                    ctx.update_model(&store, |s, c| s.recover(&id, c));
                }
            }
            TrustHostKey => {
                if let Some(id) = dialog.machine.clone() {
                    let store = MachinesStore::handle(ctx);
                    ctx.update_model(&store, |s, c| s.trust_host_key(&id, c));
                }
            }
            Mode(mode) => {
                let local = dialog.machine.is_none();
                dialog.mode = *mode;
                dialog.error = None;
                dialog.inspection = Inspection::Idle;
                dialog.path = String::new();
                if *mode != AddProjectMode::Pick {
                    if local {
                        dialog.path = default_projects_dir().to_string_lossy().into_owned();
                    } else {
                        self.reset_remote_default_path(ctx);
                    }
                }
            }
            ChooseDirectory => self.choose_add_project_directory(ctx),
            LocalDirectory(path) => {
                dialog.path = path.to_string_lossy().into_owned();
                dialog.error = None;
                let generated = basename(&dialog.path);
                let name = dialog.editors.name.clone();
                ctx.update_view(&name, |e, c| e.set_placeholder(&generated, c));
            }
            Browser(browser_action) => self.handle_browser_action(browser_action, ctx),
            ToggleInitGit => dialog.init_git = !dialog.init_git,
            Submit => self.submit_add_project(ctx),
        }
        ctx.notify();
    }

    /// "Connect remote host" and saved SSH hosts on the start screen: Add
    /// Project on that machine, or Settings → Machines to save it first.
    pub(crate) fn add_remote_project(
        &mut self,
        destination: Option<super::ssh::SshDestination>,
        ctx: &mut ViewContext<Self>,
    ) {
        let store = MachinesStore::handle(ctx);
        ctx.update_model(&store, |s, c| s.reload(c));
        let machine = store.read(ctx, |s, _| {
            // Prefer a machine that works now, then one not yet tried; one
            // that just failed is never picked over either.
            let mut machines: Vec<_> = s.registry.machines.iter().collect();
            machines.sort_by_key(|m| {
                let rank = match s.status(&m.id) {
                    MachineStatus::Connected => 0,
                    MachineStatus::Connecting => 1,
                    MachineStatus::Reconnecting => 2,
                    MachineStatus::Idle => 3,
                    MachineStatus::Error => 4,
                };
                (rank, m.name().to_lowercase())
            });
            match &destination {
                Some(destination) => machines
                    .into_iter()
                    .find(|m| {
                        m.connection.label() == destination.display()
                            || m.connection.host == destination.host
                    })
                    .map(|m| m.id.clone()),
                None => {
                    // The default host for new projects wins
                    // when it still exists; otherwise the healthiest machine.
                    let ids: Vec<String> = machines.iter().map(|m| m.id.clone()).collect();
                    if let Some(preferred) =
                        crate::settings::settings_tasks_hosts::default_machine_id(&ids)
                    {
                        // Only honor the preference if that machine is in the
                        // health-sorted list (it always is when it exists).
                        if machines.iter().any(|m| &m.id == &preferred) {
                            return Some(preferred);
                        }
                    }
                    machines.first().map(|m| m.id.clone())
                }
            }
        });
        match machine {
            Some(machine) => self.handle_add_project_action(
                &AddProjectAction::Open {
                    machine: Some(machine),
                },
                ctx,
            ),
            None => {
                self.show_machines(None, ctx);
                let settings = self.settings_view.clone();
                ctx.update_view(&settings, |view, ctx| {
                    view.prefill_machine(destination.as_ref(), ctx)
                });
            }
        }
    }

    fn open_add_project(&mut self, machine: Option<String>, ctx: &mut ViewContext<Self>) {
        self.add_project_menu = super::view::AddProjectMenu::Closed;
        self.close_settings(ctx);
        let editors = AddProjectEditors {
            name: self.add_project_editor(&crate::i18n::translate("workspace.add_project.name-placeholder", "Defaults to the folder name"), "name", 13.0, ctx),
            url: self.add_project_editor(&crate::i18n::translate("workspace.add_project.url-placeholder", "Enter a repository URL"), "url", 13.0, ctx),
            folder: self.add_project_editor(&crate::i18n::translate("workspace.add_project.folder-placeholder", "Enter a repository name"), "folder", 13.0, ctx),
            search: self.add_project_editor(&crate::i18n::translate("automations.search.placeholder", "Search"), "search", 12.5, ctx),
            location: self.add_project_editor(
                &crate::i18n::translate("workspace.add_project.location-placeholder", "Absolute path, or ~/projects"),
                "location",
                12.5,
                ctx,
            ),
            new_folder: self.add_project_editor(&crate::i18n::translate("workspace.add_project.new-folder-placeholder", "Untitled folder"), "new_folder", 12.5, ctx),
        };
        ctx.subscribe_to_view(&editors.search, |view, _, event, ctx| {
            if let InputEditorEvent::Changed { text, .. } = event {
                if let Some(dialog) = view.add_project.as_mut() {
                    dialog.search_text = text.to_lowercase();
                }
                ctx.notify();
            }
        });
        ctx.subscribe_to_view(&editors.url, |view, _, event, ctx| {
            if let InputEditorEvent::Changed { text, .. } = event {
                if let Some(dialog) = view.add_project.as_ref() {
                    let generated = clone_target_name(text).unwrap_or_default();
                    let name = dialog.editors.name.clone();
                    ctx.update_view(&name, |e, c| {
                        e.set_placeholder(
                            if generated.is_empty() {
                                crate::i18n::intern_label(crate::i18n::translate("workspace.add_project.project-name", crate::i18n::intern_label(crate::i18n::translate("workspace.overlays_sharing.project-name", &crate::i18n::translate("workspace.add_project.project-name", "Project name")))))
                            } else {
                                &generated
                            },
                            c,
                        )
                    });
                }
                ctx.notify();
            }
        });
        ctx.subscribe_to_view(&editors.folder, |view, _, event, ctx| {
            if let InputEditorEvent::Changed { text, .. } = event {
                if let Some(dialog) = view.add_project.as_ref() {
                    let name = dialog.editors.name.clone();
                    let text = text.trim().to_string();
                    ctx.update_view(&name, |e, c| {
                        e.set_placeholder(
                            if text.is_empty() {
                                crate::i18n::intern_label(crate::i18n::translate("workspace.add_project.project-name-placeholder", "Project name"))
                            } else {
                                &text
                            },
                            c,
                        )
                    });
                }
                ctx.notify();
            }
        });
        let focus = editors.name.clone();
        self.add_project = Some(AddProjectDialog {
            machine: machine.clone(),
            mode: AddProjectMode::Pick,
            path: String::new(),
            location_menu_open: false,
            inspection: Inspection::Idle,
            init_git: true,
            busy: None,
            error: None,
            browser: None,
            after_connect: None,
            generation: 0,
            editors,
            search_text: String::new(),
            scroll: ClippedScrollStateHandle::new(),
        });
        if machine.is_some() {
            self.ensure_add_project_machine(ctx);
        }
        ctx.focus(&focus);
    }

    /// Connect the selected machine if needed; the dialog resumes when the
    /// store reports it ready (see `on_machines_changed`).
    fn ensure_add_project_machine(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(id) = self.add_project.as_ref().and_then(|d| d.machine.clone()) else {
            return;
        };
        let store = MachinesStore::handle(ctx);
        let status = store.read(ctx, |s, _| s.status(&id));
        if matches!(status, MachineStatus::Idle | MachineStatus::Error) {
            ctx.update_model(&store, |s, c| s.connect(&id, c));
        }
    }

    fn reset_remote_default_path(&mut self, ctx: &mut ViewContext<Self>) {
        let store = MachinesStore::handle(ctx);
        let Some(dialog) = self.add_project.as_mut() else {
            return;
        };
        let Some(id) = dialog.machine.clone() else {
            return;
        };
        if dialog.mode == AddProjectMode::Pick {
            return;
        }
        let home = store.read(ctx, |s, _| {
            s.connection(&id)
                .and_then(|c| c.environment.as_ref())
                .map(|e| e.home.clone())
        });
        // Per-host worktree location wins; else the machine home.
        dialog.path =
            crate::settings::settings_tasks_hosts::worktree_base_for(&id, home.as_deref());
    }

    /// Called on every machine store change while the dialog is open.
    pub(crate) fn add_project_machines_changed(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(dialog) = self.add_project.as_mut() else {
            return;
        };
        let Some(id) = dialog.machine.clone() else {
            return;
        };
        let store = MachinesStore::handle(ctx);
        let (ready, status, error, host_key_pending, home) = store.read(ctx, |s, _| {
            (
                s.ready_client(&id).is_some(),
                s.status(&id),
                s.connection(&id).and_then(|c| c.error.clone()),
                // The machine strip asks about an untrusted host key itself.
                s.connection(&id).is_some_and(|c| c.host_key.is_some()),
                s.connection(&id)
                    .and_then(|c| c.environment.as_ref())
                    .map(|e| e.home.clone()),
            )
        });
        if !ready {
            // A pending browse/submit gives up when the connection fails.
            if status == MachineStatus::Error && dialog.after_connect.take().is_some() {
                dialog.busy = None;
                dialog.error =
                    Some(error.unwrap_or_else(|| crate::i18n::translate("workspace.add_project.could-not-connect-to-the-machine", "Could not connect to the machine.").into()))
                        .filter(|_| !host_key_pending);
                ctx.notify();
            }
            return;
        }
        if dialog.path.is_empty() && dialog.mode != AddProjectMode::Pick {
            dialog.path =
                crate::settings::settings_tasks_hosts::worktree_base_for(&id, home.as_deref());
        }
        if let Some(next) = dialog.after_connect.take() {
            dialog.busy = None;
            self.handle_add_project_action(&next, ctx);
        }
        ctx.notify();
    }

    fn choose_add_project_directory(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(dialog) = self.add_project.as_mut() else {
            return;
        };
        if dialog.machine.is_none() {
            ctx.open_file_picker(
                move |result, ctx| {
                    if let Ok(paths) = result {
                        if let Some(path) = paths.into_iter().next() {
                            ctx.dispatch_typed_action_deferred(act(
                                AddProjectAction::LocalDirectory(PathBuf::from(path)),
                            ));
                        }
                    }
                },
                FilePickerConfiguration::new().folders_only(),
            );
            return;
        }
        let id = dialog.machine.clone().unwrap_or_default();
        let store = MachinesStore::handle(ctx);
        let (ready, home) = store.read(ctx, |s, _| {
            (
                s.ready_client(&id).is_some(),
                s.connection(&id)
                    .and_then(|c| c.environment.as_ref())
                    .map(|e| e.home.clone()),
            )
        });
        if !ready {
            dialog.after_connect = Some(AddProjectAction::ChooseDirectory);
            self.ensure_add_project_machine(ctx);
            return;
        }
        let start = if dialog.path.is_empty() {
            home.unwrap_or_else(|| "~".into())
        } else {
            dialog.path.clone()
        };
        dialog.browser = Some(DirectoryBrowser {
            path: start.clone(),
            history: vec![start.clone()],
            cursor: 0,
            listing: Listing::Loading,
            selected: (dialog.mode == AddProjectMode::Pick && !dialog.path.is_empty())
                .then(|| dialog.path.clone()),
            creating_folder: false,
            generation: 0,
            scroll: ClippedScrollStateHandle::new(),
            dialog_scroll: ClippedScrollStateHandle::new(),
        });
        let search = dialog.editors.search.clone();
        ctx.update_view(&search, |e, c| e.set_text("", c));
        self.load_browser(start, false, ctx);
    }

    /// List `path` on the machine. `record` pushes it onto back/forward history.
    fn load_browser(&mut self, path: String, record: bool, ctx: &mut ViewContext<Self>) {
        let store = MachinesStore::handle(ctx);
        let Some(dialog) = self.add_project.as_mut() else {
            return;
        };
        let Some(client) = dialog
            .machine
            .as_ref()
            .and_then(|id| store.read(ctx, |s, _| s.ready_client(id)))
        else {
            return;
        };
        let Some(browser) = dialog.browser.as_mut() else {
            return;
        };
        if record {
            browser.history.truncate(browser.cursor + 1);
            browser.history.push(path.clone());
            browser.cursor = browser.history.len() - 1;
        }
        browser.path = path.clone();
        browser.listing = Listing::Loading;
        browser.creating_folder = false;
        browser.generation += 1;
        let generation = browser.generation;
        let location = dialog.editors.location.clone();
        let search = dialog.editors.search.clone();
        ctx.update_view(&location, |e, c| e.set_text(&path, c));
        ctx.update_view(&search, |e, c| e.set_text("", c));
        ctx.spawn(
            async move {
                // OpenProject resolves "~" and symlinks to the canonical folder.
                let Response::Project { root, .. } =
                    client.development(Request::OpenProject { path })?
                else {
                    return Err(crate::i18n::translate("workspace.add_project.could-not-resolve-this-folder", "Could not resolve this folder").to_string());
                };
                let Response::Entries(entries) = client.development(Request::List {
                    root: root.clone(),
                    path: String::new(),
                })?
                else {
                    return Err(crate::i18n::translate("workspace.add_project.could-not-list-this-folder", "Could not list this folder").into());
                };
                Ok((root, entries))
            },
            move |view, result, ctx| {
                let Some(browser) = view
                    .add_project
                    .as_mut()
                    .and_then(|d| d.browser.as_mut())
                    .filter(|b| b.generation == generation)
                else {
                    return;
                };
                match result {
                    Ok((root, entries)) => {
                        if let Some(slot) = browser.history.get_mut(browser.cursor) {
                            *slot = root.clone();
                        }
                        browser.path = root.clone();
                        browser.listing = Listing::Ready(entries);
                        if let Some(location) = view
                            .add_project
                            .as_ref()
                            .map(|d| d.editors.location.clone())
                        {
                            ctx.update_view(&location, |e, c| e.set_text(&root, c));
                        }
                    }
                    Err(e) => browser.listing = Listing::Failed(e),
                }
                ctx.notify();
            },
        );
    }

    fn handle_browser_action(&mut self, action: &BrowserAction, ctx: &mut ViewContext<Self>) {
        let Some(dialog) = self.add_project.as_mut() else {
            return;
        };
        let Some(browser) = dialog.browser.as_mut() else {
            return;
        };
        match action {
            BrowserAction::Navigate(path) => {
                let path = path.clone();
                browser.selected = None;
                self.load_browser(path, true, ctx);
            }
            BrowserAction::Select(path) => {
                browser.selected = if browser.selected.as_deref() == Some(path) {
                    None
                } else {
                    Some(path.clone())
                };
            }
            BrowserAction::Back | BrowserAction::Forward => {
                let next = if matches!(action, BrowserAction::Back) {
                    browser.cursor.checked_sub(1)
                } else {
                    Some(browser.cursor + 1).filter(|c| *c < browser.history.len())
                };
                if let Some(cursor) = next {
                    browser.cursor = cursor;
                    browser.selected = None;
                    let path = browser.history[cursor].clone();
                    self.load_browser(path, false, ctx);
                }
            }
            BrowserAction::Go => {
                let path = dialog
                    .editors
                    .location
                    .read(ctx, |e, _| e.get_text().trim().to_string());
                if path.is_empty() || !(path.starts_with('/') || path.starts_with('~')) {
                    browser.listing = Listing::Failed(
                        crate::i18n::translate("workspace.add_project.enter-an-absolute-path-such-as-home-you-projects", "Enter an absolute path, such as /home/you/projects or ~/projects.").into(),
                    );
                } else {
                    browser.selected = None;
                    self.load_browser(path, true, ctx);
                }
            }
            BrowserAction::NewFolder => {
                browser.creating_folder = true;
                let editor = dialog.editors.new_folder.clone();
                ctx.update_view(&editor, |e, c| e.set_text("", c));
                ctx.focus(&editor);
            }
            BrowserAction::CancelFolder => browser.creating_folder = false,
            BrowserAction::CommitFolder => self.create_browser_folder(ctx),
            BrowserAction::Cancel => dialog.browser = None,
            BrowserAction::Confirm => {
                let chosen = if dialog.mode == AddProjectMode::Pick {
                    browser
                        .selected
                        .clone()
                        .unwrap_or_else(|| browser.path.clone())
                } else {
                    browser
                        .selected
                        .clone()
                        .unwrap_or_else(|| browser.path.clone())
                };
                dialog.browser = None;
                dialog.path = chosen.clone();
                dialog.error = None;
                if dialog.mode == AddProjectMode::Pick {
                    let name = dialog.editors.name.clone();
                    let generated = basename(&chosen);
                    ctx.update_view(&name, |e, c| e.set_placeholder(&generated, c));
                    self.inspect_remote_directory(ctx);
                }
            }
        }
    }

    fn create_browser_folder(&mut self, ctx: &mut ViewContext<Self>) {
        let store = MachinesStore::handle(ctx);
        let Some(dialog) = self.add_project.as_mut() else {
            return;
        };
        let name = dialog
            .editors
            .new_folder
            .read(ctx, |e, _| e.get_text().trim().to_string());
        let Some(browser) = dialog.browser.as_mut() else {
            return;
        };
        browser.creating_folder = false;
        if !valid_project_name(&name) {
            browser.listing =
                Listing::Failed(crate::i18n::translate("workspace.add_project.folder-names-cannot-contain-path-separators", "Folder names cannot contain path separators.").into());
            return;
        }
        let Some(client) = dialog
            .machine
            .as_ref()
            .and_then(|id| store.read(ctx, |s, _| s.ready_client(id)))
        else {
            return;
        };
        let parent = browser.path.clone();
        ctx.spawn(
            async move {
                client.development(Request::Mkdir {
                    root: parent.clone(),
                    path: name.clone(),
                })?;
                Ok::<_, String>(join(&parent, &name))
            },
            |view, result, ctx| {
                match result {
                    Ok(created) => {
                        let parent = parent_of(&created);
                        if let Some(browser) =
                            view.add_project.as_mut().and_then(|d| d.browser.as_mut())
                        {
                            browser.selected = Some(created);
                        }
                        view.load_browser(parent, false, ctx);
                        if let Some(browser) =
                            view.add_project.as_mut().and_then(|d| d.browser.as_mut())
                        {
                            browser.creating_folder = false;
                        }
                    }
                    Err(e) => {
                        if let Some(browser) =
                            view.add_project.as_mut().and_then(|d| d.browser.as_mut())
                        {
                            browser.listing =
                                Listing::Failed(crate::i18n::translate_fmt("workspace.add_project.could-not-create-folder", "Could not create folder: {error}", &[("error", &e.to_string())]));
                        }
                    }
                }
                ctx.notify();
            },
        );
    }

    fn inspect_remote_directory(&mut self, ctx: &mut ViewContext<Self>) {
        let store = MachinesStore::handle(ctx);
        let Some(dialog) = self.add_project.as_mut() else {
            return;
        };
        let Some(client) = dialog
            .machine
            .as_ref()
            .and_then(|id| store.read(ctx, |s, _| s.ready_client(id)))
        else {
            return;
        };
        dialog.generation += 1;
        let generation = dialog.generation;
        dialog.inspection = Inspection::Checking;
        let path = dialog.path.clone();
        ctx.spawn(
            async move {
                match client.development(Request::OpenProject { path })? {
                    Response::Project { root, git } => Ok((root, git)),
                    _ => Err(crate::i18n::translate("workspace.add_project.could-not-inspect-this-directory", "Could not inspect this directory.").to_string()),
                }
            },
            move |view, result, ctx| {
                let Some(dialog) = view
                    .add_project
                    .as_mut()
                    .filter(|d| d.generation == generation)
                else {
                    return;
                };
                dialog.inspection = match result {
                    Ok((root, git)) => Inspection::Ready { root, git },
                    Err(e) => Inspection::Failed(e),
                };
                ctx.notify();
            },
        );
    }

    fn submit_add_project(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(dialog) = self.add_project.as_mut() else {
            return;
        };
        if dialog.busy.is_some() || self.clone_busy {
            return;
        }
        let name = dialog
            .editors
            .name
            .read(ctx, |e, _| e.get_text().trim().to_string());
        let url = dialog
            .editors
            .url
            .read(ctx, |e, _| e.get_text().trim().to_string());
        let folder = dialog
            .editors
            .folder
            .read(ctx, |e, _| e.get_text().trim().to_string());
        let mode = dialog.mode;
        let path = dialog.path.clone();
        dialog.error = None;

        let validation = match mode {
            AddProjectMode::Pick if path.is_empty() => Some(crate::i18n::translate("workspace.add_project.choose-directory", "Choose a directory.")),
            AddProjectMode::Create if !valid_project_name(&folder) => {
                Some(crate::i18n::translate("workspace.add_project.enter-repo-name", "Enter a repository name without path separators."))
            }
            AddProjectMode::Clone if clone_target_name(&url).is_none() => {
                Some(crate::i18n::translate("workspace.action_projects.enter-a-valid-https-or-git-ssh-repository-url", &crate::i18n::translate("workspace.add_project.enter-valid-url", "Enter a valid HTTPS or Git SSH repository URL.")).to_string())
            }
            AddProjectMode::Create | AddProjectMode::Clone if path.is_empty() => {
                Some(crate::i18n::translate("workspace.action_projects.choose-a-project-directory", &crate::i18n::translate("workspace.add_project.choose-project-directory", "Choose a project directory.")).to_string())
            }
            _ => None,
        };
        if let Some(message) = validation {
            dialog.error = Some(message.into());
            return;
        }

        let Some(machine_id) = dialog.machine.clone() else {
            self.submit_local_project(mode, PathBuf::from(&path), folder, url, ctx);
            return;
        };

        let store = MachinesStore::handle(ctx);
        let Some(client) = store.read(ctx, |s, _| s.ready_client(&machine_id)) else {
            dialog.after_connect = Some(AddProjectAction::Submit);
            dialog.busy = Some(crate::i18n::translate("workspace.add_project.connecting", "Connecting…").to_string());
            self.ensure_add_project_machine(ctx);
            return;
        };
        let init_git = dialog.init_git;
        dialog.busy = Some(match mode {
            AddProjectMode::Clone => crate::i18n::translate("workspace.add_project.cloning", "Cloning…"),
            _ => crate::i18n::translate("workspace.add_project.creating", "Creating…"),
        });
        let display_name = (!name.is_empty()).then_some(name);
        ctx.spawn(
            async move {
                let root = match mode {
                    AddProjectMode::Pick => {
                        let Response::Project { root, git } =
                            client.development(Request::OpenProject { path })?
                        else {
                            return Err(crate::i18n::translate("workspace.add_project.could-not-open-this-directory", "Could not open this directory.").to_string());
                        };
                        if !git && init_git {
                            client.development(Request::Init { path: root.clone() })?;
                        }
                        root
                    }
                    AddProjectMode::Create => {
                        client.development(Request::Mkdir {
                            root: path.clone(),
                            path: folder.clone(),
                        })?;
                        let Response::Project { root, .. } = client.development(Request::Init {
                            path: join(&path, &folder),
                        })?
                        else {
                            return Err(crate::i18n::translate("workspace.add_project.could-not-initialize-the-repository", "Could not initialize the repository.").into());
                        };
                        root
                    }
                    AddProjectMode::Clone => {
                        let name = clone_target_name(&url).unwrap_or_default();
                        let Response::Project { root, .. } =
                            client.development(Request::Clone {
                                url,
                                parent: path,
                                name,
                            })?
                        else {
                            return Err(crate::i18n::translate("workspace.add_project.could-not-clone-the-repository", "Could not clone the repository.").into());
                        };
                        root
                    }
                };
                dragent_host::machine_registry::MachineRegistry::update_at(
                    &dragent_host::machine_registry::MachineRegistry::path(),
                    |registry| registry.add_named_project(&machine_id, root, display_name),
                )
            },
            |view, result, ctx| {
                match result {
                    Ok(project) => {
                        view.add_project = None;
                        let store = MachinesStore::handle(ctx);
                        ctx.update_model(&store, |s, c| s.reload(c));
                        view.open_remote_project(&project.id, ctx);
                    }
                    Err(e) => {
                        if let Some(dialog) = view.add_project.as_mut() {
                            dialog.busy = None;
                            dialog.error = Some(e);
                        }
                    }
                }
                ctx.notify();
            },
        );
    }

    fn submit_local_project(
        &mut self,
        mode: AddProjectMode,
        path: PathBuf,
        folder: String,
        url: String,
        ctx: &mut ViewContext<Self>,
    ) {
        match mode {
            AddProjectMode::Pick => {
                self.add_project = None;
                self.receive_project_folder(path, ProjectFolderIntent::OpenFolder, ctx);
            }
            AddProjectMode::Create => {
                let dir = path.join(&folder);
                let result = if dir.exists() {
                    Err(crate::i18n::translate_fmt("workspace.add_project.already-exists", "{path} already exists.", &[("path", &dir.display().to_string())]))
                } else {
                    std::fs::create_dir_all(&dir)
                        .map_err(|e| crate::i18n::translate_fmt("workspace.add_project.could-not-create", "Could not create {path}: {error}", &[("path", &dir.display().to_string()), ("error", &e.to_string())]))
                };
                if let Err(e) = result {
                    if let Some(dialog) = self.add_project.as_mut() {
                        dialog.error = Some(e);
                    }
                    return;
                }
                let init_dir = dir.clone();
                ctx.spawn(
                    async move {
                        crate::git_cmd::GitCommand::new()
                            .arg("init")
                            .current_dir(&init_dir)
                            .no_window()
                            .output()
                            .map_err(|error| crate::i18n::translate_fmt("workspace.add_project.could-not-start-git-init", "Could not start git init: {error}", &[("error", &error.to_string())]))
                    },
                    |_, _, _| {},
                );
                self.add_project = None;
                self.receive_project_folder(dir, ProjectFolderIntent::OpenFolder, ctx);
            }
            AddProjectMode::Clone => {
                // The existing clone flow reports progress through
                // `clone_busy` / `clone_url_error`, which this dialog shows.
                self.clone_url_error = None;
                self.pending_clone_repository = Some(url);
                self.handle_projects_action(
                    &WorkspaceAction::CloneDestinationSelected { parent: path },
                    ctx,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{basename, join, parent_of};

    #[test]
    fn remote_paths_join_and_split_as_posix() {
        assert_eq!(join("/home/dev", "app"), "/home/dev/app");
        assert_eq!(join("/", "srv"), "/srv");
        assert_eq!(parent_of("/home/dev/app"), "/home/dev");
        assert_eq!(parent_of("/srv"), "/");
        assert_eq!(basename("/home/dev/app/"), "app");
    }
}
