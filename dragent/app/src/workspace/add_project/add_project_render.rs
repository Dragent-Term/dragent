use super::*;

impl WorkspaceView {
    // ── Rendering ──────────────────────────────────────────────────────────

    pub(crate) fn render_add_project(
        &self,
        theme: &Theme,
        app: &warpui::AppContext,
    ) -> Option<Box<dyn Element>> {
        let dialog = self.add_project.as_ref()?;
        let store = MachinesStore::handle(app);
        let store = store.as_ref(app);
        if let Some(browser) = &dialog.browser {
            return Some(self.render_directory_browser(theme, dialog, browser, store));
        }
        let ui = self.ui_font;
        let id = self.workspace_view_id;
        let busy = dialog.busy.or(self.clone_busy.then_some("Cloning…"));
        let error = dialog.error.clone().or_else(|| {
            (dialog.machine.is_none() && dialog.mode == AddProjectMode::Clone)
                .then(|| self.clone_url_error.clone())
                .flatten()
        });
        let remote = dialog.machine.is_some();

        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(20.0)
            .with_child(mui::field(
                ui,
                theme,
                "Location",
                self.location_selector(theme, dialog, store),
                None,
            ));

        if let Some(machine) = dialog.machine.as_ref() {
            if let Some(strip) = self.machine_strip(theme, store, machine) {
                body = body.with_child(strip);
            }
        }

        let segment = |mode: AddProjectMode, icon: AppIcon, label: &str| Segment {
            hover: self.mouse(&format!("add_project:mode:{mode:?}")),
            icon: Some(icon),
            label: label.into(),
            selected: dialog.mode == mode,
            action: act(AddProjectAction::Mode(mode)),
        };
        body = body.with_child(mui::field(
            ui,
            theme,
            "Start from",
            mui::segmented(
                theme,
                ui,
                id,
                vec![
                    segment(AddProjectMode::Pick, AppIcon::FolderOpen, "Existing folder"),
                    segment(AddProjectMode::Create, AppIcon::Plus, "New repository"),
                    segment(AddProjectMode::Clone, AppIcon::Download, "Clone"),
                ],
                true,
            ),
            None,
        ));

        let input = |editor: &ViewHandle<InputEditor>| {
            shared_input(
                theme,
                editor,
                SharedInputOpts {
                    height: Some(mui::CONTROL_HEIGHT),
                    radius: mui::RADIUS_CONTROL,
                    pad_left: 11.0,
                    ..Default::default()
                },
            )
        };
        let where_hint = if remote {
            "On the machine."
        } else {
            "On this Mac."
        };
        match dialog.mode {
            AddProjectMode::Pick => {
                body = body.with_child(mui::field(
                    ui,
                    theme,
                    "Folder",
                    self.directory_field(theme, dialog),
                    None,
                ));
                match &dialog.inspection {
                    Inspection::Checking => {
                        body = body.with_child(mui::notice(theme, ui, Tone::Neutral, "Checking the folder…", None, None))
                    }
                    Inspection::Failed(message) => {
                        body = body.with_child(mui::notice(
                            theme,
                            ui,
                            Tone::Error,
                            "Couldn't open this folder",
                            Some(message.clone()),
                            None,
                        ))
                    }
                    Inspection::Ready { git: false, .. } => {
                        body = body.with_child(mui::sunken(
                            theme,
                            mui::settings_row(
                                ui,
                                theme,
                                "Initialize a Git repository",
                                Vec::new(),
                                Some(mui::text(
                                    ui,
                                    "This folder isn't a Git repository yet. Worktrees and Changes need one.",
                                    12.0,
                                    theme.sub_text(),
                                )),
                                Some(mui::switch(
                                    theme,
                                    id,
                                    self.mouse("add_project:init_git"),
                                    dialog.init_git,
                                    act(AddProjectAction::ToggleInitGit),
                                )),
                            ),
                        ))
                    }
                    _ => {}
                }
            }
            AddProjectMode::Create => {
                body = body
                    .with_child(mui::field(
                        ui,
                        theme,
                        "Repository name",
                        input(&dialog.editors.folder),
                        None,
                    ))
                    .with_child(mui::field(
                        ui,
                        theme,
                        "Create in",
                        self.directory_field(theme, dialog),
                        Some(where_hint),
                    ));
            }
            AddProjectMode::Clone => {
                body = body
                    .with_child(mui::field(
                        ui,
                        theme,
                        "Repository URL",
                        input(&dialog.editors.url),
                        Some("HTTPS or SSH, such as git@github.com:org/repo.git"),
                    ))
                    .with_child(mui::field(
                        ui,
                        theme,
                        "Clone into",
                        self.directory_field(theme, dialog),
                        Some(where_hint),
                    ));
            }
        }
        if remote {
            body = body.with_child(mui::field(
                ui,
                theme,
                "Project name",
                input(&dialog.editors.name),
                Some("Optional."),
            ));
        }
        if let Some(error) = error {
            body = body.with_child(mui::notice(
                theme,
                ui,
                Tone::Error,
                "Couldn't add the project",
                Some(error),
                None,
            ));
        }

        let primary = busy.unwrap_or(match dialog.mode {
            AddProjectMode::Pick => "Add project",
            AddProjectMode::Create => "Create repository",
            AddProjectMode::Clone => "Clone repository",
        });
        let footer = mui::dialog_footer(
            None,
            vec![
                mui::button(
                    theme,
                    ui,
                    id,
                    self.mouse("add_project:cancel"),
                    None,
                    "Cancel",
                    Variant::Secondary,
                    Size::Md,
                    busy.is_none(),
                    act(AddProjectAction::Close),
                ),
                mui::button(
                    theme,
                    ui,
                    id,
                    self.mouse("add_project:submit"),
                    None,
                    primary,
                    Variant::Primary,
                    Size::Md,
                    busy.is_none()
                        && !matches!(
                            dialog.inspection,
                            Inspection::Checking | Inspection::Failed(_)
                        ),
                    act(AddProjectAction::Submit),
                ),
            ],
        );
        let body = EventHandler::new(body.finish())
            .on_keydown(move |ctx, _, keystroke| match keystroke.key.as_str() {
                "enter" => {
                    ctx.dispatch_typed_action_for(id, act(AddProjectAction::Submit));
                    DispatchEventResult::StopPropagation
                }
                "escape" => {
                    ctx.dispatch_typed_action_for(id, act(AddProjectAction::Close));
                    DispatchEventResult::StopPropagation
                }
                _ => DispatchEventResult::PropagateToParent,
            })
            .on_left_mouse_down(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(id, act(AddProjectAction::CloseMenus));
                DispatchEventResult::PropagateToParent
            })
            .finish();
        Some(mui::dialog(
            theme,
            ui,
            id,
            self.mouse("add_project:close"),
            &dialog.scroll,
            mui::dialog_title(
                theme,
                ui,
                AppIcon::FolderPlus,
                "Add project",
                Some("Open a folder, start a repository, or clone one."),
            ),
            body,
            Some(footer),
            DIALOG_WIDTH,
            busy.is_none().then(|| act(AddProjectAction::Close)),
        ))
    }

    /// Where the project lives: this computer or one saved machine, as a select.
    pub(super) fn location_selector(
        &self,
        theme: &Theme,
        dialog: &AddProjectDialog,
        store: &MachinesStore,
    ) -> Box<dyn Element> {
        let ui = self.ui_font;
        let id = self.workspace_view_id;
        let selected = dialog.machine.as_ref().and_then(|m| store.machine(m));
        let theme_c = *theme;
        let (label, detail) = match selected {
            Some(machine) => (machine.name(), endpoint_label(machine)),
            None => (
                crate::workspace::project_prompt::this_computer_label().to_string(),
                "Projects on this computer".to_string(),
            ),
        };
        let status = dialog.machine.as_ref().map(|m| store.status(m));
        let open = dialog.location_menu_open;
        let trigger = Hoverable::new(self.mouse("add_project:location"), move |state| {
            let leading = match status {
                Some(status) => mui::machine_avatar(&theme_c, status, 24.0),
                None => mui::icon_tile(&theme_c, AppIcon::Monitor, 24.0, None),
            };
            let row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(10.0)
                .with_child(leading)
                .with_child(
                    Expanded::new(
                        1.0,
                        Flex::row()
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_spacing(8.0)
                            .with_child(mui::medium(ui, label.clone(), 13.0, theme_c.main_text()))
                            .with_child(
                                Expanded::new(
                                    1.0,
                                    mui::line(ui, detail.clone(), 12.0, theme_c.sub_text()),
                                )
                                .finish(),
                            )
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(render_icon(
                    if open {
                        AppIcon::ChevronUp
                    } else {
                        AppIcon::ChevronDown
                    },
                    theme_c.sub_text(),
                    13.0,
                ))
                .finish();
            Container::new(
                ConstrainedBox::new(Align::new(row).left().finish())
                    .with_height(mui::CONTROL_HEIGHT + 6.0)
                    .finish(),
            )
            .with_background_color(if state.is_hovered() {
                theme_c.surface_2()
            } else {
                theme_c.surface_1()
            })
            .with_border(Border::all(1.0).with_border_color(if open {
                theme_c.accent
            } else {
                theme_c.border()
            }))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(mui::RADIUS_CONTROL)))
            .with_padding_left(7.0)
            .with_padding_right(12.0)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(id, act(AddProjectAction::ToggleLocationMenu))
        })
        .finish();
        let menu = dialog.location_menu_open.then(|| {
            let mut rows = vec![mui::menu_row(
                theme,
                ui,
                id,
                self.mouse("add_project:local"),
                Some(render_icon(AppIcon::Monitor, theme.sub_text(), 15.0)),
                crate::workspace::project_prompt::this_computer_label(),
                Some("Projects on this computer"),
                dialog.machine.is_none(),
                false,
                act(AddProjectAction::SelectLocal),
            )];
            rows.push(mui::menu_separator(theme));
            rows.push(mui::menu_heading(ui, theme, "Remote machines"));
            let mut machines: Vec<_> = store.registry.machines.iter().collect();
            machines.sort_by_key(|m| m.name().to_lowercase());
            if machines.is_empty() {
                rows.push(
                    Container::new(mui::text(ui, "No machines yet.", 12.0, theme.sub_text()))
                        .with_padding_left(10.0)
                        .with_padding_top(4.0)
                        .with_padding_bottom(6.0)
                        .finish(),
                );
            }
            for machine in machines {
                let status = store.status(&machine.id);
                let detail = format!("{}  ·  {}", status_word(status), endpoint_label(machine));
                rows.push(mui::menu_row(
                    theme,
                    ui,
                    id,
                    self.mouse(&format!("add_project:machine:{}", machine.id)),
                    Some(mui::status_icon(theme, status, 14.0)),
                    &machine.name(),
                    Some(&detail),
                    dialog.machine.as_deref() == Some(machine.id.as_str()),
                    false,
                    act(AddProjectAction::SelectMachine(machine.id.clone())),
                ));
            }
            rows.push(mui::menu_separator(theme));
            rows.push(mui::menu_row(
                theme,
                ui,
                id,
                self.mouse("add_project:manage"),
                Some(render_icon(AppIcon::Settings, theme.sub_text(), 15.0)),
                "Add or manage machines…",
                None,
                false,
                false,
                act(AddProjectAction::ManageMachines),
            ));
            mui::menu_panel(theme, rows, DIALOG_WIDTH - 2.0 * mui::DIALOG_PAD)
        });
        mui::with_menu(trigger, menu, false)
    }

    /// The chosen machine's connection state, while it isn't ready.
    pub(super) fn machine_strip(
        &self,
        theme: &Theme,
        store: &MachinesStore,
        machine: &str,
    ) -> Option<Box<dyn Element>> {
        let ui = self.ui_font;
        let status = store.status(machine);
        if status == MachineStatus::Connected {
            return None;
        }
        let name = store.machine(machine).map(|m| m.name()).unwrap_or_default();
        if let Some(key) = store.connection(machine).and_then(|c| c.host_key.as_ref()) {
            return Some(mui::host_key_notice(
                theme,
                ui,
                &name,
                key,
                mui::button(
                    theme,
                    ui,
                    self.workspace_view_id,
                    self.mouse("add_project:trust_key"),
                    None,
                    "Trust and connect",
                    Variant::Primary,
                    Size::Xs,
                    true,
                    act(AddProjectAction::TrustHostKey),
                ),
            ));
        }
        let error = store.connection(machine).and_then(|c| c.error.clone());
        let connect = |label: &str| {
            mui::button(
                theme,
                ui,
                self.workspace_view_id,
                self.mouse("add_project:connect"),
                Some(AppIcon::Plug),
                label,
                Variant::Secondary,
                Size::Xs,
                true,
                act(AddProjectAction::Connect),
            )
        };
        Some(match status {
            MachineStatus::Connecting => mui::notice(
                theme,
                ui,
                Tone::Info,
                &format!("Connecting to {name}…"),
                Some(
                    "The first connection installs Dragent's runtime and can take a minute.".into(),
                ),
                None,
            ),
            MachineStatus::Reconnecting => mui::notice(
                theme,
                ui,
                Tone::Info,
                &format!("Reconnecting to {name}…"),
                Some("This machine dropped its connection; Dragent is retrying on its own.".into()),
                None,
            ),
            MachineStatus::Error => mui::notice(
                theme,
                ui,
                Tone::Error,
                &format!("Couldn't reach {name}"),
                error,
                Some(connect("Try again")),
            ),
            _ => mui::notice(
                theme,
                ui,
                Tone::Neutral,
                &format!("{name} isn't connected"),
                Some("Connect to browse its folders.".into()),
                Some(connect("Connect")),
            ),
        })
    }

    /// A field showing the chosen folder, opening the picker on click.
    pub(super) fn directory_field(
        &self,
        theme: &Theme,
        dialog: &AddProjectDialog,
    ) -> Box<dyn Element> {
        let ui = self.ui_font;
        let id = self.workspace_view_id;
        let theme = *theme;
        let path = dialog.path.clone();
        let remote = dialog.machine.is_some();
        Hoverable::new(self.mouse("add_project:directory"), move |state| {
            let empty = path.is_empty();
            let row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(10.0)
                .with_child(render_icon(AppIcon::Folder, theme.sub_text(), 14.0))
                .with_child(
                    Expanded::new(
                        1.0,
                        mui::line(
                            ui,
                            if empty {
                                if remote {
                                    "Choose a folder on the machine"
                                } else {
                                    "Choose a folder"
                                }
                                .to_string()
                            } else {
                                path.clone()
                            },
                            13.0,
                            if empty {
                                theme.disabled_text()
                            } else {
                                theme.main_text()
                            },
                        ),
                    )
                    .finish(),
                )
                .with_child(
                    Container::new(mui::medium(ui, "Browse", 12.0, theme.main_text()))
                        .with_background_color(if state.is_hovered() {
                            theme.surface_3()
                        } else {
                            theme.surface_2()
                        })
                        .with_border(Border::all(1.0).with_border_color(theme.outline()))
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                        .with_padding_left(10.0)
                        .with_padding_right(10.0)
                        .with_padding_top(4.0)
                        .with_padding_bottom(4.0)
                        .finish(),
                )
                .finish();
            Container::new(
                ConstrainedBox::new(Align::new(row).left().finish())
                    .with_height(mui::CONTROL_HEIGHT)
                    .finish(),
            )
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(if state.is_hovered() {
                theme.border()
            } else {
                theme.outline()
            }))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(mui::RADIUS_CONTROL)))
            .with_padding_left(11.0)
            .with_padding_right(4.0)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(id, act(AddProjectAction::ChooseDirectory))
        })
        .finish()
    }

    /// The remote folder picker: a path field, then a panel with history
    /// buttons, clickable breadcrumbs and search above the folder list.
    pub(super) fn render_directory_browser(
        &self,
        theme: &Theme,
        dialog: &AddProjectDialog,
        browser: &DirectoryBrowser,
        store: &MachinesStore,
    ) -> Box<dyn Element> {
        let ui = self.ui_font;
        let id = self.workspace_view_id;
        let input = |editor: &ViewHandle<InputEditor>,
                     icon: AppIcon,
                     height: f32,
                     trailing: Option<Box<dyn Element>>| {
            shared_input(
                theme,
                editor,
                SharedInputOpts {
                    leading_icon: Some(SharedInputIcon { icon, size: 13.0 }),
                    height: Some(height),
                    radius: 7.0,
                    pad_left: 10.0,
                    pad_right: if trailing.is_some() { 3.0 } else { 10.0 },
                    trailing,
                    ..Default::default()
                },
            )
        };
        let go = EventHandler::new(input(
            &dialog.editors.location,
            AppIcon::Folder,
            mui::CONTROL_HEIGHT,
            Some(mui::button(
                theme,
                ui,
                id,
                self.mouse("browser:go"),
                None,
                "Go",
                Variant::Ghost,
                Size::Xs,
                true,
                browse(BrowserAction::Go),
            )),
        ))
        .on_keydown(move |ctx, _, keystroke| {
            if keystroke.key == "enter" {
                ctx.dispatch_typed_action_for(id, browse(BrowserAction::Go));
                return DispatchEventResult::StopPropagation;
            }
            DispatchEventResult::PropagateToParent
        })
        .finish();

        let toolbar = Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(2.0)
                .with_child(mui::button(
                    theme,
                    ui,
                    id,
                    self.mouse("browser:back"),
                    Some(AppIcon::ChevronLeft),
                    "",
                    Variant::Ghost,
                    Size::Xs,
                    browser.cursor > 0,
                    browse(BrowserAction::Back),
                ))
                .with_child(mui::button(
                    theme,
                    ui,
                    id,
                    self.mouse("browser:forward"),
                    Some(AppIcon::ChevronRight),
                    "",
                    Variant::Ghost,
                    Size::Xs,
                    browser.cursor + 1 < browser.history.len(),
                    browse(BrowserAction::Forward),
                ))
                .with_child(
                    Expanded::new(
                        1.0,
                        Container::new(mui::line(
                            ui,
                            if browser.path == "/" {
                                "/".to_string()
                            } else {
                                basename(&browser.path)
                            },
                            13.5,
                            theme.main_text(),
                        ))
                        .with_padding_left(8.0)
                        .with_padding_right(8.0)
                        .finish(),
                    )
                    .finish(),
                )
                .with_child(
                    ConstrainedBox::new(input(
                        &dialog.editors.search,
                        AppIcon::Search,
                        mui::CONTROL_HEIGHT_SM,
                        None,
                    ))
                    .with_width(160.0)
                    .finish(),
                )
                .finish(),
        )
        .with_padding_left(6.0)
        .with_padding_right(6.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
        .finish();

        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(1.0);
        if browser.creating_folder {
            list = list.with_child(
                Container::new(
                    EventHandler::new(
                        Flex::row()
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_spacing(8.0)
                            .with_child(
                                Expanded::new(
                                    1.0,
                                    input(
                                        &dialog.editors.new_folder,
                                        AppIcon::FolderPlus,
                                        mui::CONTROL_HEIGHT_SM,
                                        None,
                                    ),
                                )
                                .finish(),
                            )
                            .with_child(mui::button(
                                theme,
                                ui,
                                id,
                                self.mouse("browser:create"),
                                None,
                                "Create",
                                Variant::Primary,
                                Size::Xs,
                                true,
                                browse(BrowserAction::CommitFolder),
                            ))
                            .with_child(mui::button(
                                theme,
                                ui,
                                id,
                                self.mouse("browser:create-cancel"),
                                Some(AppIcon::XClose),
                                "",
                                Variant::Ghost,
                                Size::Xs,
                                true,
                                browse(BrowserAction::CancelFolder),
                            ))
                            .finish(),
                    )
                    .on_keydown(move |ctx, _, keystroke| match keystroke.key.as_str() {
                        "enter" => {
                            ctx.dispatch_typed_action_for(id, browse(BrowserAction::CommitFolder));
                            DispatchEventResult::StopPropagation
                        }
                        "escape" => {
                            ctx.dispatch_typed_action_for(id, browse(BrowserAction::CancelFolder));
                            DispatchEventResult::StopPropagation
                        }
                        _ => DispatchEventResult::PropagateToParent,
                    })
                    .finish(),
                )
                .with_padding_left(4.0)
                .with_padding_right(4.0)
                .with_padding_bottom(4.0)
                .finish(),
            );
        }
        let mut folders = 0;
        match &browser.listing {
            Listing::Loading => {
                list = list.with_child(state_row(theme, ui, AppIcon::RefreshCw, "Loading…", false))
            }
            Listing::Failed(message) => {
                list = list.with_child(state_row(theme, ui, AppIcon::CircleX, message, true))
            }
            Listing::Ready(entries) => {
                folders = entries.iter().filter(|e| e.directory).count();
                let visible: Vec<&FileEntry> = entries
                    .iter()
                    .filter(|e| {
                        dialog.search_text.is_empty()
                            || e.path.to_lowercase().contains(&dialog.search_text)
                    })
                    .collect();
                if entries.is_empty() && !browser.creating_folder {
                    list = list.with_child(state_row(
                        theme,
                        ui,
                        AppIcon::Folder,
                        "This folder is empty",
                        false,
                    ));
                } else if visible.is_empty() && !browser.creating_folder {
                    list =
                        list.with_child(state_row(theme, ui, AppIcon::Search, "No matches", false));
                }
                for entry in visible {
                    list = list.with_child(self.browser_row(theme, browser, entry));
                }
            }
        }
        let list = ConstrainedBox::new(
            ClippedScrollable::vertical(
                browser.scroll.clone(),
                Container::new(list.finish())
                    .with_uniform_padding(6.0)
                    .finish(),
                ScrollbarWidth::Auto,
                theme.disabled_text().into(),
                theme.sub_text().into(),
                ColorU::transparent_black().into(),
            )
            .finish(),
        )
        .with_height(300.0)
        .finish();

        let status = match browser.selected.as_deref() {
            Some(selected) => format!("{} selected", basename(selected)),
            None => mui::count(folders, "folder", "folders"),
        };
        // Finder-style path bar: clickable ancestors, and what's selected.
        let status_bar = Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(12.0)
                .with_child(Expanded::new(1.0, self.breadcrumbs(theme, &browser.path)).finish())
                .with_child(mui::text(ui, status, 11.5, theme.sub_text()))
                .finish(),
        )
        .with_border(Border::top(1.0).with_border_color(theme.outline()))
        .with_padding_left(8.0)
        .with_padding_right(12.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .finish();

        let panel = Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(toolbar)
                .with_child(list)
                .with_child(status_bar)
                .finish(),
        )
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .finish();

        let body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(12.0)
            .with_child(go)
            .with_child(panel)
            .finish();
        let confirm_label = match (&browser.selected, dialog.mode) {
            (Some(selected), _) => format!("Choose “{}”", basename(selected)),
            (None, AddProjectMode::Pick) => "Use this folder".to_string(),
            (None, _) => "Choose folder".to_string(),
        };
        let footer = mui::dialog_footer(
            Some(mui::button(
                theme,
                ui,
                id,
                self.mouse("browser:new-folder"),
                Some(AppIcon::FolderPlus),
                "New folder",
                Variant::Secondary,
                Size::Md,
                !browser.creating_folder,
                browse(BrowserAction::NewFolder),
            )),
            vec![
                mui::button(
                    theme,
                    ui,
                    id,
                    self.mouse("browser:cancel"),
                    None,
                    "Back",
                    Variant::Secondary,
                    Size::Md,
                    true,
                    browse(BrowserAction::Cancel),
                ),
                mui::button(
                    theme,
                    ui,
                    id,
                    self.mouse("browser:confirm"),
                    None,
                    &confirm_label,
                    Variant::Primary,
                    Size::Md,
                    matches!(browser.listing, Listing::Ready(_)),
                    browse(BrowserAction::Confirm),
                ),
            ],
        );
        let machine = dialog
            .machine
            .as_ref()
            .and_then(|m| store.machine(m))
            .map(|m| format!("On {}  ·  {}", m.name(), endpoint_label(m)))
            .unwrap_or_default();
        mui::dialog(
            theme,
            ui,
            id,
            self.mouse("browser:close"),
            &browser.dialog_scroll,
            mui::dialog_title(
                theme,
                ui,
                AppIcon::FolderOpen,
                "Choose a folder",
                Some(&machine),
            ),
            body,
            Some(footer),
            DIALOG_WIDTH,
            Some(browse(BrowserAction::Cancel)),
        )
    }

    pub(super) fn browser_row(
        &self,
        theme: &Theme,
        browser: &DirectoryBrowser,
        entry: &FileEntry,
    ) -> Box<dyn Element> {
        let ui = self.ui_font;
        let id = self.workspace_view_id;
        let theme = *theme;
        let name = entry.path.clone();
        let full = join(&browser.path, &name);
        let directory = entry.directory;
        let hidden = name.starts_with('.');
        let selected = browser.selected.as_deref() == Some(full.as_str());
        let row = Hoverable::new(self.mouse(&format!("browser:row:{full}")), move |state| {
            let (icon, icon_color, color) = if !directory {
                (AppIcon::File, theme.disabled_text(), theme.disabled_text())
            } else if selected {
                (AppIcon::FolderOpen, theme.accent, theme.main_text())
            } else {
                (
                    AppIcon::Folder,
                    if hidden {
                        theme.disabled_text()
                    } else {
                        theme.accent
                    },
                    if hidden {
                        theme.sub_text()
                    } else {
                        theme.main_text()
                    },
                )
            };
            let mut row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(10.0)
                .with_child(mui::sized(render_icon(icon, icon_color, 15.0), 18.0, 18.0))
                .with_child(
                    Expanded::new(
                        1.0,
                        if selected {
                            mui::medium(ui, name.clone(), 13.0, color)
                        } else {
                            mui::line(ui, name.clone(), 13.0, color)
                        },
                    )
                    .finish(),
                );
            if directory && (selected || state.is_hovered()) {
                row = row.with_child(render_icon(AppIcon::ChevronRight, theme.sub_text(), 12.0));
            }
            Container::new(row.finish())
                .with_background_color(if selected {
                    theme.accent_overlay()
                } else if directory && state.is_hovered() {
                    theme.sidebar_row_hover()
                } else {
                    ColorU::transparent_black()
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .with_padding_left(8.0)
                .with_padding_right(10.0)
                .with_padding_top(6.0)
                .with_padding_bottom(6.0)
                .finish()
        });
        if !directory {
            return row.finish();
        }
        let select = full.clone();
        row.with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(id, browse(BrowserAction::Select(select.clone())))
            })
            .on_double_click(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(id, browse(BrowserAction::Navigate(full.clone())))
            })
            .finish()
    }

    /// Clickable path segments. Deep paths keep the root and the last two,
    /// and long names are shortened, so the bar never outgrows the dialog.
    pub(super) fn breadcrumbs(&self, theme: &Theme, path: &str) -> Box<dyn Element> {
        let ui = self.ui_font;
        let id = self.workspace_view_id;
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(3.0);
        let mut current = String::new();
        let mut parts = vec![("/".to_string(), "/".to_string())];
        for part in path.split('/').filter(|p| !p.is_empty()) {
            current = format!("{current}/{part}");
            parts.push((part.to_string(), current.clone()));
        }
        let last = parts.len() - 1;
        let elided = parts.len() > 4;
        for (index, (label, target)) in parts.into_iter().enumerate() {
            let label = if label.chars().count() > 22 {
                format!("{}…", label.chars().take(21).collect::<String>())
            } else {
                label
            };
            if elided && index > 0 && index < last - 1 {
                if index == 1 {
                    row = row
                        .with_child(render_icon(
                            AppIcon::ChevronRight,
                            theme.disabled_text(),
                            10.0,
                        ))
                        .with_child(mui::text(ui, "…", 12.0, theme.disabled_text()));
                }
                continue;
            }
            if index > 0 {
                row = row.with_child(render_icon(
                    AppIcon::ChevronRight,
                    theme.disabled_text(),
                    10.0,
                ));
            }
            let theme_c = *theme;
            let is_last = index == last;
            row = row.with_child(
                Hoverable::new(
                    self.mouse(&format!("browser:crumb:{target}")),
                    move |state| {
                        Container::new(if is_last {
                            mui::medium(ui, label.clone(), 11.5, theme_c.main_text())
                        } else {
                            mui::text(
                                ui,
                                label.clone(),
                                11.5,
                                if state.is_hovered() {
                                    theme_c.main_text()
                                } else {
                                    theme_c.sub_text()
                                },
                            )
                        })
                        .with_background_color(if state.is_hovered() && !is_last {
                            theme_c.surface_2()
                        } else {
                            ColorU::transparent_black()
                        })
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
                        .with_padding_left(4.0)
                        .with_padding_right(4.0)
                        .with_padding_top(2.0)
                        .with_padding_bottom(2.0)
                        .finish()
                    },
                )
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action_for(
                        id,
                        browse(BrowserAction::Navigate(target.clone())),
                    )
                })
                .finish(),
            );
        }
        row.finish()
    }
}

/// "Connected", "Not connected"… for menu detail lines.
pub(super) fn status_word(status: MachineStatus) -> &'static str {
    match status {
        MachineStatus::Connected => "Connected",
        MachineStatus::Connecting => "Connecting",
        MachineStatus::Reconnecting => "Reconnecting",
        MachineStatus::Error => "Unreachable",
        MachineStatus::Idle => "Not connected",
    }
}

pub(super) fn state_row(
    theme: &Theme,
    ui: warpui::fonts::FamilyId,
    icon: AppIcon,
    message: &str,
    error: bool,
) -> Box<dyn Element> {
    let color = if error {
        theme.ui_red()
    } else {
        theme.sub_text()
    };
    Container::new(
        Align::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_main_axis_size(MainAxisSize::Min)
                .with_spacing(10.0)
                .with_child(render_icon(
                    icon,
                    if error { color } else { theme.disabled_text() },
                    20.0,
                ))
                .with_child(mui::text(ui, message, 12.5, color))
                .finish(),
        )
        .finish(),
    )
    .with_padding_top(64.0)
    .with_padding_bottom(64.0)
    .finish()
}
