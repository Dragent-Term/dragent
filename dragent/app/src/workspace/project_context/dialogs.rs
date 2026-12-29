//! Project dialog rendering (moved from `project_context`).

use super::*;

impl WorkspaceView {
    fn project_dialog_button(
        &self,
        theme: &Theme,
        ui: FamilyId,
        label: &str,
        action: WorkspaceAction,
        danger: bool,
        enabled: bool,
        key: &str,
    ) -> Box<dyn Element> {
        let workspace_id = self.workspace_view_id;
        let mouse = sidebar_mouse(
            &self.new_tab_picker_mouse_states,
            format!("project_dialog_{key}"),
        );
        let label = label.to_string();
        let red = theme.ui_red();
        let hoverable = Hoverable::new(mouse, move |state| {
            let background = if danger {
                if state.is_hovered() && enabled {
                    ColorU::new(red.r, red.g, red.b, 225)
                } else {
                    red
                }
            } else if state.is_hovered() && enabled {
                theme.sidebar_menu_hover()
            } else {
                theme.surface_2()
            };
            let text_color = if danger {
                theme.on_ui_red()
            } else {
                theme.main_text()
            };
            Container::new(
                Text::new(label.clone(), ui, crate::theme::type_scale::body())
                    .with_color(text_color)
                    .with_style(Properties::default().weight(Weight::Medium))
                    .finish(),
            )
            .with_background_color(background)
            .with_border(Border::all(1.0).with_border_color(if danger {
                red
            } else {
                theme.border()
            }))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .with_padding_left(16.0)
            .with_padding_right(16.0)
            .with_padding_top(9.0)
            .with_padding_bottom(9.0)
            .finish()
        });
        if enabled {
            Box::new(
                hoverable
                    .with_cursor(Cursor::PointingHand)
                    .on_click(move |ctx, _, _| {
                        ctx.dispatch_typed_action_for(workspace_id, action.clone())
                    }),
            )
        } else {
            Box::new(hoverable)
        }
    }

    fn project_dialog(
        &self,
        theme: &Theme,
        ui: FamilyId,
        title: &str,
        body: &str,
        middle: Option<Box<dyn Element>>,
        cancel: WorkspaceAction,
        cancel_enabled: bool,
        confirm: Option<(String, WorkspaceAction, bool, bool)>,
    ) -> Box<dyn Element> {
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(14.0)
            .with_child(
                Text::new(title.to_string(), ui, crate::theme::type_scale::headline())
                    .with_color(theme.main_text())
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .finish(),
            )
            .with_child(
                Text::new(body.to_string(), ui, crate::theme::type_scale::body())
                    .with_color(theme.sub_text())
                    .finish(),
            );
        if let Some(middle) = middle {
            column = column.with_child(middle);
        }
        let mut buttons = Flex::row()
            .with_main_axis_alignment(MainAxisAlignment::End)
            .with_spacing(8.0)
            .with_child(self.project_dialog_button(
                theme,
                ui,
                &crate::i18n::translate("tasks.form.cancel", "Cancel"),
                cancel,
                false,
                cancel_enabled,
                "cancel",
            ));
        if let Some((label, action, danger, enabled)) = confirm {
            buttons = buttons.with_child(
                self.project_dialog_button(theme, ui, &label, action, danger, enabled, "confirm"),
            );
        }
        column = column.with_child(
            Container::new(buttons.finish())
                .with_padding_top(8.0)
                .finish(),
        );
        let card = Container::new(column.finish())
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.border()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
            .with_padding_left(24.0)
            .with_padding_right(24.0)
            .with_padding_top(24.0)
            .with_padding_bottom(22.0)
            .finish();
        let centered = ConstrainedBox::new(card).with_max_width(480.0).finish();
        Container::new(Align::new(centered).finish())
            .with_background_color(theme.scrim(165))
            .finish()
    }

