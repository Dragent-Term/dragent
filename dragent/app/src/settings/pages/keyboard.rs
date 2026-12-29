use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex, MainAxisSize,
    ParentElement, Text,
};
use warpui_core::elements::Hoverable;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use crate::machine_ui::{self as mui, Size, Tone, Variant};
use crate::theme::Theme;

use super::super::action::SettingsAction;
use super::super::settings_view::SettingsView;
use super::super::shortcut_settings::{
    binding_label, binding_section, CtrlTabOrder, TerminalShortcutPolicy, DEFAULT_BINDINGS,
};
use super::super::widgets::{
    card_rows, danger_button, first_group_label, group_label, page_header, segmented_control, setting_row,
    SegmentOption,
};

/// Fixed terminal keys that are not rebindable (owned by the PTY or the
/// input editor). Shown for completeness under the editable table.
const FIXED_ROWS: &[(&str, &[(&str, &str)])] = &[(
    "Terminal editing (fixed)",
    &[
        ("Interrupt running command (SIGINT)", "Ctrl+C"),
        ("Clear screen", "type \u{201c}clear\u{201d}"),
        ("Previous command (history)", "\u{2191}"),
        ("Next command (history)", "\u{2193}"),
        ("Accept autosuggestion", "\u{2192}"),
        ("Autocomplete path / command", "Tab"),
        ("Autocomplete previous", "\u{21e7}Tab"),
        ("Send message", "Enter"),
        ("Insert newline", "\u{21e7}Enter"),
        ("Accept search result", "Enter"),
        ("Close search / palette", "Esc"),
    ],
)];

/// Draw-time words for a fixed row. The English in the table stays the source.
fn fixed_label(english: &str) -> String {
    let key = match english {
        "Terminal editing (fixed)" => "settings.keyboard.terminal-editing-fixed",
        "Interrupt running command (SIGINT)" => "settings.keyboard.interrupt-running-command-sigint",
        "Clear screen" => "settings.keyboard.clear-screen",
        "Previous command (history)" => "settings.keyboard.previous-command-history",
        "Next command (history)" => "settings.keyboard.next-command-history",
        "Accept autosuggestion" => "settings.keyboard.accept-autosuggestion",
        "Autocomplete path / command" => "settings.keyboard.autocomplete-path-command",
        "Autocomplete previous" => "settings.keyboard.autocomplete-previous",
        "Send message" => "settings.keyboard.send-message",
        "Insert newline" => "settings.keyboard.insert-newline",
        "Accept search result" => "settings.keyboard.accept-search-result",
        "Close search / palette" => "settings.keyboard.close-search-palette",
        _ => return english.to_string(),
    };
    crate::i18n::translate(key, english)
}

/// Draw-time words for a named key cap (`Tab`, `Enter`, `Esc`).
fn fixed_key(english: &str) -> String {
    let key = match english {
        "Tab" => "settings.keyboard.tab",
        "Enter" => "settings.keyboard.enter",
        "Esc" => "settings.keyboard.esc",
        _ => return english.to_string(),
    };
    crate::i18n::translate(key, english)
}

/// A fixed row's binding text, with any named key translated.
fn fixed_row_bind(bind: &str) -> String {
    for word in ["Tab", "Enter", "Esc"] {
        if bind == word {
            return fixed_key(word);
        }
        if let Some(prefix) = bind.strip_suffix(word) {
            return format!("{prefix}{}", fixed_key(word));
        }
    }
    bind.to_string()
}

