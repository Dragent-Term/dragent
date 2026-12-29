//! The open document's text following the editor and the disk.

use dragent_document::{DocumentDiff, TextStore};
use warpui::ModelContext;

use super::super::detect;
use super::{ProjectSidebarModel, ReadOnlyDocument, SidebarEvent};

impl ProjectSidebarModel {
    /// Shows a file no open project has: to be read, unless it was already
    /// being changed when its project was closed.
    pub fn set_outside_preview(&mut self, preview: ReadOnlyDocument, ctx: &mut ModelContext<Self>) {
        self.set_preview(preview, ctx);
        let Some(buffer) = self.buffer.as_ref().filter(|buffer| !buffer.is_dirty()) else {
            return;
        };
        self.outside_file = Some(self.workspace_root.join(&buffer.document().relative_path));
        self.document_notice = Some((
            true,
            crate::i18n::translate(
                "workspace.outside-files.read-only",
                "This file is outside your open projects, so it is read-only here.",
            ),
        ));
    }

    /// Whether the open document is there only to be read.
    pub fn is_look_only(&self) -> bool {
        self.git_file_diff.is_none()
            && self.buffer.as_ref().zip(self.outside_file.as_ref()).is_some_and(|(buffer, file)| {
                self.workspace_root.join(&buffer.document().relative_path) == *file
            })
    }

    pub fn replace_document_text(
        &mut self,
        text: impl Into<TextStore>,
        ctx: &mut ModelContext<Self>,
    ) -> bool {
        let changed = {
            let Some(buffer) = self.buffer.as_mut() else {
                return false;
            };
            if buffer.replace_text(text) {
                Some((
                    buffer.document().relative_path.clone(),
                    buffer.is_dirty(),
                    buffer.revision(),
                ))
            } else {
                None
            }
        };
        let Some((path, dirty, revision)) = changed else {
            return false;
        };
        self.document_diff = if dirty {
            DocumentDiff::pending()
        } else {
            DocumentDiff::default()
        };
        if !dirty {
            let key = self.draft_key(&path);
            self.document_drafts.remove(&key);
        }
        self.document_notice = None;
        log::debug!(
            "[editor-model] changed path={} revision={} dirty={} bytes={}",
            path.display(),
            revision,
            dirty,
            self.buffer.as_ref().map_or(0, |buffer| buffer.text().len())
        );
        self.schedule_document_diff(ctx);
        ctx.emit(SidebarEvent::Changed);
        true
    }

    /// Refresh the active editor after an external refactor changed its file
    /// on disk. Dirty buffers are intentionally never replaced here.
    pub fn reload_clean_document(
        &mut self,
        root: &std::path::Path,
        preview: &ReadOnlyDocument,
        ctx: &mut ModelContext<Self>,
    ) -> bool {
        // The same path in another repository is another file.
        if self.workspace_root != root
            && detect::normalize_path(&self.workspace_root) != detect::normalize_path(root)
        {
            return false;
        }
        if preview.error.is_some() || preview.visual_path.is_some() {
            return false;
        }
        let Some(buffer) = self.buffer.as_mut().filter(|buffer| {
            buffer.document().relative_path == preview.relative_path && !buffer.is_dirty()
        }) else {
            return false;
        };
        if !buffer.reload_saved_text(preview.text.clone()) {
            return false;
        }
        self.document_diff_task = None;
        self.document_diff = DocumentDiff::default();
        self.document_notice = None;
        self.active_base_fingerprint = preview.fingerprint;
        if let Some(active_preview) = self
            .preview
            .as_mut()
            .filter(|active| active.relative_path == preview.relative_path)
        {
            active_preview.text = preview.text.clone();
            active_preview.fingerprint = preview.fingerprint;
        }
        let key = self.draft_key(&preview.relative_path);
        self.document_drafts.remove(&key);
        ctx.emit(SidebarEvent::Changed);
        true
    }

    fn schedule_document_diff(&mut self, ctx: &mut ModelContext<Self>) {
        if self.document_diff_task.is_some() {
            return;
        }
        let Some(buffer) = self
            .buffer
            .as_ref()
            .filter(|buffer| buffer.is_dirty() && !buffer.capabilities().large_file)
        else {
            return;
        };
        let path = buffer.document().relative_path.clone();
        let revision = buffer.revision();
        let document_base = buffer.base_text().clone();
        let git_base = self
            .git_file_diff
            .as_ref()
            .filter(|diff| {
                diff.target == crate::git_status::diff_head::GitDiffTarget::Unstaged
                    && diff.relative_path == path
            })
            .map(|diff| std::sync::Arc::<str>::from(diff.old_text.as_str()));
        let current = buffer.text().clone();
        self.document_diff_task = Some(ctx.spawn(
            async move {
                let document_diff = DocumentDiff::between(&document_base, &current);
                let git_diff = git_base.map(|base| DocumentDiff::between(&base, &current));
                let git_diff = git_diff.map(|diff| (diff, current.to_string()));
                (path, revision, document_diff, git_diff)
            },
            |model, (path, revision, document_diff, git_projection_diff), ctx| {
                model.document_diff_task = None;
                let current_matches = model.buffer.as_ref().is_some_and(|buffer| {
                    buffer.document().relative_path == path && buffer.revision() == revision
                });
                if current_matches {
                    model.document_diff = document_diff;
                    if let (Some(buffer), Some(file_diff)) =
                        (model.buffer.as_ref(), model.git_file_diff.as_mut())
                    {
                        if file_diff.target == crate::git_status::diff_head::GitDiffTarget::Unstaged
                            && file_diff.relative_path == path
                        {
                            if let Some((updated, new_text)) = git_projection_diff {
                                file_diff.new_text = new_text;
                                file_diff.diff = updated;
                            }
                        }
                    }
                    ctx.emit(SidebarEvent::DocumentPresentationChanged);
                } else {
                    // Coalesce edits made during the diff into one calculation
                    // over the newest immutable snapshot.
                    model.schedule_document_diff(ctx);
                }
            },
        ));
    }
}
