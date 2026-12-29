//! The project settings page's behaviour: loading `.dragent/workspace.json`
//! into its editors, the explicit save for those, and the small stored
//! choices (colour, default agent) that apply at once.
use super::action::SettingsAction;
use super::git_settings::RepoSettingsStore;
use super::project_config::{self, CopyRow, Loaded, ProjectFiles};
use super::projects::{ProjectPageAction, ProjectSection};
use super::settings_view::SettingsView;
use super::SettingsEvent;
use crate::workspace::{InputEditor, InputEditorEvent, InputMode};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use warpui::{UpdateView, ViewContext, ViewHandle};

/// What the page keeps between frames for the project it shows.
#[derive(Default)]
pub(crate) struct ProjectPageState {
    pub section: ProjectSection,
    /// Whose file is loaded below.
    pub root: Option<PathBuf>,
    pub loaded: Option<Loaded>,
    /// The editors' content, as typed.
    pub draft: ProjectFiles,
    /// What is on disk now, to tell edits from rest.
    pub saved: ProjectFiles,
    /// Problems the last save found, one line each.
    pub errors: Vec<String>,
    /// Problems with autosaved fields, by field.
    pub field_errors: HashMap<&'static str, String>,
    /// The field last written, for the quiet "Saved" note.
    pub just_saved: Option<(PathBuf, &'static str)>,
    pub env_draft: String,
    /// The typed path for adding a member repository / folder.
    pub member_draft: String,
    /// Outcome of the last member add / re-scan, shown in the section.
    pub member_note: Option<String>,
    pub copy_from_draft: String,
    pub copy_to_draft: String,
    pub copy_example: bool,
    /// Merged named actions for the loaded project.
    pub project_actions: Vec<dragent_workspace_setup::ProjectAction>,
    /// The open action editor form, if any.
    pub action_draft: Option<ActionDraft>,
    /// The file was written by the last click (a note that fades on the
    /// next edit).
    pub file_saved: bool,
}

impl ProjectPageState {
    pub fn dirty(&self) -> bool {
        self.draft != self.saved
    }
}

/// The named-action editor form's state. Text fields live in their
/// editors (read back on Save); toggles and the icon live here.
#[derive(Clone, Debug)]
pub(crate) struct ActionDraft {
    /// The id being edited, or `None` for a new action (its id is
    /// derived from the name on save, then stays stable).
    pub editing_id: Option<String>,
    pub icon: String,
    pub run_on_create: bool,
    pub wait_for_create: bool,
    pub run_on_settle: bool,
    pub stop_on_settle: bool,
    pub auto_open_preview: bool,
    /// First Delete click arms this; the second deletes.
    pub confirm_delete: bool,
    pub error: Option<String>,
}

impl Default for ActionDraft {
    fn default() -> Self {
        Self {
            editing_id: None,
            icon: "play".to_string(),
            run_on_create: false,
            wait_for_create: false,
            run_on_settle: false,
            stop_on_settle: false,
            auto_open_preview: false,
            confirm_delete: false,
            error: None,
        }
    }
}

impl SettingsView {
    /// Store (or clear) the project's chosen icon and refresh what the
    /// sidebar shows for it right away.
    pub(crate) fn apply_project_icon(
        &mut self,
        ctx: &mut ViewContext<Self>,
        root: &Path,
        rel: Option<String>,
    ) {
        RepoSettingsStore::mutate(root, |settings| settings.icon_path = rel.clone());
        match &rel {
            Some(rel) => {
                if let Some(found) = crate::workspace::project_icons::user_icon(root, rel) {
                    crate::workspace::project_icons::remember(vec![(
                        root.to_path_buf(),
                        Some(found),
                    )]);
                }
            }
            None => crate::workspace::project_icons::forget(root),
        }
        let key = format!("repo_icon_path:{}", root.display());
        if let Some(editor) = self.repo_editors.get(&key) {
            let text = rel.clone().unwrap_or_default();
            ctx.update_view(editor, |editor, ectx| editor.set_text(&text, ectx));
        }
        self.note_project_saved(root, "icon_path");
        ctx.emit(SettingsEvent::Project(
            super::ProjectSettingsAction::Changed,
        ));
    }

