use super::*;

impl PullRequestsView {
    pub(super) fn perform(&mut self, operation: Operation, ctx: &mut ViewContext<Self>) {
        if self.busy || !self.valid() || self.preview {
            return;
        }
        let target = if matches!(operation, Operation::Create { .. }) {
            self.project
                .and_then(|i| self.targets.get(i))
                .or_else(|| self.targets.first())
                .cloned()
        } else {
            self.detail.as_ref().map(|p| p.target.clone())
        };
        let Some(target) = target else { return };
        self.busy = true;
        let scope = self.scope.clone();
        let sent_body = self.body.clone();
        let sent_reply = self.reply;
        let creating = matches!(operation, Operation::Create { .. });
        let clears_review = matches!(
            operation,
            Operation::Review { .. } | Operation::Comment { .. } | Operation::Reply { .. }
        );
        ctx.spawn(
            data::background(move || run(&target, operation)),
            move |v, result, ctx| {
                if v.scope != scope || v.scope != dragent_paths::organisation_id() {
                    return;
                }
                v.busy = false;
                match result {
                    Ok(output) => {
                        if creating {
                            v.created_url = output
                                .lines()
                                .find(|line| line.trim().starts_with("https://"))
                                .map(|line| line.trim().to_string());
                            v.create_draft = None;
                        }
                        v.form = None;
                        v.confirmation = None;
                        v.sync_placeholders(ctx);
                        if clears_review {
                            if v.reply == sent_reply {
                                v.reply = None;
                            }
                            v.pending.clear();
                            if v.body == sent_body {
                                v.line = None;
                                v.body.clear();
                            }
                            if let Some(key) = &v.selected {
                                v.review_drafts.remove(key);
                            }
                        }
                        ctx.update_view(&v.composer, |e, c| e.set_text(&v.body, c));
                        v.message = Some(
                            if v.detail.as_ref().is_some_and(|p| is_gitlab(&p.data)) {
                                crate::i18n::translate("reviews.message.updated_gitlab", "Updated on GitLab")
                            } else {
                                crate::i18n::translate("reviews.message.updated_github", "Updated on GitHub")
                            }
                            .into(),
                        );
                        v.save_local(ctx);
                        if let Some(key) = &v.selected {
                            v.detail_cache.remove(key);
                        }
                        if v.valid() {
                            v.refresh(ctx)
                        }
                    }
                    Err(e) => {
                        v.confirmation = None;
                        ctx.emit(Event::Error(e));
                    }
                }
                ctx.notify();
            },
        );
        ctx.notify();
    }
    /// Work out what a pull request from the chosen source into the base
    /// would hold, as GitHub's compare view does, once both are chosen.
    pub(super) fn compare_branches(&mut self, ctx: &mut ViewContext<Self>) {
        self.compare_generation += 1;
        self.comparison = None;
        self.comparing = false;
        if self.form != Some(Form::Create)
            || self.preview
            || self.base.is_empty()
            || self.form_head.is_empty()
            || self.base == self.form_head
        {
            return;
        }
        let Some(target) = self
            .project
            .and_then(|i| self.targets.get(i))
            .or_else(|| self.targets.first())
            .cloned()
        else {
            return;
        };
        let generation = self.compare_generation;
        let operation = Operation::Compare {
            base: self.base.clone(),
            source: self.form_head.clone(),
        };
        self.comparing = true;
        ctx.spawn(
            data::background(move || json(&target, operation)),
            move |v, result, ctx| {
                if v.compare_generation != generation {
                    return;
                }
                v.comparing = false;
                // A machine on an older runtime can't compare: the form
                // just shows no summary.
                v.comparison = result.ok().filter(|c| c["known"] == true);
                let subject = v
                    .comparison
                    .as_ref()
                    .map(|c| text(c, "subject").to_string())
                    .unwrap_or_default();
                if !subject.is_empty() {
                    v.fill_title(&subject, ctx);
                }
                ctx.notify();
            },
        );
    }
    /// The title field serves the open form: say what it wants.
    pub(super) fn sync_placeholders(&mut self, ctx: &mut ViewContext<Self>) {
        let title = match self.form {
            Some(Form::Metadata(MetadataField::Label)) => crate::i18n::translate("reviews.form.label_name", "Label name"),
            Some(Form::Metadata(_)) => crate::i18n::translate("reviews.form.username", "Username"),
            _ => crate::i18n::translate("reviews.form.title_placeholder", "A short summary of the change"),
        };
        ctx.update_view(&self.title_editor, |e, c| e.set_placeholder(&title, c));
    }
    pub(super) fn set_description(&mut self, text: &str, ctx: &mut ViewContext<Self>) {
        self.description = text.to_string();
        ctx.update_view(&self.description_editor, |e, c| e.set_text(text, c));
    }
    /// Keep an unsent new pull request for the next time its dialog opens.
    pub(super) fn stash_create_draft(&mut self) {
        if self.form == Some(Form::Create)
            && !(self.title.trim().is_empty() && self.description.trim().is_empty())
        {
            self.create_draft = Some((self.title.clone(), self.description.clone()));
        }
    }
    /// Replace the description with Dragent's own text, keeping what it
    /// replaces for Undo unless that was empty or Dragent's own too.
    pub(super) fn replace_description(&mut self, text: &str, ctx: &mut ViewContext<Self>) {
        let ours = self.body_auto.as_deref() == Some(self.description.as_str());
        if !self.description.trim().is_empty() && !ours {
            self.body_undo = Some(self.description.clone());
        }
        self.body_auto = Some(text.to_string());
        self.description_preview = false;
        self.set_description(text, ctx);
    }
    /// Undo is offered while the description is still what Dragent put in.
    pub(crate) fn can_undo_description(&self) -> bool {
        self.body_undo.is_some() && self.body_auto.as_deref() == Some(self.description.as_str())
    }
    pub(super) fn apply_template(&mut self, index: Option<usize>, ctx: &mut ViewContext<Self>) {
        self.template = index.filter(|i| *i < self.templates.len());
        let body = self
            .template
            .map(|i| self.templates[i].body.clone())
            .unwrap_or_default();
        self.replace_description(&body, ctx);
    }
    /// Write the description from the branch's changes, in the chosen
    /// template, keeping notes the person already wrote.
    pub(super) fn describe(&mut self, ctx: &mut ViewContext<Self>) {
        if self.describing
            || self.preview
            || self.form_head.is_empty()
            || self.base.is_empty()
            || self.form_head == self.base
        {
            return;
        }
        let Some(target) = self
            .project
            .and_then(|i| self.targets.get(i))
            .or_else(|| self.targets.first())
            .cloned()
        else {
            return;
        };
        let template = self
            .template
            .and_then(|i| self.templates.get(i))
            .map(|t| t.body.clone());
        // Text that is only the template or Dragent's own adds nothing.
        let untouched = self.body_auto.as_deref() == Some(self.description.as_str())
            || self
                .templates
                .iter()
                .any(|t| t.body.trim() == self.description.trim());
        let notes = if untouched {
            String::new()
        } else {
            self.description.clone()
        };
        let title = self.title.clone();
        let operation = Operation::Changes {
            base: self.base.clone(),
            source: self.form_head.clone(),
        };
        self.describe_generation += 1;
        let generation = self.describe_generation;
        self.describing = true;
        self.describe_error = None;
        ctx.spawn(
            data::background(move || {
                let folder = target.root.clone();
                let changes = json(&target, operation)?;
                let prompt = describe::prompt(template.as_deref(), &title, &notes, &changes);
                describe::generate(&prompt, &folder)
            }),
            move |v, result, ctx| {
                if v.describe_generation != generation {
                    return;
                }
                v.describing = false;
                match result {
                    Ok(text) => v.replace_description(&text, ctx),
                    Err(error) => v.describe_error = Some(error),
                }
                ctx.notify();
            },
        );
    }
    /// Put `title` in the title field unless the person wrote their own.
    pub(super) fn fill_title(&mut self, title: &str, ctx: &mut ViewContext<Self>) {
        let untouched =
            self.title.trim().is_empty() || self.title_auto.as_deref() == Some(self.title.as_str());
        if !untouched || title.is_empty() {
            return;
        }
        self.title_auto = Some(title.to_string());
        self.title = title.to_string();
        ctx.update_view(&self.title_editor, |e, c| e.set_text(title, c));
    }
    /// The source is only in the checkout, or has commits the remote
    /// lacks: creating pushes it first.
    pub(crate) fn source_needs_push(&self) -> bool {
        self.local_branches.iter().any(|b| b.name == self.form_head)
            && (!self.source_on_remote() || self.source_unpushed() > 0)
    }
    /// The remote has the source branch.
    pub(crate) fn source_on_remote(&self) -> bool {
        self.branches.contains(&self.form_head)
            || self
                .comparison
                .as_ref()
                .is_some_and(|c| c["pushed"] == true)
    }
    /// Commits on the local source branch that its remote copy lacks.
    pub(crate) fn source_unpushed(&self) -> u64 {
        let local = self
            .local_branches
            .iter()
            .find(|b| b.name == self.form_head)
            .map_or(0, |b| b.unpushed);
        self.comparison
            .as_ref()
            .map_or(local, |c| number(c, "unpushed").max(local))
    }
    /// Both branches chosen and different, a title, and (when the
    /// comparison is in) something to merge: GitHub refuses empty ones.
    pub(crate) fn can_create(&self) -> bool {
        !self.title.trim().is_empty()
            && !self.base.is_empty()
            && !self.form_head.is_empty()
            && self.form_head != self.base
            && !self
                .comparison
                .as_ref()
                .is_some_and(|c| number(c, "ahead") == 0)
    }
}
