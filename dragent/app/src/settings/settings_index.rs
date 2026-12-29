use super::action::SettingsAction;
use super::settings_view::SettingsView;
use crate::workspace::{InputEditor, InputMode};
use warpui::ViewContext;

impl SettingsView {
    pub(crate) fn ensure_ignore_editor(&mut self, ctx: &mut ViewContext<Self>) {
        if self.ignore_patterns_editor.is_some() {
            return;
        }
        let ui = self.ui_font;
        let theme = self.theme();
        let initial = dragent_index::walk::global_ignore_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        let editor = ctx.add_typed_action_view(move |inner| {
            InputEditor::new_secure(
                "node_modules/\ndist/\n*.log",
                ui,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::MultiLine {
                    key: "index_ignore_patterns".to_string(),
                    max_height: 160,
                },
                inner.focus_handle(),
                false,
                &initial,
            )
        });
        self.ignore_patterns_editor = Some(editor);
    }

    pub(crate) fn handle_index(&mut self, action: &SettingsAction, ctx: &mut ViewContext<Self>) {
        match action {
            SettingsAction::ToggleIndexList => {
                self.index_list_expanded = !self.index_list_expanded;
                self.index_list_page = 0;
                ctx.notify();
            }
            SettingsAction::IndexListPage(page) => {
                self.index_list_page = *page;
                ctx.notify();
            }
            SettingsAction::ToggleIndexingEnabled => {
                let on = !self.app_settings.index.enabled;
                self.app_settings.index.enabled = on;
                self.app_settings.save();
                let manager = dragent_index::get_manager();
                manager.set_enabled(on);
                self.index_status_message = Some(if on {
                    crate::i18n::translate(
                        "settings.index.indexing-enabled-rebuilding-watchers",
                        "Indexing enabled — rebuilding watchers…",
                    )
                } else {
                    crate::i18n::translate(
                        "settings.index.indexing-disabled-existing-indexes-are-kept-on-d",
                        "Indexing disabled. Existing indexes are kept on disk.",
                    )
                });
                if on {
                    self.arm_index_poll(ctx);
                }
            }
            SettingsAction::ToggleAutoIndex => {
                let on = !self.app_settings.index.auto_index;
                self.app_settings.index.auto_index = on;
                self.app_settings.save();
                dragent_index::get_manager().set_auto_index(on);
            }
            SettingsAction::ToggleRespectGitignore => {
                let respect = !self.app_settings.index.respect_gitignore;
                self.app_settings.index.respect_gitignore = respect;
                self.app_settings.save();
                let manager = dragent_index::get_manager();
                manager.set_respect_gitignore(respect);
                manager.reindex_all();
                self.index_status_message = Some(crate::i18n::translate(
                    "settings.index.re-indexing-with-the-new-ignore-rules",
                    "Re-indexing with the new ignore rules…",
                ));
            }
            SettingsAction::SelectEmbeddingsBackend(backend) => {
                // Cloud has no backend yet — the UI marks it disabled, and this
                // guard keeps a stray action from persisting an unusable state.
                if *backend == super::app_settings::EmbeddingsBackend::Local {
                    self.app_settings.index.embeddings = *backend;
                    self.app_settings.save();
                }
                self.open_picker = None;
            }
            SettingsAction::ReindexRepo(root) => {
                dragent_index::get_manager().reindex(root);
                self.index_status_message = Some(crate::i18n::translate_fmt(
                    "settings.index.reindexing-repo",
                    "Re-indexing {value}…",
                    &[(
                        "value",
                        &root
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("repo")
                            .to_string(),
                    )],
                ));
                self.arm_index_poll(ctx);
            }
            SettingsAction::DeleteIndex(root) => {
                dragent_index::get_manager().remove_index(root);
                self.index_status_message = Some(crate::i18n::translate_fmt(
                    "settings.index.deleted-index",
                    "Deleted the index for {value}. Re-open the folder in a terminal to rebuild it.",
                    &[(
                        "value",
                        &root
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("repo")
                            .to_string(),
                    )],
                ));
                self.index_list_page = 0;
                ctx.notify();
            }
            SettingsAction::SaveIgnorePatterns => {
                let text = self
                    .ignore_patterns_editor
                    .as_ref()
                    .map(|e| e.read(ctx, |ed, _| ed.get_text().to_string()))
                    .unwrap_or_default();
                match dragent_index::walk::global_ignore_path() {
                    Some(path) => {
                        let write = path
                            .parent()
                            .map(|p| std::fs::create_dir_all(p))
                            .unwrap_or(Ok(()))
                            .and_then(|_| std::fs::write(&path, text.as_bytes()));
                        match write {
                            Ok(()) => {
                                dragent_index::get_manager().reindex_all();
                                self.index_status_message = Some(crate::i18n::translate(
                                    "settings.index.ignore-patterns-saved-re-indexing",
                                    "Ignore patterns saved — re-indexing…",
                                ));
                            }
                            Err(e) => {
                                self.index_status_message = Some(crate::i18n::translate_fmt(
                                    "settings.index.could-not-save-ignore-patterns-e",
                                    "Could not save ignore patterns: {e}",
                                    &[("e", &e.to_string())],
                                ));
                            }
                        }
                    }
                    None => {
                        self.index_status_message = Some(crate::i18n::translate(
                            "settings.index.could-not-locate-the-config-directory",
                            "Could not locate the config directory.",
                        ));
                    }
                }
            }
            _ => {}
        }
    }
}