    pub(crate) fn note_project_saved(&mut self, root: &Path, field: &'static str) {
        self.project_page.just_saved = Some((root.to_path_buf(), field));
    }

    fn make_multiline_editor(
        &mut self,
        ctx: &mut ViewContext<Self>,
        placeholder: &str,
        key: &str,
        initial: &str,
    ) -> ViewHandle<InputEditor> {
        let (ui, theme) = (self.ui_font, self.theme());
        let key = key.to_string();
        let initial = initial.to_string();
        let placeholder = placeholder.to_string();
        ctx.add_typed_action_view(move |inner| {
            InputEditor::new_secure(
                &placeholder,
                ui,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::MultiLine {
                    key,
                    max_height: 150,
                },
                inner.focus_handle(),
                false,
                &initial,
            )
        })
    }

    /// A single-line editor whose text lands in `project_page` (the drafts
    /// of the add rows), committed by their Add buttons.
    fn make_draft_editor(
        &mut self,
        ctx: &mut ViewContext<Self>,
        placeholder: &str,
        key: &str,
    ) -> ViewHandle<InputEditor> {
        self.make_text_editor(ctx, placeholder, key, "", false)
    }

    /// Load `root`'s file into the page when the page is showing another
    /// project, and make sure the editors exist.
    pub(crate) fn sync_project_page(&mut self, ctx: &mut ViewContext<Self>, root: &PathBuf) {
        let key = root.display().to_string();
        if self.project_page.root.as_ref() != Some(root) {
            self.project_page.root = Some(root.clone());
            self.project_page.errors.clear();
            self.project_page.field_errors.clear();
            self.project_page.just_saved = None;
            self.project_page.file_saved = false;
            self.project_page.env_draft.clear();
            self.project_page.member_draft.clear();
            self.project_page.member_note = None;
            self.project_page.copy_from_draft.clear();
            self.project_page.copy_to_draft.clear();
            self.project_page.copy_example = false;
            self.project_page.project_actions.clear();
            self.project_page.action_draft = None;
            self.reload_project_files(ctx, root);
        }
        for (field, placeholder) in [
            ("setup", "npm install\ncp .env.example .env"),
            ("dev", "npm run dev"),
            ("cleanup", "docker compose down"),
        ] {
            let map_key = format!("pcmd_{field}:{key}");
            if self.repo_editors.contains_key(&map_key) {
                continue;
            }
            let initial = match field {
                "setup" => self.project_page.draft.setup.clone(),
                "dev" => self.project_page.draft.dev.clone(),
                _ => self.project_page.draft.cleanup.clone(),
            };
            let editor = self.make_multiline_editor(ctx, placeholder, &map_key, &initial);
            let owner = root.clone();
            ctx.subscribe_to_view(&editor, move |view, _, event, ctx| {
                let InputEditorEvent::Changed { text, .. } = event else {
                    return;
                };
                if view.project_page.root.as_ref() != Some(&owner) {
                    return;
                }
                let target = match field {
                    "setup" => &mut view.project_page.draft.setup,
                    "dev" => &mut view.project_page.draft.dev,
                    _ => &mut view.project_page.draft.cleanup,
                };
                *target = text.to_string();
                view.project_page.file_saved = false;
                ctx.notify();
            });
            self.repo_editors.insert(map_key, editor);
        }
        // The action form's multiline command editor (per project).
        {
            let map_key = format!("pcmd_action:{key}");
            if !self.repo_editors.contains_key(&map_key) {
                let editor = self.make_multiline_editor(ctx, "npm run build", &map_key, "");
                let owner = root.clone();
                ctx.subscribe_to_view(&editor, move |view, _, event, ctx| {
                    let InputEditorEvent::Changed { text, .. } = event else {
                        return;
                    };
                    if view.project_page.root.as_ref() != Some(&owner) {
                        return;
                    }
                    if let Some(draft) = &mut view.project_page.action_draft {
                        draft.confirm_delete = false;
                    }
                    let _ = text;
                    ctx.notify();
                });
                self.repo_editors.insert(map_key, editor);
            }
        }
        for (field, placeholder) in [
            ("env", "API_KEY"),
            ("copy_from", ".env.example"),
            ("copy_to", ".env"),
            ("shared", "node_modules"),
            ("member", "/path/to/repository-or-folder"),
            ("act_name", &crate::i18n::translate("settings.settings_project_page.action-name", "Action name")),
            ("act_preview", "https://localhost:3000"),
            ("act_description", &crate::i18n::translate("settings.settings_project_page.what-this-action-does-optional", "What this action does (optional)")),
        ] {
            let map_key = format!("pdraft_{field}");
            if !self.repo_editors.contains_key(&map_key) {
                let editor = self.make_draft_editor(ctx, placeholder, &map_key);
                self.repo_editors.insert(map_key, editor);
            }
        }
        self.refresh_member_editors(ctx, root);
    }