/// A stored chord (`cmdorctrl-shift-N`) the way the OS shows it (`⇧⌘N`).
fn displayed_chord(chord: &str) -> String {
    chord
        .split_whitespace()
        .map(|step| {
            warpui::keymap::Keystroke::parse(step)
                .map(|keystroke| keystroke.displayed())
                .unwrap_or_else(|_| step.to_string())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn matches(query: &str, cmd: &str, bind: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let q = query.to_lowercase();
    cmd.to_lowercase().contains(&q) || bind.to_lowercase().contains(&q)
}

/// One key, drawn as a quiet key cap.
fn key_cap(theme: &Theme, ui: warpui::fonts::FamilyId, key: &str) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(
            warpui::elements::Align::new(mui::medium(ui, key, 11.5, theme.main_text())).finish(),
        )
        .with_background_color(theme.surface_2())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
        .with_padding_left(6.0)
        .with_padding_right(6.0)
        .with_padding_top(2.0)
        .with_padding_bottom(2.0)
        .finish(),
    )
    .with_min_width(24.0)
    .with_height(24.0)
    .finish()
}

/// The keys of one way to press a shortcut: `⇧⌘N` → ⇧ ⌘ N, `Ctrl+C` → Ctrl C.
fn key_tokens(chord: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut current = String::new();
    for ch in chord.trim().chars() {
        if matches!(ch, '⌘' | '⇧' | '⌥' | '⌃') {
            if !current.is_empty() {
                keys.push(std::mem::take(&mut current));
            }
            keys.push(ch.to_string());
        } else if ch == '+' && !current.is_empty() {
            keys.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        keys.push(current);
    }
    keys
}

/// One bindable project-action command in Settings → Keyboard: the
/// dynamic binding name (`script.<id>.run`) and the row's label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectActionShortcut {
    pub binding_id: String,
    pub label: String,
}

/// Every named action of every local project, as a bindable command.
/// Deduped by action id (the binding name is the id alone), so the
/// first project's action of that id labels the row. Remote projects'
/// configs live on another machine and aren't read here.
pub(crate) fn project_action_shortcuts(
    projects: &[super::super::ProjectSettingsEntry],
) -> Vec<ProjectActionShortcut> {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut shortcuts = Vec::new();
    for project in projects {
        if project.remote {
            continue;
        }
        let Ok(Some(config)) = dragent_workspace_setup::config::load_merged(&project.root) else {
            continue;
        };
        for action in &config.actions {
            if action.removed || !seen.insert(action.id.clone()) {
                continue;
            }
            shortcuts.push(ProjectActionShortcut {
                binding_id: format!("script.{}.run", action.id),
                label: crate::i18n::translate_fmt("settings.keyboard.run-action", "Run action “{value}”", &[("value", &(action.name).to_string())]),
            });
        }
    }
    shortcuts
}

/// A shortcut as key caps. Several ways to press it are joined by "or";
/// something that isn't a key press (`type "clear"`) stays text.
fn key_caps(theme: &Theme, ui: warpui::fonts::FamilyId, binding: &str) -> Box<dyn Element> {
    if binding.trim().is_empty() {
        return mui::text(ui, crate::i18n::translate("settings.keyboard.not-set", "Not set"), 11.5, theme.sub_text());
    }
    if binding.contains('\u{201c}') {
        return mui::text(ui, binding, 11.5, theme.sub_text());
    }
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(4.0);
    for (i, alternative) in binding.split(" / ").enumerate() {
        if i > 0 {
            row = row.with_child(
                Container::new(mui::text(ui, crate::i18n::translate("settings.keyboard.or", "or"), 11.5, theme.sub_text()))
                    .with_padding_left(4.0)
                    .with_padding_right(4.0)
                    .finish(),
            );
        }
        for key in key_tokens(alternative) {
            row = row.with_child(key_cap(theme, ui, &key));
        }
    }
    row.finish()
}

/// A shortcut that can be changed: click the row to change it.
fn editable_row(
    view: &SettingsView,
    theme: &Theme,
    action_id: &str,
    label: &str,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let id = view.view_id;
    if view.shortcut_rebind_target.as_deref() == Some(action_id) {
        return rebind_row(view, theme, action_id, label);
    }
    let shortcuts = &view.app_settings.shortcuts;
    let keys = displayed_chord(&shortcuts.effective_chord(action_id).unwrap_or_default());
    let custom = shortcuts.custom_bindings.contains_key(action_id);
    let theme_c = *theme;
    let label = label.to_string();
    let start = SettingsAction::StartRebind(action_id.to_string());
    let row = Hoverable::new(
        view.hover(&format!("shortcut_row_{action_id}")),
        move |state| {
            let hovered = state.is_hovered();
            let mut title = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(mui::text(ui, label.clone(), 13.5, theme_c.main_text()));
            if custom {
                title = title.with_child(mui::pill(&theme_c, ui, &crate::i18n::translate("settings.keyboard.custom", "Custom"), Tone::Info));
            }
            let mut keys_row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(10.0);
            if hovered {
                keys_row = keys_row.with_child(mui::text(ui, crate::i18n::translate("settings.keyboard.change", "Change"), 12.0, theme_c.accent));
            }
            keys_row = keys_row.with_child(key_caps(&theme_c, ui, &keys));
            Container::new(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(crate::settings::widgets::ROW_CONTROL_GAP)
                    .with_child(Expanded::new(1.0, title.finish()).finish())
                    .with_child(keys_row.finish())
                    .finish(),
            )
            .with_background_color(if hovered {
                theme_c.surface_1()
            } else {
                warpui::color::ColorU::transparent_black()
            })
            .with_padding_left(crate::settings::widgets::ROW_INSET_X)
            .with_padding_right(crate::settings::widgets::ROW_INSET_X)
            .with_padding_top(11.0)
            .with_padding_bottom(11.0)
            .finish()
        },
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(id, start.clone()))
    .finish();
    if !custom {
        return row;
    }
    // Reset sits outside the row so clicking it doesn't also start a change.
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(Expanded::new(1.0, row).finish())
        .with_child(
            Container::new(mui::button(
                theme,
                ui,
                id,
                view.hover(&format!("shortcut_reset_{action_id}")),
                Some(crate::icons::AppIcon::RotateCcw),
                "",
                Variant::Ghost,
                Size::Xs,
                true,
                SettingsAction::ResetBinding(action_id.to_string()),
            ))
            .with_padding_right(10.0)
            .finish(),
        )
        .finish()
}

/// The row being changed: the new keys, typed, with Save and Cancel.
fn rebind_row(
    view: &SettingsView,
    theme: &Theme,
    action_id: &str,
    label: &str,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let id = view.view_id;
    let field = crate::shared_input::shared_input(
        theme,
        &view.shortcut_binding_editor,
        crate::shared_input::SharedInputOpts {
            width: crate::shared_input::SharedInputWidth::Fixed(240.0),
            height: Some(mui::CONTROL_HEIGHT_SM),
            radius: mui::RADIUS_CONTROL,
            pad_left: 10.0,
            pad_right: 10.0,
            ..Default::default()
        },
    );
    let controls = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(field)
        .with_child(mui::button(
            theme,
            ui,
            id,
            view.hover(&format!("shortcut_save_{action_id}")),
            None,
            &crate::i18n::translate("settings.keyboard.save", "Save"),
            Variant::Primary,
            Size::Xs,
            true,
            SettingsAction::SetBinding {
                action: action_id.to_string(),
                chord: String::new(),
            },
        ))
        .with_child(mui::button(
            theme,
            ui,
            id,
            view.hover(&format!("shortcut_cancel_{action_id}")),
            None,
            &crate::i18n::translate("settings.org.cancel-create", "Cancel"),
            Variant::Ghost,
            Size::Xs,
            true,
            SettingsAction::CancelRebind,
        ))
        .finish();
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(10.0)
        .with_child(mui::text(ui, label, 13.5, theme.main_text()))
        .with_child(controls)
        .with_child(mui::text(
            ui,
            crate::i18n::translate("settings.keyboard.rebind-hint", "Join the keys with \u{201c}-\u{201d}: cmd-shift-k, ctrl-g. cmdorctrl is \u{2318} on macOS and Ctrl elsewhere."),
            11.5,
            theme.sub_text(),
        ));
    if let Some(note) = &view.shortcut_status_message {
        column = column.with_child(mui::text(ui, note.clone(), 11.5, theme.ui_red()));
    }
    Container::new(column.finish())
        .with_background_color(theme.surface_1())
        .with_padding_left(crate::settings::widgets::ROW_INSET_X)
        .with_padding_right(crate::settings::widgets::ROW_INSET_X)
        .with_padding_top(14.0)
        .with_padding_bottom(14.0)
        .finish()
}

/// A shortcut owned by the terminal or the editor: shown, not changeable.
fn fixed_row(
    theme: &Theme,
    ui: warpui::fonts::FamilyId,
    command: &str,
    binding: &str,
) -> Box<dyn Element> {
    Container::new(
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(crate::settings::widgets::ROW_CONTROL_GAP)
            .with_child(Expanded::new(1.0, mui::text(ui, command, 11.5, theme.sub_text())).finish())
            .with_child(key_caps(theme, ui, binding))
            .finish(),
    )
    .with_padding_left(crate::settings::widgets::ROW_INSET_X)
    .with_padding_right(crate::settings::widgets::ROW_INSET_X)
    .with_padding_top(11.0)
    .with_padding_bottom(11.0)
    .finish()
}

/// A titled group of shortcut rows in one card.
fn shortcut_group(
    theme: &Theme,
    ui: warpui::fonts::FamilyId,
    title: &str,
    rows: Vec<Box<dyn Element>>,
) -> Box<dyn Element> {
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(8.0)
        .with_child(
            crate::settings::widgets::note_text(title, ui).with_color(theme.sub_text()).finish(),
        )
        .with_child(mui::list_card(theme, rows))
        .finish()
}

pub fn render_keyboard_shortcuts(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let ui_font = view.ui_font;
    let id = view.view_id;
    let query = view.shortcut_search_query.trim();

    // ── Behavior ──────────────────────────────────────────────────────────
    let policy = view.app_settings.shortcuts.terminal_shortcut_policy;
    let policy_control = segmented_control(
        theme,
        ui_font,
        id,
        [
            TerminalShortcutPolicy::AppFirst,
            TerminalShortcutPolicy::TerminalFirst,
        ]
        .into_iter()
        .map(|p| SegmentOption {
            label: p.label().to_string(),
            selected: policy == p,
            hover: view.hover(&format!("shortcut_policy_{:?}", p)),
            action: SettingsAction::SelectShortcutPolicy(p),
        })
        .collect(),
    );
    let order = view.app_settings.shortcuts.ctrl_tab_order;
    let order_control = segmented_control(
        theme,
        ui_font,
        id,
        [CtrlTabOrder::Creation, CtrlTabOrder::Mru]
            .into_iter()
            .map(|o| SegmentOption {
                label: o.label().to_string(),
                selected: order == o,
                hover: view.hover(&format!("shortcut_order_{:?}", o)),
                action: SettingsAction::SelectCtrlTabOrder(o),
            })
            .collect(),
    );
    let policy_card = card_rows(
        theme,
        vec![
            setting_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.keyboard.shortcut-policy", "Shortcut policy"),
                Some(&crate::i18n::translate("settings.keyboard.shortcut-policy-desc", "App first: Dragent's shortcuts win. Terminal first: a running command gets the keys.")),
                policy_control,
            ),
            setting_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.keyboard.next-prev-tab", "Next and previous tab"),
                Some(&crate::i18n::translate("settings.keyboard.next-prev-tab-desc", "Creation order walks the tab strip left to right; recently used walks by recency.")),
                order_control,
            ),
        ],
    );

    // ── Shortcuts ─────────────────────────────────────────────────────────
    let search = crate::shared_input::shared_input(
        theme,
        &view.shortcut_search_editor,
        crate::shared_input::SharedInputOpts {
            leading_icon: Some(crate::shared_input::SharedInputIcon {
                icon: crate::icons::AppIcon::Search,
                size: 13.0,
            }),
            width: crate::shared_input::SharedInputWidth::Fixed(260.0),
            height: Some(mui::CONTROL_HEIGHT_SM),
            radius: mui::RADIUS_CONTROL,
            ..Default::default()
        },
    );
    let shortcuts_header = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Expanded::new(1.0, mui::eyebrow(ui_font, theme, &crate::i18n::translate("settings.keyboard.shortcuts", "Shortcuts"))).finish())
            .with_child(search)
            .finish(),
    )
    .with_padding_top(crate::settings::widgets::SECTION_GAP - 4.0)
    .finish();

    // Editable shortcuts by their section, in declared order.
    let mut sections: Vec<(&str, Vec<(&str, &str)>)> = Vec::new();
    for (action_id, _chord, label, section) in DEFAULT_BINDINGS {
        let effective = view
            .app_settings
            .shortcuts
            .effective_chord(action_id)
            .unwrap_or_default();
        if !matches(query, label, &displayed_chord(&effective))
            && !matches(query, label, &effective)
            && !matches(query, &binding_label(action_id, label), &displayed_chord(&effective))
            && !matches(query, &binding_label(action_id, label), &effective)
        {
            continue;
        }
        match sections.last_mut() {
            Some((title, list)) if *title == *section => list.push((action_id, label)),
            _ => sections.push((section, vec![(action_id, label)])),
        }
    }
    let mut groups: Vec<Box<dyn Element>> = sections
        .into_iter()
        .map(|(title, items)| {
            let rows = items
                .into_iter()
                .map(|(action_id, label)| {
                    editable_row(view, theme, action_id, &binding_label(action_id, label))
                })
                .collect();
            shortcut_group(theme, ui_font, &binding_section(title), rows)
        })
        .collect();
    // Project actions: one bindable command per named action of every
    // local project (`script.<id>.run`), deduped by id. Pressing the
    // chord runs it in the active workspace.
    {
        let rows: Vec<Box<dyn Element>> = project_action_shortcuts(&view.projects)
            .into_iter()
            .filter(|shortcut| {
                let effective = view
                    .app_settings
                    .shortcuts
                    .effective_chord(&shortcut.binding_id)
                    .unwrap_or_default();
                matches(query, &shortcut.label, &displayed_chord(&effective))
                    || matches(query, &shortcut.label, &effective)
            })
            .map(|shortcut| editable_row(view, theme, &shortcut.binding_id, &shortcut.label))
            .collect();
        if !rows.is_empty() {
            groups.push(shortcut_group(theme, ui_font, &crate::i18n::translate("settings.keyboard.scripts", "Scripts"), rows));
        }
    }
    for (title, shortcuts) in FIXED_ROWS {
        let rows: Vec<Box<dyn Element>> = shortcuts
            .iter()
            .filter(|(cmd, bind)| {
                matches(query, cmd, bind) || matches(query, &fixed_label(cmd), bind)
            })
            .map(|(cmd, bind)| fixed_row(theme, ui_font, &fixed_label(cmd), &fixed_row_bind(bind)))
            .collect();
        if !rows.is_empty() {
            groups.push(shortcut_group(theme, ui_font, &fixed_label(title), rows));
        }
    }
    if groups.is_empty() {
        groups.push(mui::empty_state(
            theme,
            ui_font,
            crate::icons::AppIcon::Keyboard,
            &crate::i18n::translate("settings.keyboard.no-match-title", "No shortcuts match"),
            &crate::i18n::translate_fmt("settings.keyboard.no-match-body", "Nothing matches \u{201c}{query}\u{201d}. Try a command name or a key like cmd.", &[("query", query.to_string().as_str())]),
            None,
        ));
    }

    let footer = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0)
        .with_child(danger_button(
            theme,
            ui_font,
            id,
            view.hover("shortcut_reset_all"),
            &crate::i18n::translate("settings.keyboard.reset-all", "Reset all shortcuts"),
            SettingsAction::ResetAllBindings,
        ))
        .with_child(mui::text(
            ui_font,
            crate::i18n::translate("settings.keyboard.keybindings-note", "Changes are also saved to ~/.dragent/keybindings.json."),
            11.5,
            theme.sub_text(),
        ))
        .finish();

    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(
            theme,
            ui_font,
            &crate::i18n::translate("settings.keyboard.title", "Keyboard shortcuts"),
            &crate::i18n::translate("settings.keyboard.subtitle", "Click a shortcut to change it. Terminal and editor keys are listed for reference."),
        ))
        .with_child(first_group_label(theme, ui_font, &crate::i18n::translate("settings.keyboard.behavior", "Behavior")))
        .with_child(policy_card)
        .with_child(shortcuts_header)
        .with_child(
            Container::new(
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_main_axis_size(MainAxisSize::Min)
                    .with_spacing(20.0)
                    .with_children(groups)
                    .finish(),
            )
            .with_padding_top(14.0)
            .with_padding_bottom(20.0)
            .finish(),
        )
        .with_child(footer)
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::ProjectSettingsEntry;

    fn entry(root: std::path::PathBuf, remote: bool) -> ProjectSettingsEntry {
        ProjectSettingsEntry {
            name: "project".into(),
            path: root.display().to_string(),
            root,
            machine: crate::i18n::translate("settings.keyboard.this-computer", "This computer").into(),
            remote,
            workspaces: 0,
            groups: 0,
            hidden: false,
            in_sidebar: true,
            origin: None,
        }
    }

    #[test]
    fn project_actions_are_listed_as_bindable_commands() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir_all(project.join(".dragent")).unwrap();
        std::fs::write(
            project.join(".dragent/workspace.json"),
            r#"{"version":1,"actions":[{"id":"dev-server","name":"Dev server","command":"npm run dev"}]}"#,
        )
        .unwrap();
        // The same project twice (an open project and a workspace root
        // resolve together) lists the action once: the binding name is
        // the action id alone.
        let listed = project_action_shortcuts(&[
            entry(project.clone(), false),
            entry(project.clone(), false),
        ]);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].binding_id, "script.dev-server.run");
        assert!(listed[0].label.contains("Dev server"));
        // A remote project's config isn't readable here: nothing listed.
        assert!(project_action_shortcuts(&[entry(project, true)]).is_empty());
    }
}
