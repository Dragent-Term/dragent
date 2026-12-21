//! Settings → Quick commands: named terminal snippets managed per scope
//! (global or one project root), run from the terminal workflow palette.

use std::collections::BTreeMap;
use std::path::PathBuf;

use warpui::elements::{Container, CrossAxisAlignment, Element, Flex, MainAxisSize, ParentElement};
use warpui::{UpdateView, ViewContext};

use crate::settings::quick_commands::{
    QuickCommandAction as Kind, QuickCommandScope, TerminalQuickCommand,
};
use crate::theme::Theme;

use super::super::action::SettingsAction;
use super::super::settings_view::SettingsView;
use super::super::widgets::{
    card_rows, danger_button, group_label, page_header, primary_button, row_field,
    secondary_button, segmented_control, setting_row, SegmentOption,
};
use super::super::SettingsEvent;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickCommandAction {
    Save,
    CancelEdit,
    Edit(String),
    /// First click arms the confirm; second click on the same id deletes.
    Delete(String),
    SetKind(Kind),
    SetScopeGlobal,
    /// Set the draft scope to this project root path.
    SetScopeProject(String),
}

fn act(action: QuickCommandAction) -> SettingsAction {
    SettingsAction::QuickCommand(action)
}

pub fn render_quick_commands(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let ui = view.ui_font;
    let id = view.view_id;
    let editing = view.quick_editing_id.is_some();

    let kind_control = segmented_control(
        theme,
        ui,
        id,
        [
            (Kind::TerminalCommand, "Terminal command"),
            (Kind::AgentPrompt, "Agent prompt"),
        ]
        .into_iter()
        .map(|(kind, label)| SegmentOption {
            label: label.to_string(),
            selected: view.quick_draft_action == kind,
            hover: view.hover(&format!("quick_kind_{label}")),
            action: act(QuickCommandAction::SetKind(kind)),
        })
        .collect(),
    );

    let is_global = view.quick_draft_scope_path.trim().is_empty();
    let scope_control = segmented_control(
        theme,
        ui,
        id,
        vec![
            SegmentOption {
                label: "Global".to_string(),
                selected: is_global,
                hover: view.hover("quick_scope_global"),
                action: act(QuickCommandAction::SetScopeGlobal),
            },
            SegmentOption {
                label: "Project".to_string(),
                selected: !is_global,
                hover: view.hover("quick_scope_project"),
                action: act(QuickCommandAction::SetScopeProject(
                    view.project_root.to_string_lossy().into_owned(),
                )),
            },
        ],
    );

    let mut form_rows: Vec<Box<dyn Element>> = Vec::new();
    if let Some(editor) = &view.quick_label_editor {
        form_rows.push(setting_row(
            theme,
            ui,
            "Label",
            Some("Name shown in the terminal palette."),
            row_field(theme, editor),
        ));
    }
    if let Some(editor) = &view.quick_command_editor {
        form_rows.push(setting_row(
            theme,
            ui,
            "Command",
            Some("Shell text to run, or the prompt text for an agent prompt."),
            row_field(theme, editor),
        ));
    }
    form_rows.push(setting_row(theme, ui, "When chosen", None, kind_control));
    form_rows.push(setting_row(
        theme,
        ui,
        "Scope",
        Some("Global runs everywhere; a project runs only in that project's panes."),
        scope_control,
    ));
    if let Some(editor) = &view.quick_scope_editor {
        form_rows.push(setting_row(
            theme,
            ui,
            "Project root",
            Some("Empty for Global. Pick a project below or type its root path."),
            row_field(theme, editor),
        ));
    }
    // Project picker: known projects plus the current one.
    let mut picker = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0);
    let mut seen: Vec<PathBuf> = Vec::new();
    for entry in &view.projects {
        if entry.remote || seen.contains(&entry.root) {
            continue;
        }
        seen.push(entry.root.clone());
        picker = picker.with_child(secondary_button(
            theme,
            ui,
            id,
            view.hover(&format!("quick_project_{}", entry.root.display())),
            &entry.name,
            act(QuickCommandAction::SetScopeProject(
                entry.root.to_string_lossy().into_owned(),
            )),
        ));
    }
    if !seen.contains(&view.project_root) && !view.project_root.as_os_str().is_empty() {
        picker = picker.with_child(secondary_button(
            theme,
            ui,
            id,
            view.hover("quick_project_current"),
            "Current project",
            act(QuickCommandAction::SetScopeProject(
                view.project_root.to_string_lossy().into_owned(),
            )),
        ));
    }
    form_rows.push(setting_row(theme, ui, "Use project", None, picker.finish()));

    let mut buttons = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0);
    buttons = buttons.with_child(primary_button(
        theme,
        ui,
        id,
        view.hover("quick_save"),
        if editing {
            "Save changes"
        } else {
            "Add quick command"
        },
        act(QuickCommandAction::Save),
    ));
    if editing {
        buttons = buttons.with_child(secondary_button(
            theme,
            ui,
            id,
            view.hover("quick_cancel"),
            "Cancel",
            act(QuickCommandAction::CancelEdit),
        ));
    }
    form_rows.push(setting_row(
        theme,
        ui,
        if editing { "Editing" } else { "New command" },
        None,
        buttons.finish(),
    ));

    if let Some(error) = &view.quick_error {
        form_rows.push(setting_row(
            theme,
            ui,
            "Check the form",
            None,
            Container::new(crate::machine_ui::text(ui, error, 12.0, theme.ui_red())).finish(),
        ));
    }

    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(
            theme,
            ui,
            "Quick commands",
            "Reusable terminal snippets. Choose one from a terminal pane with the workflow palette \
             (Ctrl/Cmd+Shift+P): terminal commands run in the pane, agent prompts go to its agent.",
        ))
        .with_child(group_label(theme, ui, if editing { "Edit quick command" } else { "Add quick command" }))
        .with_child(card_rows(theme, form_rows));

    // Grouped list: Global first, then per project root.
    let mut global: Vec<&TerminalQuickCommand> = Vec::new();
    let mut by_project: BTreeMap<PathBuf, Vec<&TerminalQuickCommand>> = BTreeMap::new();
    for cmd in &view.app_settings.quick_commands {
        match &cmd.scope {
            QuickCommandScope::Global => global.push(cmd),
            QuickCommandScope::Project { root } => {
                by_project.entry(root.clone()).or_default().push(cmd)
            }
        }
    }

    let entry_row = |view: &SettingsView, cmd: &TerminalQuickCommand| -> Box<dyn Element> {
        let confirming = view.quick_delete_confirm.as_deref() == Some(cmd.id.as_str());
        let controls = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(secondary_button(
                theme,
                ui,
                id,
                view.hover(&format!("quick_edit_{}", cmd.id)),
                "Edit",
                act(QuickCommandAction::Edit(cmd.id.clone())),
            ))
            .with_child(danger_button(
                theme,
                ui,
                id,
                view.hover(&format!("quick_delete_{}", cmd.id)),
                if confirming {
                    "Confirm delete"
                } else {
                    "Delete"
                },
                act(QuickCommandAction::Delete(cmd.id.clone())),
            ))
            .finish();
        setting_row(
            theme,
            ui,
            &cmd.label,
            Some(&format!("{} · {}", cmd.command, cmd.action.label())),
            controls,
        )
    };

    let group = |title: &str, cmds: &[&TerminalQuickCommand]| {
        let rows: Vec<Box<dyn Element>> = cmds.iter().map(|c| entry_row(view, c)).collect();
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_child(group_label(theme, ui, title))
            .with_child(card_rows(theme, rows))
            .finish()
    };

    if global.is_empty() && by_project.is_empty() {
        col = col.with_child(
            Container::new(crate::machine_ui::text(
                ui,
                "No quick commands yet. Add one above.",
                12.0,
                theme.disabled_text(),
            ))
            .with_padding_top(12.0)
            .finish(),
        );
    } else {
        if !global.is_empty() {
            col = col.with_child(group("Global", &global));
        }
        for (root, cmds) in &by_project {
            let name = view
                .projects
                .iter()
                .find(|p| &p.root == root)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| root.display().to_string());
            col = col.with_child(group(&format!("Project · {name}"), cmds));
        }
    }

    col.finish()
}