    /// (Re)create the per-member remote / base-branch editors for `root`
    /// from the stored members, so indices always match the list shown.
    pub(crate) fn refresh_member_editors(&mut self, ctx: &mut ViewContext<Self>, root: &Path) {
        let root_key = root.display().to_string();
        let marker = format!(":{root_key}:");
        let stale: Vec<String> = self
            .repo_editors
            .keys()
            .filter(|key| {
                (key.starts_with("member_remote:") || key.starts_with("member_base:"))
                    && key.contains(&marker)
            })
            .cloned()
            .collect();
        for key in stale {
            self.repo_editors.remove(&key);
        }
        let stored = RepoSettingsStore::get(root).unwrap_or_default();
        for (index, member) in stored.effective_members(root).iter().enumerate() {
            if member.kind.is_git() {
                let remote_key = format!("member_remote:{root_key}:{index}");
                if !self.repo_editors.contains_key(&remote_key) {
                    let editor = self.make_text_editor(
                        ctx,
                        "origin",
                        &remote_key,
                        member.effective_remote(),
                        false,
                    );
                    self.repo_editors.insert(remote_key, editor);
                }
                let base_key = format!("member_base:{root_key}:{index}");
                if !self.repo_editors.contains_key(&base_key) {
                    let initial = member.base_branch.clone().unwrap_or_default();
                    let editor =
                        self.make_text_editor(ctx, &crate::i18n::translate("settings.settings_project_page.default-branch", "Default branch"), &base_key, &initial, false);
                    self.repo_editors.insert(base_key, editor);
                }
            }
        }
    }

    /// Add a member path (typed or picked) to the stored list for `root`,
    /// making the list explicit. Reports why not in `field_errors`.
    pub(crate) fn add_member_path(&mut self, root: &Path, raw: &str, ctx: &mut ViewContext<Self>) {
        use crate::settings::project_members;
        let typed = raw.trim();
        let path = if typed.is_empty() {
            self.project_page.member_draft.trim().to_string()
        } else {
            typed.to_string()
        };
        let Some(member) = project_members::member_at_path(Path::new(&path)) else {
            self.project_page.field_errors.insert(
                "member",
                crate::i18n::translate("settings.settings_project_page.choose-an-existing-folder-to-add-as-a-member", "Choose an existing folder to add as a member.").into(),
            );
            ctx.notify();
            return;
        };
        let anchor = root.to_path_buf();
        let mut added = false;
        RepoSettingsStore::mutate(root, |settings| {
            // Materialise the implicit member before appending, so a
            // single-repo project keeps its root as the first member.
            if !project_members::is_explicit(settings.anchor_root.as_deref(), &settings.members) {
                settings.members = settings.effective_members(&anchor);
            }
            if settings.anchor_root.is_none() {
                settings.anchor_root = Some(anchor.display().to_string());
            }
            added = project_members::add_member(&mut settings.members, member.clone());
        });
        self.project_page.field_errors.remove("member");
        self.project_page.member_note = Some(if added {
            crate::i18n::translate_fmt("settings.settings_project_page.added", "Added {value1} ({value2})", &[("value1", &(member.name()).to_string()), ("value2", &(member.kind.label()).to_string())])
        } else {
            format!("{} is already a member.", member.name())
        });
        self.project_page.member_draft.clear();
        self.clear_draft_editor(ctx, "member");
        self.refresh_member_editors(ctx, root);
        self.note_project_saved(root, "member");
        ctx.emit(SettingsEvent::Project(
            super::ProjectSettingsAction::Changed,
        ));
    }

