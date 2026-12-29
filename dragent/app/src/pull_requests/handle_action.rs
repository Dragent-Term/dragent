use super::*;

impl TypedActionView for PullRequestsView {
    type Action = Action;
    fn handle_action(&mut self, a: &Action, ctx: &mut ViewContext<Self>) {
        if self.preview
            && matches!(
                a,
                Action::Handoff(_)
                    | Action::OpenWorkspace
                    | Action::Run(_)
                    | Action::Confirm
                    | Action::SubmitForm
                    | Action::SubmitReview
                    | Action::SendComment
                    | Action::SubmitMetadata
                    | Action::Resolve { .. }
                    | Action::RemoveMetadata(..)
            )
        {
            return;
        }
        match a {
            Action::BackToInbox => self.list_only = true,
            Action::ExtendLine => self.extend_line = true,
            Action::ShowDrafts => self.form = Some(Form::ReviewDrafts),
            Action::FocusSearch => ctx.focus(&self.search),
            Action::Escape => {
                if self.check_log.take().is_some() {
                    ctx.notify();
                    return;
                }
                if self.picker.take().is_some() {
                    ctx.focus_self();
                    ctx.notify();
                    return;
                }
                if self.form.is_some() || self.confirmation.is_some() {
                    self.handle_action(&Action::Cancel, ctx);
                } else if self.tab == Tab::Files && self.clear_file_filter(ctx) {
                    ctx.notify();
                    return;
                }
                self.picker = None;
                ctx.focus_self();
            }
            Action::PrimarySubmit => {
                if self.confirmation.is_some()
                    || self.busy
                    || self.form == Some(Form::Connections)
                    || self.picker.is_some()
                {
                    return;
                }
                let action = if matches!(self.form, Some(Form::Metadata(_))) {
                    Action::SubmitMetadata
                } else if self.form == Some(Form::ReviewDrafts) {
                    Action::SubmitReview
                } else if self.form.is_some() {
                    Action::SubmitForm
                } else if self.line.is_some() {
                    Action::AddLine
                } else if self.tab == Tab::Activity && self.pending.is_empty() {
                    Action::SendComment
                } else {
                    Action::SubmitReview
                };
                self.handle_action(&action, ctx);
            }
            Action::ToggleProjects => self.toggle_picker(Picker::Project, ctx),
            Action::TogglePicker(picker) => self.toggle_picker(*picker, ctx),
            Action::ClosePicker => {
                self.picker = None;
                ctx.focus_self();
            }
            Action::ClearPickerSearch => {
                self.base_query.clear();
                ctx.update_view(&self.base_search, |e, c| e.set_text("", c));
            }
            Action::MoreDiff => self.diff_limit = (self.diff_limit + 500).min(5000),
            Action::Refresh => {
                if let Some(key) = &self.selected {
                    self.detail_cache.remove(key);
                }
                self.refresh(ctx);
            }
            Action::LoadMore => {
                self.limit = (self.limit + 30).min(500);
                self.refresh(ctx)
            }
            Action::Select(key) => {
                if self.busy {
                    return;
                }
                let files = self.preview.then(|| self.files.clone());
                self.select_item(Some(key.clone()), ctx);
                self.load_detail(ctx);
                if let Some(files) = files {
                    self.files = files;
                }
            }
            Action::Project(p) => {
                self.project = *p;
                self.picker = None;
                if self.form == Some(Form::Create) {
                    // Reopening for the new project keeps what was written.
                    self.open_form(Form::Create, ctx);
                } else {
                    self.select_item(None, ctx);
                    self.refresh(ctx)
                }
            }
            Action::State(s) => {
                self.picker = None;
                self.state = s.clone();
                self.select_item(None, ctx);
                self.refresh(ctx)
            }
            Action::Filter(f) => {
                self.picker = None;
                self.filter = *f;
                self.select_item(None, ctx);
                self.refresh(ctx)
            }
            Action::Search => {
                self.server_query = self.query.clone();
                self.refresh(ctx)
            }
            Action::Tab(t) => self.tab = *t,
            Action::File(p) => {
                self.selected_file = Some(p.clone());
                self.diff_limit = 500;
                self.image_preview = false;
                self.tab = Tab::Files;
            }
            Action::PreviewImage => self.image_preview = !self.image_preview,
            Action::Split => self.split = !self.split,
            Action::Tree => self.tree = !self.tree,
            Action::ToggleDirectory(path) => {
                if !self.collapsed_dirs.remove(path) {
                    self.collapsed_dirs.insert(path.clone());
                }
            }
            Action::HideViewed => self.hide_viewed = !self.hide_viewed,
            Action::Viewed(p) => {
                let key = format!(
                    "{}:{}:{}",
                    self.selected.as_deref().unwrap_or(""),
                    self.pending_head,
                    p
                );
                if !self.viewed.remove(&key) {
                    self.viewed.insert(key);
                }
            }
            Action::Commit(sha) => {
                self.commit = sha.clone();
                self.commit_files = None;
                self.tab = Tab::Files;
                if self.preview {
                    self.commit_files = sha.as_ref().map(|_| self.files.clone());
                    ctx.notify();
                    return;
                }
                if let (Some(sha), Some(item)) = (sha.clone(), self.detail.clone()) {
                    let selection = self.selected.clone();
                    ctx.spawn(
                        data::background(move || {
                            json(&item.target, Operation::Commit { sha: sha.clone() })
                                .map(|pages| (sha, pages))
                        }),
                        move |v, result, ctx| {
                            if selection != v.selected || !v.valid() {
                                return;
                            }
                            match result {
                                Ok((sha, pages)) if v.commit.as_deref() == Some(&sha) => {
                                    let files = if pages.is_array() {
                                        pages
                                            .as_array()
                                            .into_iter()
                                            .flatten()
                                            .flat_map(|p| array(p, "files").iter().cloned())
                                            .collect::<Vec<_>>()
                                    } else {
                                        array(&pages, "files").to_vec()
                                    };
                                    v.selected_file =
                                        files.first().map(|f| text(f, "filename").into());
                                    v.commit_files = Some(files);
                                }
                                Ok(_) => {}
                                Err(e) => ctx.emit(Event::Error(e)),
                            }
                            ctx.notify();
                        },
                    );
                }
            }
            Action::Link(url) => {
                if url.starts_with("https://") {
                    ctx.emit(Event::OpenUrl(url.clone()))
                }
            }
            Action::Copy(s) => ctx.emit(Event::Copy(s.clone())),
            Action::Connections => self.form = Some(Form::Connections),
            Action::ConnectProvider(provider) => {
                if self.valid() && !self.preview {
                    if let Some(target) = self.connection_target() {
                        ctx.emit(Event::ConnectProvider {
                            root: target.root.clone(),
                            provider: *provider,
                        });
                    }
                }
            }
            Action::InstallProviderTools => {
                if self.valid() && !self.preview {
                    if let Some(target) = self.connection_target() {
                        ctx.emit(Event::InstallProviderTools {
                            root: target.root.clone(),
                        });
                    }
                }
            }
            Action::New => self.open_form(Form::Create, ctx),
            Action::Edit => self.open_form(Form::Edit, ctx),
            Action::Metadata(f) => self.open_form(Form::Metadata(*f), ctx),
            Action::CloseLog => self.check_log = None,
            Action::CopyLog => {
                if let Some(log) = self.check_log.as_ref().filter(|log| !log.raw.is_empty()) {
                    ctx.emit(Event::Copy(log.raw.clone()));
                }
            }
            Action::Cancel => {
                self.check_log = None;
                self.picker = None;
                self.stash_create_draft();
                self.form = None;
                self.confirmation = None;
            }
            Action::Base(b) => {
                self.base = b.clone();
                self.picker = None;
                self.compare_branches(ctx);
            }
            Action::Source(b) => {
                self.form_head = b.clone();
                self.picker = None;
                self.fill_title(&branch_title(b), ctx);
                self.compare_branches(ctx);
            }
            Action::Template(index) => {
                self.picker = None;
                self.apply_template(*index, ctx);
            }
            Action::DescriptionTab(preview) => self.description_preview = *preview,
            Action::Describe => self.describe(ctx),
            Action::UndoDescription => {
                if let Some(previous) = self.body_undo.take() {
                    self.body_auto = None;
                    self.set_description(&previous, ctx);
                }
            }
            Action::ToggleBaseMenu => self.toggle_picker(Picker::Base, ctx),
            Action::ToggleDraft => self.draft = !self.draft,
            Action::SubmitForm => {
                let n = self.detail.as_ref().map(Item::number).unwrap_or(0);
                match self.form {
                    Some(Form::Create) if self.can_create() => self.perform(
                        Operation::Create {
                            title: self.title.clone(),
                            body: self.description.clone(),
                            base: self.base.clone(),
                            draft: self.draft,
                            push: self.source_needs_push(),
                            source: self.form_head.clone(),
                        },
                        ctx,
                    ),
                    Some(Form::Edit) => self.perform(
                        Operation::Edit {
                            number: n,
                            title: self.title.clone(),
                            body: self.description.clone(),
                            base: self.base.clone(),
                        },
                        ctx,
                    ),
                    _ => {}
                }
            }
            Action::SubmitMetadata => {
                if let (Some(Form::Metadata(field)), Some(p)) = (self.form, self.detail.as_ref()) {
                    self.perform(
                        Operation::Metadata {
                            number: p.number(),
                            field,
                            value: self.title.clone(),
                            remove: false,
                        },
                        ctx,
                    )
                }
            }
            Action::RemoveMetadata(field, value) => {
                if let Some(p) = &self.detail {
                    self.perform(
                        Operation::Metadata {
                            number: p.number(),
                            field: *field,
                            value: value.clone(),
                            remove: true,
                        },
                        ctx,
                    )
                }
            }
            Action::Ask(op) => self.confirmation = Some(op.clone()),
            Action::AcknowledgeOverride => {
                if let Some(Operation::OverrideMerge {
                    acknowledgement, ..
                }) = &mut self.confirmation
                {
                    *acknowledgement = if acknowledgement.is_empty() {
                        "BYPASS_BRANCH_REQUIREMENTS".into()
                    } else {
                        String::new()
                    };
                }
            }
            Action::Confirm => {
                if let Some(op) = self.confirmation.take() {
                    self.perform(op, ctx)
                }
            }
            Action::Run(op) => {
                if let Operation::Logs { run: id } = op {
                    if let Some(item) = self.detail.clone() {
                        // Open at once, then fill when the log arrives: it
                        // shows in its own viewer, never in an error popup.
                        let id = *id;
                        self.check_log = Some(check_log::CheckLog::loading(id));
                        let op = op.clone();
                        ctx.spawn(
                            data::background(move || run(&item.target, op)),
                            move |view, r, ctx| {
                                if let Some(log) =
                                    view.check_log.as_mut().filter(|log| log.run == id)
                                {
                                    match r {
                                        Ok(raw) => log.fill(raw),
                                        Err(e) => {
                                            log.loading = false;
                                            log.error = Some(e);
                                        }
                                    }
                                }
                                ctx.notify();
                            },
                        );
                    }
                } else {
                    self.perform(op.clone(), ctx)
                }
            }
            Action::MergeMethod(m) => {
                self.merge_method = *m;
                self.picker = None;
            }
            Action::AutoMerge => self.auto_merge = !self.auto_merge,
            Action::ReviewKind(k) => self.review = *k,
            Action::SubmitReview => {
                if !self.can_submit_review() {
                    return;
                }
                if let Some(p) = &self.detail {
                    self.perform(
                        Operation::Review {
                            number: p.number(),
                            head: self.pending_head.clone(),
                            kind: self.review,
                            body: self.body.clone(),
                            comments: self.pending.clone(),
                        },
                        ctx,
                    )
                }
            }
            Action::SendComment => {
                if self.body.trim().is_empty() {
                    return;
                }
                if let Some(p) = &self.detail {
                    let op = if let Some(c) = self.reply {
                        Operation::Reply {
                            number: p.number(),
                            comment: c,
                            body: self.body.clone(),
                        }
                    } else {
                        Operation::Comment {
                            number: p.number(),
                            body: self.body.clone(),
                        }
                    };
                    self.perform(op, ctx)
                }
            }
            Action::Line { path, line, side } => {
                if self.commit.is_none() {
                    let previous = self
                        .line
                        .as_ref()
                        .filter(|c| self.extend_line && c.path == *path && c.side == *side)
                        .map(|c| c.start_line.unwrap_or(c.line));
                    self.line = Some(LineComment {
                        path: path.clone(),
                        line: previous.map_or(*line, |n| n.max(*line)),
                        side: side.clone(),
                        body: String::new(),
                        start_line: previous.map(|n| n.min(*line)).filter(|n| *n != *line),
                        start_side: previous.filter(|n| *n != *line).map(|_| side.clone()),
                    });
                    self.extend_line = false;
                    if self
                        .detail
                        .as_ref()
                        .is_some_and(|p| text(&p.data, "state") != "OPEN")
                    {
                        self.review = ReviewKind::Comment;
                    }
                    self.tab = Tab::Files;
                    ctx.focus(&self.composer);
                }
            }
            Action::AddLine => {
                if self.body.trim().is_empty() {
                    return;
                }
                if let Some(mut line) = self.line.take() {
                    if !self.body.trim().is_empty() {
                        line.body = self.body.clone();
                        self.pending.push(line);
                        self.body.clear();
                        ctx.update_view(&self.composer, |e, c| e.set_text("", c));
                    }
                }
            }
            Action::RemoveLine(i) => {
                if *i < self.pending.len() {
                    self.pending.remove(*i);
                }
            }
            Action::Reply { comment } => {
                self.reply = Some(*comment);
                self.tab = Tab::Activity;
                ctx.focus(&self.composer);
            }
            Action::CancelReply => {
                self.reply = None;
                self.line = None;
            }
            Action::Resolve { thread, resolved } => self.perform(
                Operation::Resolve {
                    thread: thread.clone(),
                    resolved: *resolved,
                },
                ctx,
            ),
            Action::Handoff(kind) => self.handoff(kind, ctx),
            Action::OpenWorkspace => self.handoff("open", ctx),
            Action::ShowError => ctx.emit(Event::Error(self.errors.join("\n\n"))),
            Action::Close => ctx.emit(Event::Close),
        }
        self.sync_placeholders(ctx);
        self.save_local(ctx);
        ctx.notify();
    }
}