impl SettingsView {
    pub(crate) fn ensure_quick_editors(&mut self, ctx: &mut ViewContext<Self>) {
        if self.quick_label_editor.is_none() {
            let initial = self.quick_draft_label.clone();
            self.quick_label_editor =
                Some(self.make_text_editor(ctx, "Git status", "quick_label", &initial, false));
        }
        if self.quick_command_editor.is_none() {
            let initial = self.quick_draft_command.clone();
            self.quick_command_editor =
                Some(self.make_text_editor(ctx, "git status", "quick_command", &initial, false));
        }
        if self.quick_scope_editor.is_none() {
            let initial = self.quick_draft_scope_path.clone();
            self.quick_scope_editor = Some(self.make_text_editor(
                ctx,
                "/path/to/project (empty = Global)",
                "quick_scope_path",
                &initial,
                false,
            ));
        }
    }

    pub(crate) fn handle_quick_text(
        &mut self,
        key: &str,
        value: &str,
        _ctx: &mut ViewContext<Self>,
    ) -> bool {
        match key {
            "quick_label" => self.quick_draft_label = value.to_string(),
            "quick_command" => self.quick_draft_command = value.to_string(),
            "quick_scope_path" => self.quick_draft_scope_path = value.to_string(),
            _ => return false,
        }
        self.quick_error = None;
        true
    }