    fn reload_project_files(&mut self, ctx: &mut ViewContext<Self>, root: &PathBuf) {
        let loaded = project_config::load(root);
        let files = match &loaded {
            Loaded::Found(files) => files.clone(),
            _ => ProjectFiles::default(),
        };
        self.project_page.loaded = Some(loaded);
        self.project_page.project_actions = project_config::merged_actions(root);
        self.project_page.draft = files.clone();
        self.project_page.saved = files.clone();
        self.fill_command_editors(ctx, root, &files);
    }

    fn fill_command_editors(
        &mut self,
        ctx: &mut ViewContext<Self>,
        root: &Path,
        files: &ProjectFiles,
    ) {
        let key = root.display().to_string();
        for (field, text) in [
            ("setup", &files.setup),
            ("dev", &files.dev),
            ("cleanup", &files.cleanup),
        ] {
            if let Some(editor) = self.repo_editors.get(&format!("pcmd_{field}:{key}")) {
                let text = text.clone();
                ctx.update_view(editor, |editor, ectx| editor.set_text(&text, ectx));
            }
        }
    }

    fn clear_draft_editor(&mut self, ctx: &mut ViewContext<Self>, field: &str) {
        if let Some(editor) = self.repo_editors.get(&format!("pdraft_{field}")) {
            ctx.update_view(editor, |editor, ectx| editor.set_text("", ectx));
        }
    }

    /// The text of a draft row, as typed.
    pub(crate) fn handle_project_draft_text(
        &mut self,
        key: &str,
        value: &str,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        match key {
            "pdraft_env" => self.project_page.env_draft = value.to_string(),
            "pdraft_copy_from" => self.project_page.copy_from_draft = value.to_string(),
            "pdraft_copy_to" => self.project_page.copy_to_draft = value.to_string(),
            "pdraft_shared" => self.repo_symlink_draft = value.to_string(),
            "pdraft_member" => self.project_page.member_draft = value.to_string(),
            "pdraft_act_name" | "pdraft_act_preview" | "pdraft_act_description" => {
                if let Some(draft) = &mut self.project_page.action_draft {
                    draft.confirm_delete = false;
                    draft.error = None;
                }
            }
            _ => return false,
        }
        self.project_page.field_errors.remove("draft");
        ctx.notify();
        true
    }

    /// Merge a finished anchor scan into the stored members and note the
    /// outcome. Shared by the local scan and the background remote scan.
    fn finish_member_rescan(
        &mut self,
        root: &Path,
        scanned: Vec<crate::settings::project_members::ProjectMember>,
        ctx: &mut ViewContext<Self>,
    ) {
        use crate::settings::project_members;
        if scanned.is_empty() {
            self.project_page.member_note =
                Some(crate::i18n::translate("settings.settings_project_page.no-repositories-found-under-this-anchor-folder", "No repositories found under this anchor folder.").into());
        } else {
            let anchor = root.to_path_buf();
            let found = scanned.len();
            RepoSettingsStore::mutate(root, |settings| {
                if !project_members::is_explicit(settings.anchor_root.as_deref(), &settings.members)
                {
                    settings.members = settings.effective_members(&anchor);
                }
                if settings.anchor_root.is_none() {
                    settings.anchor_root = Some(anchor.display().to_string());
                }
                settings.members =
                    project_members::merge_members(&anchor, &settings.members, &scanned);
            });
            let total = RepoSettingsStore::get(root)
                .map(|s| s.members.len())
                .unwrap_or(found);
            self.project_page.member_note = Some(crate::i18n::translate_fmt("settings.settings_project_page.anchor-scanned-found-found-total-members-listed", "Anchor scanned: {found} found, {total} members listed.", &[("found", found.to_string().as_str()), ("total", total.to_string().as_str())]));
            self.refresh_member_editors(ctx, root);
            self.note_project_saved(root, "member");
            ctx.emit(SettingsEvent::Project(
                super::ProjectSettingsAction::Changed,
            ));
        }
    }

