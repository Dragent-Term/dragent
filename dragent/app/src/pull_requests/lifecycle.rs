use super::*;

impl PullRequestsView {
    /// Select the review at `url` when the list next loads. Call before
    /// [`Self::show`], which loads it.
    pub fn select_url(&mut self, url: String) {
        // A project filter would hide a review that belongs to another one.
        self.project = None;
        self.created_url = Some(url);
    }
    pub fn show(&mut self, theme: Theme, targets: Vec<Target>, ctx: &mut ViewContext<Self>) {
        let scope = dragent_paths::organisation_id();
        if self.scope != scope {
            self.clear(ctx);
            self.scope = scope;
            self.load_local(ctx);
        }
        self.set_theme(theme, ctx);
        let project_root = self
            .project
            .and_then(|i| self.targets.get(i))
            .map(|t| t.root.clone());
        self.targets = targets;
        self.project =
            project_root.and_then(|root| self.targets.iter().position(|t| t.root == root));
        self.visible = true;
        self.refresh(ctx);
    }
    pub(super) fn clear(&mut self, ctx: &mut ViewContext<Self>) {
        self.generation += 1;
        self.detail_generation += 1;
        self.items.clear();
        self.last_list_query = None;
        self.detail_cache.clear();
        self.loading = false;
        self.detail_loading = false;
        self.detail = None;
        self.selected = None;
        self.targets.clear();
        self.files.clear();
        self.repository = Value::Null;
        self.outdated_comments.clear();
        self.threads.clear();
        self.pending.clear();
        self.review_drafts.clear();
        self.create_draft = None;
        self.description.clear();
        ctx.update_view(&self.description_editor, |e, c| e.set_text("", c));
        self.created_url = None;
        self.viewed.clear();
        self.project = None;
        self.form = None;
        self.picker = None;
        self.confirmation = None;
        self.body.clear();
        self.reply = None;
        self.line = None;
        self.busy = false;
        self.message = None;
        self.errors.clear();
        for e in [
            &self.composer,
            &self.title_editor,
            &self.search,
            &self.base_search,
            &self.file_filter,
        ] {
            ctx.update_view(e, |e, c| e.set_text("", c));
        }
        self.file_query.clear();
        self.query.clear();
        self.server_query.clear();
        self.sync_placeholders(ctx);
    }
    pub(super) fn select_item(&mut self, key: Option<String>, ctx: &mut ViewContext<Self>) {
        self.remember_draft();
        self.selected = key;
        self.list_only = false;
        self.detail_generation += 1;
        self.detail = self
            .items
            .iter()
            .find(|p| Some(p.key()) == self.selected)
            .cloned();
        self.detail_loading = self.selected.is_some();
        self.files.clear();
        self.clear_file_filter(ctx);
        self.threads.clear();
        self.repository = Value::Null;
        if let Some((_, cached)) = self
            .selected
            .as_ref()
            .and_then(|key| self.detail_cache.get(key))
        {
            if self
                .detail
                .as_ref()
                .is_some_and(|current| data::same_review_version(&cached.item, current))
            {
                self.detail = Some(cached.item.clone());
                self.files = cached.files.clone();
                self.threads = cached.threads.clone();
                self.repository = cached.repository.clone();
            }
        }
        self.commit = None;
        self.commit_files = None;
        self.pending.clear();
        self.pending_head.clear();
        self.outdated_comments.clear();
        self.line = None;
        self.reply = None;
        self.review = ReviewKind::Comment;
        self.body.clear();
        if let Some(key) = self.selected.clone() {
            self.restore_draft(&key);
        }
        ctx.update_view(&self.composer, |e, c| e.set_text(&self.body, c));
    }
    pub fn reset(&mut self, ctx: &mut ViewContext<Self>) {
        self.visible = false;
        self.clear(ctx);
        self.scope.clear();
        ctx.notify();
    }
    pub fn hide(&mut self, ctx: &mut ViewContext<Self>) {
        // An open form stays as it is for when the person comes back.
        self.flush_local(ctx);
        self.visible = false;
        self.generation += 1;
        self.detail_generation += 1;
        self.loading = false;
        self.detail_loading = false;
        self.confirmation = None;
        self.sync_placeholders(ctx);
    }
    pub fn set_theme(&mut self, theme: Theme, ctx: &mut ViewContext<Self>) {
        self.theme = theme;
        for e in [
            &self.search,
            &self.composer,
            &self.title_editor,
            &self.base_search,
            &self.file_filter,
        ] {
            ctx.update_view(e, |e, c| e.set_theme(theme, c));
        }
    }
    /// True when there was a filter to clear.
    pub(super) fn clear_file_filter(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        if self.file_query.is_empty() {
            return false;
        }
        self.file_query.clear();
        ctx.update_view(&self.file_filter, |editor, c| editor.set_text("", c));
        true
    }
    pub(crate) fn mouse(&self, key: &str) -> MouseStateHandle {
        self.mouse
            .borrow_mut()
            .entry(key.into())
            .or_default()
            .clone()
    }
    pub(super) fn valid(&self) -> bool {
        self.visible && self.scope == dragent_paths::organisation_id()
    }
    pub(super) fn refresh(&mut self, ctx: &mut ViewContext<Self>) {
        if self.preview || !self.valid() || self.busy {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        self.loading = true;
        let targets = if let Some(i) = self.project {
            self.targets.get(i).cloned().into_iter().collect()
        } else {
            self.targets.clone()
        };
        let state = self.state.clone();
        let limit = self.limit;
        let mut search = self.server_query.clone();
        match self.filter {
            Filter::Mine => search.push_str(" author:@me"),
            Filter::ReviewRequested => search.push_str(" review-requested:@me"),
            _ => {}
        }
        let request_query = (state.clone(), search.clone());
        let requested = targets.clone();
        ctx.spawn_stream_local(
            data::inbox_stream(targets, state, search, limit),
            move |v, update, ctx| {
                if !v.valid() || v.generation != generation {
                    return;
                }
                v.loading = !update.complete;
                let previous = if v.last_list_query.as_ref() == Some(&request_query) {
                    v.items.as_slice()
                } else {
                    &[]
                };
                let (items, errors) = data::reconcile_inbox(previous, update.snapshot, &requested);
                v.items = items;
                v.errors = errors;
                v.last_list_query = Some(request_query.clone());
                let selected_before = v.selected.clone();
                if let Some(url) = v.created_url.clone() {
                    if let Some(key) = v
                        .items
                        .iter()
                        .find(|p| text(&p.data, "url") == url)
                        .map(Item::key)
                    {
                        v.created_url = None;
                        v.select_item(Some(key), ctx);
                    }
                }
                let missing = v
                    .selected
                    .as_ref()
                    .is_none_or(|key| !v.visible_items().iter().any(|p| p.key() == *key));
                if missing && (v.selected.is_none() || update.complete) {
                    let next = v.visible_items().first().map(|p| p.key());
                    v.select_item(next, ctx);
                }
                let head_changed = v.detail.as_ref().is_some_and(|detail| {
                    v.items
                        .iter()
                        .find(|p| Some(p.key()) == v.selected)
                        .is_some_and(|item| !data::same_review_version(detail, item))
                });
                if selected_before != v.selected
                    || (update.complete && (!v.detail_loading || head_changed))
                {
                    v.load_detail(ctx);
                }
                if update.complete {
                    v.schedule(ctx);
                }
                ctx.notify();
            },
            |_, _| {},
        );
        ctx.notify();
    }
    pub(super) fn schedule(&mut self, ctx: &mut ViewContext<Self>) {
        if self.poll_scheduled || self.preview {
            return;
        }
        self.poll_scheduled = true;
        ctx.spawn(
            async { warpui::r#async::Timer::after(Duration::from_secs(45)).await },
            |v, _, ctx| {
                v.poll_scheduled = false;
                if v.valid() {
                    if v.busy || v.loading {
                        v.schedule(ctx);
                    } else {
                        v.refresh(ctx);
                    }
                }
            },
        );
    }
    pub(super) fn load_detail(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(item) = self
            .items
            .iter()
            .find(|p| Some(p.key()) == self.selected)
            .cloned()
        else {
            self.detail = None;
            return;
        };
        if self.preview {
            self.detail = Some(item);
            return;
        }
        if self
            .detail_cache
            .get(&item.key())
            .is_some_and(|(fetched, cached)| {
                fetched.elapsed() < Duration::from_secs(30)
                    && data::same_review_version(&cached.item, &item)
                    && text(&cached.item.data, "updatedAt") == text(&item.data, "updatedAt")
            })
        {
            self.detail_loading = false;
            return;
        }
        self.detail_generation += 1;
        let generation = self.detail_generation;
        self.detail_loading = true;
        ctx.spawn_stream_local(data::detail_stream(item),move|v,result,ctx|{
            if !v.valid()||generation!=v.detail_generation{return}
            match result {
                Ok(mut loaded)=>{
                    v.detail_loading=!loaded.complete;
                    if loaded.complete {
                        v.errors.extend(loaded.warnings.clone());
                        if v.detail_cache.len()>=20 {
                            if let Some(key)=v.detail_cache.iter().min_by_key(|(_, (at,_))|*at).map(|(key,_)|key.clone()) {v.detail_cache.remove(&key);}
                        }
                    }
                    let head=text(&loaded.item.data,"headRefOid");
                    if !v.pending_head.is_empty()&&v.pending_head!=head {
                        v.outdated_comments.append(&mut v.pending);
                        v.line=None;
                        v.message=Some(crate::i18n::translate("reviews.message.new_commits", "New commits arrived. Earlier draft comments are preserved below; recheck their lines against the latest diff.").into());
                    }
                    let same_head=v.detail.as_ref().is_some_and(|p|p.key()==loaded.item.key() && text(&p.data,"headRefOid")==head);
                    v.pending_head=head.into();
                    if same_head {
                        if let Some(previous)=&v.detail {
                            for section in ["comments","reviews","commits"] {
                                if !loaded.loaded_sections.contains(section) {loaded.item.data[section]=previous.data[section].clone();}
                            }
                        }
                    }
                    if same_head {
                        if !loaded.loaded_sections.contains("files") {loaded.files=v.files.clone();}
                        if !loaded.loaded_sections.contains("threads") {loaded.threads=v.threads.clone();}
                        if !loaded.loaded_sections.contains("repository") {loaded.repository=v.repository.clone();}
                    }
                    if loaded.complete {v.detail_cache.insert(loaded.item.key(),(Instant::now(),loaded.clone()));}
                    v.files=loaded.files;v.threads=loaded.threads;v.repository=loaded.repository;
                    v.detail=Some(loaded.item);
                    if !merge_allowed(&v.repository,v.merge_method){if let Some(method)=[MergeMethod::Squash,MergeMethod::Merge,MergeMethod::Rebase].into_iter().find(|m|merge_allowed(&v.repository,*m)){v.merge_method=method;}}
                    if v.selected_file.as_ref().is_none_or(|p|!v.file_values().iter().any(|f|text(f,"filename")==p)){v.selected_file=v.file_values().first().map(|f|text(f,"filename").into());}
                }
                Err(e)=>{v.detail_loading=false;v.errors.push(crate::i18n::translate_fmt("reviews.errors.review_details", "Review details: {error}", &[("error", &e)]));}
            }
            ctx.notify();
        },|_,_|{});
    }
}