    pub(crate) fn render_project_group_dialog(
        &self,
        theme: &Theme,
        ui: FamilyId,
    ) -> Box<dyn Element> {
        let editor = crate::shared_input::shared_input(
            theme,
            &self.project_group_name_editor,
            crate::shared_input::SharedInputOpts {
                ..Default::default()
            },
        );
        let body = self
            .project_group_error
            .as_deref()
            .unwrap_or_else(|| crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.name-the-group", "Name the group for this project.")));
        self.project_dialog(
            theme,
            ui,
            &crate::i18n::translate("workspace.project_context.new-group", "New group"),
            body,
            Some(editor),
            WorkspaceAction::CancelProjectGroup,
            true,
            Some((
                crate::i18n::translate("workspace.project_context.create-group", "Create group"),
                WorkspaceAction::SubmitProjectGroup,
                false,
                true,
            )),
        )
    }

    pub(crate) fn render_project_rename_dialog(
        &self,
        theme: &Theme,
        ui: FamilyId,
    ) -> Box<dyn Element> {
        let editor = crate::shared_input::shared_input(
            theme,
            &self.project_rename_editor,
            crate::shared_input::SharedInputOpts {
                ..Default::default()
            },
        );
        let placeholder = self
            .project_rename_root
            .as_ref()
            .and_then(|root| root.file_name())
            .and_then(|name| name.to_str())
            .map(|n| n.to_string()).unwrap_or_else(|| crate::i18n::translate("workspace.project_context.project-fallback", "project"));
        self.project_dialog(
            theme,
            ui,
            &crate::i18n::translate("workspace.project_context.edit-project", "Edit project"),
            &crate::i18n::translate_fmt("workspace.project_context.project-name-hint", "Project name (empty uses the folder name: {placeholder})", &[("placeholder", placeholder.as_str())]),
            Some(editor),
            WorkspaceAction::CancelProjectRename,
            true,
            Some((
                crate::i18n::translate("workspace.common.save", "Save"),
                WorkspaceAction::SubmitProjectRename,
                false,
                true,
            )),
        )
    }

    pub(crate) fn render_project_dev_dialog(
        &self,
        theme: &Theme,
        ui: FamilyId,
    ) -> Box<dyn Element> {
        let editor = crate::shared_input::shared_input(
            theme,
            &self.project_dev_editor,
            crate::shared_input::SharedInputOpts {
                ..Default::default()
            },
        );
        let name = self
            .project_dev_root
            .as_ref()
            .and_then(|root| root.file_name())
            .and_then(|name| name.to_str())
            .map(|n| n.to_string()).unwrap_or_else(|| crate::i18n::translate("workspace.project_context.this-project", "this project"));
        let body = self.project_dev_error.clone().unwrap_or_else(|| {
            crate::i18n::translate_fmt("workspace.project_context.command-to-run-at", "Command to run at {name}. It runs in a terminal you can watch and stop.", &[("name", name.as_str())])
        });
        self.project_dialog(
            theme,
            ui,
            &crate::i18n::translate("workspace.project_context.start-dev", "Start dev"),
            &body,
            Some(editor),
            WorkspaceAction::CancelProjectDev,
            true,
            Some((crate::i18n::translate("workspace.left_panel.run", "Run"), WorkspaceAction::SubmitProjectDev, false, true)),
        )
    }

    /// The setup-script review dialog: exactly what this project's
    /// `.dragent/workspace.json` would run, with trust / run-once /
    /// dismiss decisions. Nothing runs until one is chosen.
    pub(crate) fn render_setup_review_dialog(
        &self,
        theme: &Theme,
        ui: FamilyId,
    ) -> Box<dyn Element> {
        let (root, config) = match self.setup_review.as_ref() {
            Some(super::super::workspace_setup::SetupReview::Config { root, config, .. }) => {
                (root, config)
            }
            Some(super::super::workspace_setup::SetupReview::Candidate {
                root,
                candidate,
                policy,
                ..
            }) => {
                return self.render_setup_candidate_dialog(theme, ui, root, candidate, policy);
            }
            None => unreachable!("setup review dialog renders only with state"),
        };
        let project = root
            .file_name()
            .and_then(|name| name.to_str())
            .map(|n| n.to_string()).unwrap_or_else(|| crate::i18n::translate("workspace.project_context.this-project-cap", "This project"));
        let text = |body: String, size: f32, color: ColorU| {
            Text::new(body, ui, crate::theme::text_size(size))
                .with_color(color)
                .soft_wrap(false)
                .with_clip(ClipConfig::ellipsis())
                .finish()
        };
        let caption = |label: &str| text(label.to_string(), 10.5, theme.sub_text());
        let mut col = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.0)
            .with_child(
                Text::new(crate::i18n::translate("workspace.left_panel.setup-script", "Setup script"), ui, crate::theme::type_scale::large())
                    .with_color(theme.main_text())
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .finish(),
            )
            .with_child(text(
                crate::i18n::translate_fmt("workspace.project_context.defines-this", "{project} defines this in .dragent/workspace.json. Nothing runs until you choose.", &[("project", project.as_str())]),
                11.5,
                theme.sub_text(),
            ));
        if !config.init.is_empty() {
            col = col.with_child(caption(&crate::i18n::translate("workspace.project_context.setup-steps", "SETUP STEPS")));
            for step in config.init.iter().take(12) {
                let mut meta: Vec<String> = Vec::new();
                if let Some(cwd) = &step.cwd {
                    meta.push(crate::i18n::translate_fmt("workspace.project_context.in-folder", "in {folder}", &[("folder", cwd.as_str())]));
                }
                if let Some(platforms) = &step.platforms {
                    meta.push(platforms.join(", "));
                }
                meta.push(crate::i18n::translate_fmt("workspace.project_context.timeout-secs", "{seconds}s timeout", &[("seconds", &step.timeout_secs_or_default().to_string())]));
                col = col
                    .with_child(text(step.describe(), 12.0, theme.main_text()))
                    .with_child(text(meta.join(" · "), 10.5, theme.sub_text()));
            }
            if config.init.len() > 12 {
                col = col.with_child(text(
                    crate::i18n::translate_fmt("workspace.project_context.and-more", "…and {count} more", &[("count", &(config.init.len() - 12).to_string())]),
                    11.5,
                    theme.sub_text(),
                ));
            }
        }
        let missing = super::super::workspace_setup::missing_setup_env(config);
        if !missing.is_empty() {
            col = col.with_child(text(
                crate::i18n::translate_fmt("workspace.project_context.needs-environment", "Needs environment: {names} — names only; values stay in your environment.", &[("names", &missing.join(", "))]),
                11.5,
                theme.ui_red(),
            ));
        }
        if !config.copy.is_empty() {
            col = col.with_child(caption(&crate::i18n::translate("workspace.project_context.files-brought-in", "FILES BROUGHT IN")));
            for entry in &config.copy {
                let line = match (&entry.from, &entry.from_example) {
                    (Some(from), _) => crate::i18n::translate_fmt("workspace.project_context.copy-from-to", "Copy {from} to {to}", &[("from", from.as_str()), ("to", entry.to.as_str())]),
                    (_, Some(example)) => crate::i18n::translate_fmt("workspace.project_context.create-from-example", "Create {to} from {example}", &[("to", entry.to.as_str()), ("example", example.as_str())]),
                    (None, None) => continue,
                };
                col = col.with_child(text(line, 12.0, theme.main_text()));
            }
        }
        if !config.cleanup.is_empty() {
            col = col.with_child(text(
                if config.cleanup.len() == 1 {
                    crate::i18n::translate_fmt("workspace.project_context.cleanup-steps-one", "{count} cleanup step runs before this workspace is deleted.", &[("count", &config.cleanup.len().to_string())])
                } else {
                    crate::i18n::translate_fmt("workspace.project_context.cleanup-steps-other", "{count} cleanup steps run before this workspace is deleted.", &[("count", &config.cleanup.len().to_string())])
                },
                11.5,
                theme.sub_text(),
            ));
        }
        if !config.launch.is_empty() {
            let mut names: Vec<String> = config.launch.keys().cloned().collect();
            names.sort();
            col = col.with_child(text(
                crate::i18n::translate_fmt("workspace.project_context.launch-profiles", "Launch profiles: {names}", &[("names", &names.join(", "))]),
                11.5,
                theme.sub_text(),
            ));
        }
        let hover = |key: &str| {
            self.new_tab_picker_mouse_states
                .borrow_mut()
                .entry(key.to_string())
                .or_default()
                .clone()
        };
        let button = |key: &str,
                      label: &str,
                      variant: crate::machine_ui::Variant,
                      action: WorkspaceAction| {
            crate::machine_ui::button(
                theme,
                ui,
                self.workspace_view_id,
                hover(key),
                None,
                label,
                variant,
                crate::machine_ui::Size::Xs,
                true,
                action,
            )
        };
        let buttons = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
            .with_child(button(
                "setup-review-later",
                &crate::i18n::translate("workspace.project_context.later", "Later"),
                crate::machine_ui::Variant::Secondary,
                WorkspaceAction::CloseSetupReview,
            ))
            .with_child(button(
                "setup-review-dismiss",
                &crate::i18n::translate("workspace.left_panel.dismiss", "Dismiss"),
                crate::machine_ui::Variant::Secondary,
                WorkspaceAction::DismissSetupCard { root: root.clone() },
            ))
            .with_child(button(
                "setup-review-once",
                &crate::i18n::translate("workspace.project_context.run-once", "Run once"),
                crate::machine_ui::Variant::Secondary,
                WorkspaceAction::RunSetupOnce,
            ))
            .with_child(button(
                "setup-review-trust",
                &crate::i18n::translate("workspace.project_context.trust-and-run", "Trust and run"),
                crate::machine_ui::Variant::Primary,
                WorkspaceAction::TrustAndRunSetup,
            ))
            .finish();
        col = col.with_child(Container::new(buttons).with_margin_top(4.0).finish());
        ConstrainedBox::new(
            Container::new(col.finish())
                .with_background_color(theme.surface_1())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
                .with_padding_left(16.0)
                .with_padding_right(16.0)
                .with_padding_top(16.0)
                .with_padding_bottom(16.0)
                .finish(),
        )
        .with_width(460.0)
        .finish()
    }