    fn set_quick_editor_texts(&self, ctx: &mut ViewContext<Self>) {
        if let Some(editor) = &self.quick_label_editor {
            let text = self.quick_draft_label.clone();
            ctx.update_view(editor, |e, ectx| e.set_text(&text, ectx));
        }
        if let Some(editor) = &self.quick_command_editor {
            let text = self.quick_draft_command.clone();
            ctx.update_view(editor, |e, ectx| e.set_text(&text, ectx));
        }
        if let Some(editor) = &self.quick_scope_editor {
            let text = self.quick_draft_scope_path.clone();
            ctx.update_view(editor, |e, ectx| e.set_text(&text, ectx));
        }
    }

    fn clear_quick_draft(&mut self, ctx: &mut ViewContext<Self>) {
        self.quick_draft_label.clear();
        self.quick_draft_command.clear();
        self.quick_draft_scope_path.clear();
        self.quick_draft_action = Kind::TerminalCommand;
        self.quick_editing_id = None;
        self.quick_error = None;
        self.quick_delete_confirm = None;
        self.set_quick_editor_texts(ctx);
    }

    pub(crate) fn handle_quick_command_action(
        &mut self,
        action: &QuickCommandAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            QuickCommandAction::SetKind(kind) => {
                self.quick_draft_action = *kind;
            }
            QuickCommandAction::SetScopeGlobal => {
                self.quick_draft_scope_path.clear();
                self.set_quick_editor_texts(ctx);
            }
            QuickCommandAction::SetScopeProject(path) => {
                self.quick_draft_scope_path = path.clone();
                self.set_quick_editor_texts(ctx);
            }
            QuickCommandAction::CancelEdit => self.clear_quick_draft(ctx),
            QuickCommandAction::Edit(id) => {
                if let Some(cmd) = self
                    .app_settings
                    .quick_commands
                    .iter()
                    .find(|c| &c.id == id)
                    .cloned()
                {
                    self.quick_draft_label = cmd.label;
                    self.quick_draft_command = cmd.command;
                    self.quick_draft_action = cmd.action;
                    self.quick_draft_scope_path = cmd
                        .scope
                        .project_root()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    self.quick_editing_id = Some(cmd.id);
                    self.quick_error = None;
                    self.quick_delete_confirm = None;
                    self.ensure_quick_editors(ctx);
                    self.set_quick_editor_texts(ctx);
                }
            }
            QuickCommandAction::Delete(id) => {
                if self.quick_delete_confirm.as_deref() != Some(id.as_str()) {
                    self.quick_delete_confirm = Some(id.clone());
                    ctx.notify();
                    return;
                }
                self.app_settings.quick_commands.retain(|c| &c.id != id);
                if self.quick_editing_id.as_deref() == Some(id.as_str()) {
                    self.clear_quick_draft(ctx);
                }
                self.quick_delete_confirm = None;
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
            }
            QuickCommandAction::Save => {
                let label = self.quick_draft_label.trim().to_string();
                let command = self.quick_draft_command.trim().to_string();
                if label.is_empty() || command.is_empty() {
                    self.quick_error = Some("Label and command are both required.".to_string());
                    ctx.notify();
                    return;
                }
                let scope_path = self.quick_draft_scope_path.trim();
                // A fresh draft started from the Project segment with the
                // current root filled in is a chosen project; an untouched
                // empty field stays global.
                let scope = if scope_path.is_empty() {
                    QuickCommandScope::Global
                } else {
                    QuickCommandScope::Project {
                        root: PathBuf::from(scope_path),
                    }
                };
                let mut cmd = match &self.quick_editing_id {
                    Some(id) => TerminalQuickCommand {
                        id: id.clone(),
                        label,
                        command,
                        action: self.quick_draft_action,
                        scope,
                    },
                    None => TerminalQuickCommand {
                        id: uuid::Uuid::new_v4().to_string(),
                        label,
                        command,
                        action: self.quick_draft_action,
                        scope,
                    },
                };
                if !cmd.is_valid() {
                    self.quick_error = Some("Label and command are both required.".to_string());
                    ctx.notify();
                    return;
                }
                match self.quick_editing_id.clone() {
                    Some(id) => {
                        if let Some(slot) = self
                            .app_settings
                            .quick_commands
                            .iter_mut()
                            .find(|c| c.id == id)
                        {
                            *slot = cmd.clone();
                        } else {
                            self.app_settings.quick_commands.push(cmd.clone());
                        }
                    }
                    None => self.app_settings.quick_commands.push(cmd.clone()),
                }
                cmd.id.clear();
                self.app_settings.save();
                ctx.emit(SettingsEvent::AppSettingsChanged);
                self.clear_quick_draft(ctx);
            }
        }
        ctx.notify();
    }
}