    pub(crate) fn handle_project_page(
        &mut self,
        action: &ProjectPageAction,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(root) = self.selected_repo_project.clone() else {
            return;
        };
        match action {
            ProjectPageAction::Section(section) => {
                self.project_page.section = *section;
                self.open_picker = None;
            }
            ProjectPageAction::Color(color) => {
                RepoSettingsStore::mutate(&root, |settings| settings.color = color.clone());
                self.note_project_saved(&root, "color");
                ctx.emit(SettingsEvent::Project(
                    super::ProjectSettingsAction::Changed,
                ));
            }
            ProjectPageAction::SetIconPath(rel) => {
                self.apply_project_icon(ctx, &root, rel.clone());
            }
            ProjectPageAction::BrowseIcon => {
                ctx.open_file_picker(
                    move |result, ctx| {
                        if let Ok(paths) = result {
                            if let Some(path) = paths.into_iter().next() {
                                ctx.dispatch_typed_action_deferred(SettingsAction::ProjectPage(
                                    ProjectPageAction::IconPicked(path),
                                ));
                            }
                        }
                    },
                    warpui_core::platform::file_picker::FilePickerConfiguration::new()
                        .set_allowed_file_types(vec![
                            warpui_core::platform::file_picker::FileType::Image,
                        ]),
                );
            }
            ProjectPageAction::IconPicked(path) => {
                let picked = PathBuf::from(&path);
                match picked.strip_prefix(&root) {
                    Ok(rel) => {
                        let rel = rel.to_string_lossy().into_owned();
                        match project_config::check_icon_path(&root, &rel) {
                            Some(problem) => {
                                self.project_page.field_errors.insert("icon_path", problem);
                            }
                            None => {
                                self.project_page.field_errors.remove("icon_path");
                                self.apply_project_icon(ctx, &root, Some(rel));
                            }
                        }
                    }
                    Err(_) => {
                        self.project_page
                            .field_errors
                            .insert("icon_path", crate::i18n::translate("settings.settings_project_page.choose-an-image-inside-this-project", "Choose an image inside this project.").into());
                    }
                }
            }
            ProjectPageAction::DefaultAgent(agent) => {
                RepoSettingsStore::mutate(&root, |settings| settings.default_agent = agent.clone());
                self.open_picker = None;
                self.note_project_saved(&root, "default_agent");
            }
            ProjectPageAction::CreateFile => match project_config::create_file(&root) {
                Ok(()) => {
                    self.reload_project_files(ctx, &root);
                    self.project_page.errors.clear();
                }
                Err(error) => self.project_page.errors = vec![error],
            },
            ProjectPageAction::Save => {
                match project_config::save(&root, &self.project_page.draft) {
                    Ok(()) => {
                        self.project_page.saved = self.project_page.draft.clone();
                        self.project_page.loaded =
                            Some(Loaded::Found(self.project_page.draft.clone()));
                        self.project_page.errors.clear();
                        self.project_page.file_saved = true;
                    }
                    Err(errors) => {
                        self.project_page.errors = errors;
                        self.project_page.file_saved = false;
                    }
                }
            }
            ProjectPageAction::Revert => {
                let files = self.project_page.saved.clone();
                self.project_page.draft = files.clone();
                self.project_page.errors.clear();
                self.project_page.file_saved = false;
                self.fill_command_editors(ctx, &root, &files);
            }
            ProjectPageAction::AddEnv => {
                let name = self.project_page.env_draft.trim().to_string();
                if !project_config::valid_env_name(&name) {
                    self.project_page.field_errors.insert(
                        "draft",
                        crate::i18n::translate("settings.settings_project_page.use-letters-digits-and-underscores-starting-with", "Use letters, digits and underscores, starting with a letter.").into(),
                    );
                } else {
                    if !self.project_page.draft.env.contains(&name) {
                        self.project_page.draft.env.push(name);
                    }
                    self.project_page.env_draft.clear();
                    self.clear_draft_editor(ctx, "env");
                    self.project_page.file_saved = false;
                }
            }
            ProjectPageAction::RemoveEnv(index) => {
                if *index < self.project_page.draft.env.len() {
                    self.project_page.draft.env.remove(*index);
                    self.project_page.file_saved = false;
                }
            }
            ProjectPageAction::ToggleCopyExample => {
                self.project_page.copy_example = !self.project_page.copy_example;
            }
            ProjectPageAction::AddCopy => {
                let from = self.project_page.copy_from_draft.trim().to_string();
                let mut to = self.project_page.copy_to_draft.trim().to_string();
                if to.is_empty() {
                    to = from
                        .trim_end_matches(".example")
                        .trim_end_matches(".sample")
                        .to_string();
                }
                if !project_config::valid_repo_path(&from) || !project_config::valid_repo_path(&to)
                {
                    self.project_page.field_errors.insert(
                        "draft",
                        crate::i18n::translate("settings.settings_project_page.use-paths-inside-the-repository-like-env-example", "Use paths inside the repository, like .env.example.").into(),
                    );
                } else {
                    let row = CopyRow {
                        from,
                        to,
                        example: self.project_page.copy_example,
                    };
                    if !self.project_page.draft.copy.contains(&row) {
                        self.project_page.draft.copy.push(row);
                    }
                    self.project_page.copy_from_draft.clear();
                    self.project_page.copy_to_draft.clear();
                    self.clear_draft_editor(ctx, "copy_from");
                    self.clear_draft_editor(ctx, "copy_to");
                    self.project_page.file_saved = false;
                }
            }
            ProjectPageAction::RemoveCopy(index) => {
                if *index < self.project_page.draft.copy.len() {
                    self.project_page.draft.copy.remove(*index);
                    self.project_page.file_saved = false;
                }
            }
            ProjectPageAction::AddShared => {
                let path = self.repo_symlink_draft.trim().to_string();
                if !project_config::valid_repo_path(&path) {
                    self.project_page.field_errors.insert(
                        "draft",
                        crate::i18n::translate("settings.settings_project_page.use-a-path-inside-the-repository-like-node-modul", "Use a path inside the repository, like node_modules.").into(),
                    );
                } else {
                    RepoSettingsStore::mutate(&root, |settings| {
                        if !settings.symlink_paths.contains(&path) {
                            settings.symlink_paths.push(path.clone());
                        }
                    });
                    self.repo_symlink_draft.clear();
                    self.clear_draft_editor(ctx, "shared");
                    self.note_project_saved(&root, "shared");
                }
            }
            ProjectPageAction::RemoveShared(index) => {
                RepoSettingsStore::mutate(&root, |settings| {
                    if *index < settings.symlink_paths.len() {
                        settings.symlink_paths.remove(*index);
                    }
                });
                self.note_project_saved(&root, "shared");
            }
            ProjectPageAction::BrowseMember => {
                ctx.open_file_picker(
                    move |result, ctx| {
                        if let Ok(paths) = result {
                            if let Some(path) = paths.into_iter().next() {
                                ctx.dispatch_typed_action_deferred(SettingsAction::ProjectPage(
                                    ProjectPageAction::MemberPicked(path),
                                ));
                            }
                        }
                    },
                    warpui_core::platform::file_picker::FilePickerConfiguration::new()
                        .folders_only(),
                );
            }
            ProjectPageAction::MemberPicked(path) => {
                self.add_member_path(&root, path, ctx);
            }
            ProjectPageAction::AddMemberTyped => {
                let raw = self.project_page.member_draft.clone();
                self.add_member_path(&root, &raw, ctx);
            }
            ProjectPageAction::RemoveMember(index) => {
                use crate::settings::project_members;
                let anchor = root.clone();
                RepoSettingsStore::mutate(&root, |settings| {
                    // Removing from the implicit single-member list makes
                    // it explicit and empty.
                    if !project_members::is_explicit(
                        settings.anchor_root.as_deref(),
                        &settings.members,
                    ) {
                        settings.members = settings.effective_members(&anchor);
                    }
                    if settings.anchor_root.is_none() {
                        settings.anchor_root = Some(anchor.display().to_string());
                    }
                    if *index < settings.members.len() {
                        settings.members.remove(*index);
                    }
                });
                self.project_page.member_note = Some(crate::i18n::translate("settings.org-settings.member-removed", "Member removed.").into());
                self.refresh_member_editors(ctx, &root);
                self.note_project_saved(&root, "member");
                ctx.emit(SettingsEvent::Project(
                    super::ProjectSettingsAction::Changed,
                ));
            }
            ProjectPageAction::RescanMembers => {
                use crate::settings::project_members;
                if crate::remote_fs::is_remote(&root) {
                    // Scanning a remote anchor is an SSH round trip per
                    // child: run it in the background and merge on landing.
                    self.project_page.member_note = Some(crate::i18n::translate("settings.settings_project_page.scanning-the-machine", "Scanning the machine…").into());
                    let scan_root = root.clone();
                    let done_root = root.clone();
                    ctx.spawn(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                project_members::scan_anchor_blocking(&scan_root)
                            })
                            .await
                            .unwrap_or_default()
                        },
                        move |view, scanned, ctx| {
                            view.finish_member_rescan(&done_root, scanned, ctx);
                        },
                    );
                } else {
                    let scanned = project_members::scan_anchor(&root);
                    self.finish_member_rescan(&root, scanned, ctx);
                }
            }
            ProjectPageAction::OpenNewAction => {
                self.open_action_editor(&root, None, ctx);
            }
            ProjectPageAction::OpenEditAction(index) => {
                if let Some(action) = self.project_page.project_actions.get(*index).cloned() {
                    self.open_action_editor(&root, Some(action), ctx);
                }
            }
            ProjectPageAction::ToggleActionFlag(flag) => {
                if let Some(draft) = &mut self.project_page.action_draft {
                    draft.confirm_delete = false;
                    draft.error = None;
                    match *flag {
                        "run_on_create" => {
                            draft.run_on_create = !draft.run_on_create;
                            if !draft.run_on_create {
                                draft.wait_for_create = false;
                            }
                        }
                        // Disabled unless run_on_create (see the form).
                        "wait_for_create" => {
                            if draft.run_on_create {
                                draft.wait_for_create = !draft.wait_for_create;
                            }
                        }
                        "run_on_settle" => draft.run_on_settle = !draft.run_on_settle,
                        "stop_on_settle" => draft.stop_on_settle = !draft.stop_on_settle,
                        "auto_open_preview" => draft.auto_open_preview = !draft.auto_open_preview,
                        _ => {}
                    }
                }
            }
            ProjectPageAction::SetActionIcon(icon) => {
                if let Some(draft) = &mut self.project_page.action_draft {
                    draft.icon = icon.clone();
                    draft.confirm_delete = false;
                }
            }
            ProjectPageAction::SaveAction => {
                self.save_action_draft(&root, ctx);
            }
            ProjectPageAction::CancelAction => {
                self.project_page.action_draft = None;
            }
            ProjectPageAction::DeleteEditedAction => {
                let Some(draft) = &self.project_page.action_draft else {
                    return;
                };
                let Some(id) = draft.editing_id.clone() else {
                    return;
                };
                if !draft.confirm_delete {
                    if let Some(draft) = &mut self.project_page.action_draft {
                        draft.confirm_delete = true;
                    }
                    ctx.notify();
                    return;
                }
                match project_config::delete_local_action(&root, &id) {
                    Ok(()) => {
                        self.project_page.action_draft = None;
                        self.project_page.project_actions = project_config::merged_actions(&root);
                        self.note_project_saved(&root, "action");
                        ctx.emit(SettingsEvent::Project(
                            super::ProjectSettingsAction::Changed,
                        ));
                    }
                    Err(error) => {
                        if let Some(draft) = &mut self.project_page.action_draft {
                            draft.error = Some(error);
                            draft.confirm_delete = false;
                        }
                    }
                }
            }
        }
        ctx.notify();
    }

    fn repo_editor_text(&self, ctx: &mut ViewContext<Self>, key: &str) -> String {
        match self.repo_editors.get(key) {
            Some(editor) => ctx.update_view(editor, |editor, _| editor.get_text().to_string()),
            None => String::new(),
        }
    }

    /// Open the action editor form for a new action or an existing one,
    /// filling its editors.
    pub(crate) fn open_action_editor(
        &mut self,
        root: &Path,
        existing: Option<dragent_workspace_setup::ProjectAction>,
        ctx: &mut ViewContext<Self>,
    ) {
        let key = root.display().to_string();
        let (name, command, preview, description) = match &existing {
            Some(action) => (
                action.name.clone(),
                action.command.clone(),
                action.preview_url.clone().unwrap_or_default(),
                action.description.clone().unwrap_or_default(),
            ),
            None => (String::new(), String::new(), String::new(), String::new()),
        };
        for (editor_key, text) in [
            ("pdraft_act_name".to_string(), name),
            ("pdraft_act_preview".to_string(), preview),
            ("pdraft_act_description".to_string(), description),
            (format!("pcmd_action:{key}"), command),
        ] {
            if let Some(editor) = self.repo_editors.get(&editor_key) {
                let text = text.clone();
                ctx.update_view(editor, |editor, ectx| editor.set_text(&text, ectx));
            }
        }
        self.project_page.action_draft = Some(match existing {
            Some(action) => ActionDraft {
                editing_id: Some(action.id),
                icon: if action.icon.is_empty() {
                    "play".into()
                } else {
                    action.icon
                },
                run_on_create: action.run_on_create,
                wait_for_create: action.wait_for_create,
                run_on_settle: action.run_on_settle,
                stop_on_settle: action.stop_on_settle,
                auto_open_preview: action.auto_open_preview,
                confirm_delete: false,
                error: None,
            },
            None => ActionDraft::default(),
        });
    }

    /// Validate and save the action form into the local override.
    fn save_action_draft(&mut self, root: &Path, ctx: &mut ViewContext<Self>) {
        let Some(draft) = self.project_page.action_draft.clone() else {
            return;
        };
        let key = root.display().to_string();
        let name = self.repo_editor_text(ctx, "pdraft_act_name");
        let command = self.repo_editor_text(ctx, &format!("pcmd_action:{key}"));
        let preview = self.repo_editor_text(ctx, "pdraft_act_preview");
        let description = self.repo_editor_text(ctx, "pdraft_act_description");
        let fail =
            |view: &mut SettingsView, message: String, ctx: &mut ViewContext<SettingsView>| {
                if let Some(draft) = &mut view.project_page.action_draft {
                    draft.error = Some(message);
                }
                ctx.notify();
            };
        if name.trim().is_empty() {
            return fail(self, crate::i18n::translate("settings.settings_project_page.give-the-action-a-name", "Give the action a name.").into(), ctx);
        }
        if command.trim().is_empty() {
            return fail(self, crate::i18n::translate("settings.settings_project_page.give-the-action-a-command-to-run", "Give the action a command to run.").into(), ctx);
        }
        let preview = preview.trim();
        let preview_url = if preview.is_empty() {
            None
        } else if preview.starts_with("http://") || preview.starts_with("https://") {
            Some(preview.to_string())
        } else {
            return fail(
                self,
                crate::i18n::translate("settings.settings_project_page.the-preview-page-must-start-with-http-or-https", "The preview page must start with http:// or https://.").into(),
                ctx,
            );
        };
        let id = draft.editing_id.clone().unwrap_or_else(|| {
            project_config::action_id_for_name(&name, &self.project_page.project_actions)
        });
        let action = dragent_workspace_setup::ProjectAction {
            id,
            name: name.trim().to_string(),
            command: command.trim_end().to_string(),
            icon: draft.icon.clone(),
            description: {
                let text = description.trim();
                (!text.is_empty()).then(|| text.to_string())
            },
            preview_url,
            run_on_create: draft.run_on_create,
            wait_for_create: draft.run_on_create && draft.wait_for_create,
            run_on_settle: draft.run_on_settle,
            stop_on_settle: draft.stop_on_settle,
            auto_open_preview: draft.auto_open_preview,
            removed: false,
        };
        match project_config::save_local_action(root, &action) {
            Ok(()) => {
                self.project_page.action_draft = None;
                self.project_page.project_actions = project_config::merged_actions(root);
                self.note_project_saved(root, "action");
                ctx.emit(SettingsEvent::Project(
                    super::ProjectSettingsAction::Changed,
                ));
            }
            Err(error) => {
                if let Some(draft) = &mut self.project_page.action_draft {
                    draft.error = Some(error);
                }
            }
        }
    }
}

impl From<ProjectPageAction> for SettingsAction {
    fn from(action: ProjectPageAction) -> Self {
        SettingsAction::ProjectPage(action)
    }
}