    /// The detected-setup dialog: a setup found in the repo's files,
    /// offered for saving into `.dragent/workspace.local.json`.
    /// Package-manager guesses stay editable until saved; imported
    /// configs are shown as written.
    pub(crate) fn render_setup_candidate_dialog(
        &self,
        theme: &Theme,
        ui: FamilyId,
        root: &Path,
        candidate: &super::super::workspace_setup::SetupCandidate,
        policy: &Option<String>,
    ) -> Box<dyn Element> {
        let text = |body: String, size: f32, color: ColorU| {
            Text::new(body, ui, crate::theme::text_size(size))
                .with_color(color)
                .soft_wrap(false)
                .with_clip(ClipConfig::ellipsis())
                .finish()
        };
        let mut col = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.0)
            .with_child(
                Text::new(crate::i18n::translate("workspace.left_panel.setup-script", "Setup script"), ui, crate::theme::type_scale::large())
                    .with_color(theme.main_text())
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .finish(),
            )
            .with_child(text(
                if candidate.source_label == "manual entry" {
                    crate::i18n::translate("workspace.project_context.manual-entry-body", "Write a setup command for this project. Saving stores it in .dragent/workspace.local.json; new workspaces offer it for trust before anything runs.")
                } else {
                    crate::i18n::translate_fmt("workspace.project_context.detected-save-body", "Detected from {source}. Save it as this project's setup in .dragent/workspace.local.json — new workspaces will offer it for trust, instead of running anything yet.", &[("source", candidate.source_label.as_str())])
                },
                11.5,
                theme.sub_text(),
            ));
        if candidate.editable {
            col = col.with_child(text(
                crate::i18n::translate("workspace.project_context.setup-command-editable", "SETUP COMMAND (EDITABLE)"),
                10.5,
                theme.sub_text(),
            ));
            let editor = crate::shared_input::shared_input(
                theme,
                &self.project_dev_editor,
                crate::shared_input::SharedInputOpts {
                    ..Default::default()
                },
            );
            col = col.with_child(
                Container::new(editor)
                    .with_background_color(theme.surface_2())
                    .with_border(Border::all(1.0).with_border_color(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                    .with_padding_left(8.0)
                    .with_padding_right(8.0)
                    .with_padding_top(6.0)
                    .with_padding_bottom(6.0)
                    .finish(),
            );
        } else {
            col = col
                .with_child(text(crate::i18n::translate("workspace.project_context.setup-command", "SETUP COMMAND"), 10.5, theme.sub_text()))
                .with_child(
                    Text::new(
                        candidate.setup.clone(),
                        ui,
                        crate::theme::type_scale::body(),
                    )
                    .with_color(theme.main_text())
                    .finish(),
                );
        }
        // Cleanup command: editable for every candidate (an imported
        // teardown prefills it; blank leaves any existing cleanup be).
        col = col.with_child(text(
            crate::i18n::translate("workspace.project_context.cleanup-command-optional", "CLEANUP COMMAND (OPTIONAL)"),
            10.5,
            theme.sub_text(),
        ));
        let cleanup_editor = crate::shared_input::shared_input(
            theme,
            &self.setup_cleanup_editor,
            crate::shared_input::SharedInputOpts {
                ..Default::default()
            },
        );
        col = col.with_child(
            Container::new(cleanup_editor)
                .with_background_color(theme.surface_2())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .with_padding_left(8.0)
                .with_padding_right(8.0)
                .with_padding_top(6.0)
                .with_padding_bottom(6.0)
                .finish(),
        );
        col = col.with_child(text(
            crate::i18n::translate("workspace.project_context.runs-when-deleted", "Runs when this workspace is deleted."),
            11.0,
            theme.sub_text(),
        ));
        // When to run: the setup policy saved with the script.
        col = col.with_child(text(crate::i18n::translate("workspace.project_context.when-to-run", "WHEN TO RUN"), 10.5, theme.sub_text()));
        let hover_policy = |key: &str| {
            self.new_tab_picker_mouse_states
                .borrow_mut()
                .entry(key.to_string())
                .or_default()
                .clone()
        };
        let policy_button =
            |key: &str, label: &str, value: Option<&str>, selected: &Option<String>| {
                crate::machine_ui::button(
                    theme,
                    ui,
                    self.workspace_view_id,
                    hover_policy(key),
                    None,
                    label,
                    if selected.as_deref() == value {
                        crate::machine_ui::Variant::Primary
                    } else {
                        crate::machine_ui::Variant::Secondary
                    },
                    crate::machine_ui::Size::Xs,
                    true,
                    WorkspaceAction::SetSetupReviewPolicy {
                        policy: value.map(str::to_string),
                    },
                )
            };
        let policy_row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(policy_button(
                "setup-policy-ask",
                &crate::i18n::translate("workspace.project_context.ask-every-time", "Ask every time"),
                None,
                policy,
            ))
            .with_child(policy_button(
                "setup-policy-run",
                &crate::i18n::translate("workspace.project_context.run-by-default", "Run by default"),
                Some("run-by-default"),
                policy,
            ))
            .with_child(policy_button(
                "setup-policy-skip",
                &crate::i18n::translate("workspace.project_context.skip-by-default", "Skip by default"),
                Some("skip-by-default"),
                policy,
            ))
            .finish();
        col = col.with_child(policy_row);
        let hover = |key: &str| {
            self.new_tab_picker_mouse_states
                .borrow_mut()
                .entry(key.to_string())
                .or_default()
                .clone()
        };
        let button = |key: &str,
                      label: &str,
                      variant: crate::machine_ui::Variant,
                      action: WorkspaceAction| {
            crate::machine_ui::button(
                theme,
                ui,
                self.workspace_view_id,
                hover(key),
                None,
                label,
                variant,
                crate::machine_ui::Size::Xs,
                true,
                action,
            )
        };
        let buttons = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
            .with_child(button(
                "setup-candidate-later",
                &crate::i18n::translate("workspace.project_context.later", "Later"),
                crate::machine_ui::Variant::Secondary,
                WorkspaceAction::CloseSetupReview,
            ))
            .with_child(button(
                "setup-candidate-dismiss",
                &crate::i18n::translate("workspace.left_panel.dismiss", "Dismiss"),
                crate::machine_ui::Variant::Secondary,
                WorkspaceAction::DismissSetupCard {
                    root: root.to_path_buf(),
                },
            ))
            .with_child(button(
                "setup-candidate-save",
                &crate::i18n::translate("workspace.project_context.save-setup", "Save setup"),
                crate::machine_ui::Variant::Primary,
                WorkspaceAction::SaveDetectedSetup,
            ))
            .finish();
        col = col.with_child(Container::new(buttons).with_margin_top(4.0).finish());
        ConstrainedBox::new(
            Container::new(col.finish())
                .with_background_color(theme.surface_1())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
                .with_padding_left(16.0)
                .with_padding_right(16.0)
                .with_padding_top(16.0)
                .with_padding_bottom(16.0)
                .finish(),
        )
        .with_width(460.0)
        .finish()
    }

    pub(crate) fn render_project_import_dialog(
        &self,
        theme: &Theme,
        ui: FamilyId,
    ) -> Box<dyn Element> {
        let (_, worktrees) = self
            .importable_project_worktrees
            .as_ref()
            .expect("import dialog state");
        let mut body = if worktrees.is_empty() {
            crate::i18n::translate("workspace.project_context.no-untracked-worktrees", "No untracked worktrees found.")
        } else {
            crate::i18n::translate_fmt("workspace.project_context.import-worktrees-as-workspaces", "Import {count} worktree(s) as workspaces:\n", &[("count", &worktrees.len().to_string())])
        };
        for (path, branch) in worktrees.iter().take(8) {
            body.push_str(&format!("\n{branch} · {}", path.display()));
        }
        if worktrees.len() > 8 {
            body.push('\n');
            body.push_str(&crate::i18n::translate_fmt("workspace.project_context.and-more", "…and {count} more", &[("count", &(worktrees.len() - 8).to_string())]));
        }

        self.project_dialog(
            theme,
            ui,
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.import-untracked-worktrees", "Import untracked worktrees")),
            &body,
            None,
            WorkspaceAction::CancelImportProjectWorktrees,
            true,
            (!worktrees.is_empty()).then(|| {
                (
                    crate::i18n::translate("workspace.project_context.import-worktrees", "Import worktrees"),
                    WorkspaceAction::ConfirmImportProjectWorktrees,
                    false,
                    true,
                )
            }),
        )
    }

    pub(crate) fn render_project_removal_dialog(
        &self,
        theme: &Theme,
        ui: FamilyId,
    ) -> Box<dyn Element> {
        let (root, delete) = self
            .pending_project_removal
            .as_ref()
            .expect("removal dialog state");
        let group = self.pending_project_group_removal.as_deref();
        let count = self
            .workspaces
            .iter()
            .filter(|workspace| belongs_to_project(&workspace.root, root))
            .filter(|workspace| {
                group.is_none_or(|name| {
                    self.workspace_trust.workspace_group(&workspace.root) == Some(name)
                })
            })
            .count();
        let project_name = root
            .file_name()
            .and_then(|name| name.to_str())
            .map(|n| n.to_string()).unwrap_or_else(|| crate::i18n::translate("workspace.project_context.this-project", "this project"));
        let body = if let Some(group) = group {
            if count == 1 {
                crate::i18n::translate_fmt("workspace.project_context.delete-group-body-one", "Delete {group} and all {count} workspace inside it. Running terminals and agents will be stopped.", &[("group", group), ("count", &count.to_string())])
            } else {
                crate::i18n::translate_fmt("workspace.project_context.delete-group-body-other", "Delete {group} and all {count} workspaces inside it. Running terminals and agents will be stopped.", &[("group", group), ("count", &count.to_string())])
            }
        } else if *delete {
            if count == 1 {
                crate::i18n::translate_fmt("workspace.project_context.remove-project-body-one", "Remove {project} and close {count} workspace in Dragent. Running terminals and agents will be stopped.", &[("project", project_name.as_str()), ("count", &count.to_string())])
            } else {
                crate::i18n::translate_fmt("workspace.project_context.remove-project-body-other", "Remove {project} and close {count} workspaces in Dragent. Running terminals and agents will be stopped.", &[("project", project_name.as_str()), ("count", &count.to_string())])
            }
        } else if count == 1 {
            crate::i18n::translate_fmt("workspace.project_context.archive-body-one", "Archive {count} workspace for {project}.", &[("count", &count.to_string()), ("project", project_name.as_str())])
        } else {
            crate::i18n::translate_fmt("workspace.project_context.archive-body-other", "Archive {count} workspaces for {project}.", &[("count", &count.to_string()), ("project", project_name.as_str())])
        };
        let red = theme.ui_red();
        let warning = Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(8.0)
                .with_child(Text::new(crate::i18n::translate("workspace.project_context.linked-worktrees-deleted", "Linked worktrees may be deleted").to_string(), ui, crate::theme::type_scale::body())
                    .with_color(red)
                    .with_style(Properties::default().weight(Weight::Semibold)).finish())
                .with_child(Text::new(crate::i18n::translate("workspace.project_context.linked-worktrees-removed", "Any linked worktrees opened as workspaces will be removed, including their uncommitted changes. This cannot be undone.").to_string(), ui, crate::theme::type_scale::body())
                    .with_color(theme.main_text()).finish())
                .with_child(Text::new(crate::i18n::translate("workspace.project_context.folder-stays-on-disk", "The project folder shown below stays on disk.").to_string(), ui, crate::theme::type_scale::body())
                    .with_color(theme.sub_text()).finish())
                .finish(),
        )
        .with_background_color(ColorU::new(red.r, red.g, red.b, 18))
        .with_border(Border::all(1.0).with_border_color(ColorU::new(red.r, red.g, red.b, 90)))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
        .with_padding_left(14.0).with_padding_right(14.0)
        .with_padding_top(13.0).with_padding_bottom(13.0)
        .finish();
        let mut details = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(12.0)
            .with_child(warning)
            .with_child(
                Text::new(
                    root.display().to_string(),
                    ui,
                    crate::theme::type_scale::small(),
                )
                .with_color(theme.sub_text())
                .soft_wrap(false)
                .with_clip(ClipConfig::ellipsis())
                .finish(),
            );

        self.project_dialog(
            theme,
            ui,
            if group.is_some() {
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.delete-group-title", "Delete group and its workspaces?"))
            } else if *delete {
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.delete-project-title", "Delete Project from Dragent?"))
            } else {
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.archive-all-title", "Archive all workspaces?"))
            },
            &body,
            Some(details.finish()),
            WorkspaceAction::CancelProjectRemoval,
            !self.project_removal_busy,
            Some((
                if self.project_removal_busy {
                    crate::i18n::translate("workspace.project_start.working", "Working…")
                } else if group.is_some() {
                    crate::i18n::translate("workspace.project_context.delete-group", "Delete group")
                } else if *delete {
                    crate::i18n::translate("workspace.project_context.delete-project-button", "Delete Project")
                } else {
                    crate::i18n::translate("workspace.project_context.archive-all", "Archive all")
                },
                WorkspaceAction::ConfirmProjectRemoval,
                true,
                !self.project_removal_busy,
            )),
        )
    }
}
