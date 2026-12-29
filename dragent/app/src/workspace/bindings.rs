use warpui::keymap::macros::*;
use warpui::keymap::{EditableBinding, FixedBinding, Keystroke, Trigger};
use warpui::AppContext;

use crate::terminal::view::actions::TerminalAction;

use super::WorkspaceAction;
use crate::settings::shortcut_settings::{
    DICTATE_CHORD, NAV_BACK_CHORD, NAV_FORWARD_CHORD, OPEN_SEARCH_CHORD, SNAP_WINDOW_CHORD, TOGGLE_LEFT_PANEL_CHORD,
};

/// Workspace-level shortcuts as (action-id, default chord). The id is the
/// stable key used by Settings → Keyboard (`custom_bindings`), the
/// `~/.dragent/keybindings.json` mirror, and the editable keymap binding
/// name — one id flows through all three so rebind/reset just works.
const EDITABLE_DEFAULTS: &[(&str, &str)] = &[
    ("new-tab", "cmdorctrl-t"),
    ("new-window", "cmdorctrl-n"),
    ("new-agent-tab", "cmdorctrl-shift-N"),
    ("close-tab", "cmdorctrl-w"),
    ("save-document", "cmdorctrl-s"),
    ("split-right", "cmdorctrl-d"),
    ("split-down", "cmdorctrl-shift-D"),
    ("prev-tab", "cmdorctrl-shift-["),
    ("next-tab", "cmdorctrl-shift-]"),
    ("open-settings", "cmdorctrl-,"),
    ("toggle-agents-panel", "cmdorctrl-shift-A"),
    ("nav-back", NAV_BACK_CHORD),
    ("nav-forward", NAV_FORWARD_CHORD),
    ("toggle-left-panel", TOGGLE_LEFT_PANEL_CHORD),
    ("open-search", OPEN_SEARCH_CHORD),
    ("snap-window", SNAP_WINDOW_CHORD),
    ("dictate", DICTATE_CHORD),
];

/// The shortcut shown in a header tooltip: the user's own binding when set,
/// else the default.
pub(crate) fn shortcut_label(id: &str) -> String {
    let settings = crate::settings::AppSettings::global();
    let chord = settings
        .shortcuts
        .custom_bindings
        .get(id)
        .cloned()
        .or_else(|| {
            EDITABLE_DEFAULTS
                .iter()
                .find(|(k, _)| *k == id)
                .map(|(_, c)| c.to_string())
        })
        .unwrap_or_default();
    pretty_chord(&chord)
}

fn pretty_chord(chord: &str) -> String {
    chord
        .split('-')
        .map(|part| match part {
            "cmd" | "cmdorctrl" if cfg!(target_os = "macos") => "⌘".to_string(),
            "cmdorctrl" | "ctrl" => "Ctrl+".to_string(),
            "cmd" => "Win+".to_string(),
            "shift" if cfg!(target_os = "macos") => "⇧".to_string(),
            "shift" => "Shift+".to_string(),
            "alt" if cfg!(target_os = "macos") => "⌥".to_string(),
            "alt" => "Alt+".to_string(),
            "left" => "←".to_string(),
            "right" => "→".to_string(),
            other => other.to_uppercase(),
        })
        .collect()
}

fn parse_trigger(chord: &str) -> Option<Trigger> {
    let steps: Result<Vec<Keystroke>, _> = chord.split_whitespace().map(Keystroke::parse).collect();
    steps.ok().map(Trigger::Keystrokes)
}

/// Register workspace-level keyboard shortcuts (tabs, splits, panels).
///
/// Bindings are *editable*: rebinding flows through
/// [`apply_shortcut_overrides`], and Reset = dropping the custom trigger.
pub fn register(ctx: &mut AppContext) {
    #[cfg(not(target_family = "wasm"))]
    ctx.register_fixed_bindings([
        FixedBinding::new(
            "cmdorctrl-f",
            crate::pull_requests::Action::FocusSearch,
            id!("PullRequestsView"),
        ),
        FixedBinding::new(
            "cmdorctrl-r",
            crate::pull_requests::Action::Refresh,
            id!("PullRequestsView"),
        ),
        FixedBinding::new(
            "cmdorctrl-enter",
            crate::pull_requests::Action::PrimarySubmit,
            id!("PullRequestsView"),
        ),
        FixedBinding::new(
            "escape",
            crate::pull_requests::Action::Escape,
            id!("PullRequestsView"),
        ),
    ]);
    // Match when the terminal pane or workspace shell is in the responder chain.
    let context = id!("WorkspaceView") | id!("TerminalView");
    let terminal_context = id!("TerminalView");

    let workspace_action = |id: &str| match id {
        "new-tab" => WorkspaceAction::NewTab,
        "new-window" => WorkspaceAction::NewWindow,
        "new-agent-tab" => WorkspaceAction::NewAgentTab,
        "close-tab" => WorkspaceAction::CloseActive,
        "save-document" => WorkspaceAction::SaveOpenDocument,
        "split-right" => WorkspaceAction::SplitActiveTabHorizontal,
        "split-down" => WorkspaceAction::SplitActiveTabVertical,
        "prev-tab" => WorkspaceAction::SwitchTabPrev,
        "next-tab" => WorkspaceAction::SwitchTabNext,
        "open-settings" => WorkspaceAction::OpenSettings,
        "nav-back" => WorkspaceAction::NavBack,
        "nav-forward" => WorkspaceAction::NavForward,
        "toggle-left-panel" => WorkspaceAction::ToggleLeftPanel,
        "open-search" => WorkspaceAction::OpenSearch,
        "snap-window" => WorkspaceAction::Snap { page: false },
        "dictate" => WorkspaceAction::Dictate,
        _ => WorkspaceAction::ToggleAgentsPanel,
    };

    // Editable workspace actions (rebindable from Settings → Keyboard).
    let editable: Vec<EditableBinding> = EDITABLE_DEFAULTS
        .iter()
        .map(|(id, chord)| {
            EditableBinding::new(*id, *id, workspace_action(id))
                .with_key_binding(*chord)
                .with_context_predicate(context.clone())
        })
        .collect();
    ctx.register_editable_bindings(editable);
    // Dictation goes to the text box the keyboard is in, before the one the
    // window would choose.
    let dictate = |binding: EditableBinding| binding.with_key_binding(DICTATE_CHORD);
    ctx.register_editable_bindings([
        dictate(EditableBinding::new(
            "dictate",
            "dictate",
            crate::chat::composer::ComposerAction::Dictate,
        ))
        .with_context_predicate(id!("ChatComposer")),
        dictate(EditableBinding::new("dictate", "dictate", TerminalAction::Dictate))
            .with_context_predicate(id!("TerminalView")),
        #[cfg(not(target_family = "wasm"))]
        dictate(EditableBinding::new("dictate", "dictate", crate::teams::TeamsAction::Dictate))
            .with_context_predicate(id!("TeamsView")),
    ]);

    // Fixed extras: alternate tab-switch chords. They stay fixed so a
    // rebinding can never strand the action without any chord; the primary
    // chord for each action is the editable binding above.
    ctx.register_fixed_bindings([
        FixedBinding::new(
            "cmdorctrl-shift-{",
            WorkspaceAction::SwitchTabPrev,
            context.clone(),
        ),
        FixedBinding::new(
            "cmdorctrl-shift-}",
            WorkspaceAction::SwitchTabNext,
            context.clone(),
        ),
    ]);

    crate::chat::composer::register_shortcuts(ctx);

    // Terminal clipboard stays fixed: rebinding copy/paste is served through
    // the terminal key handler's override check, which runs before these
    // fixed bindings match. Copy: Cmd+C on macOS, Ctrl+Shift+C on
    // Windows/Linux (the terminal convention). Ctrl+C alone MUST NOT be
    // copy — it's the interrupt (SIGINT). A `cmdorctrl-c` binding would
    // capture Ctrl+C on Windows and hijack it from interrupting a running
    // command.
    ctx.register_fixed_bindings([
        FixedBinding::new("cmd-c", TerminalAction::Copy, terminal_context.clone()),
        FixedBinding::new(
            "ctrl-shift-C",
            TerminalAction::Copy,
            terminal_context.clone(),
        ),
        FixedBinding::new("cmdorctrl-v", TerminalAction::Paste, terminal_context),
    ]);

    // Dev-only perf overlay toggle (native only): never registered in release
    // or wasm builds, so it can't fire for users. `cmdorctrl-shift-O` is free
    // (workflow palette is cmdorctrl-shift-P).
    #[cfg(not(target_family = "wasm"))]
    if dragent_paths::is_dev() || cfg!(debug_assertions) {
        ctx.register_fixed_bindings([FixedBinding::new(
            "cmdorctrl-shift-O",
            WorkspaceAction::TogglePerfOverlay,
            context.clone(),
        )]);
    }

    apply_shortcut_overrides(ctx);
}

/// Binding names registered for dynamic project actions
/// (`script.<id>.run`), remembered so Reset can drop their triggers
/// too. The keymap API wants `&'static str` names, so each distinct
/// action id's binding name/description is leaked once — bounded by
/// the number of distinct action ids ever bound.
static SCRIPT_BINDINGS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashSet::new()));

/// The action id a `script.<id>.run` binding name stands for.
pub(crate) fn script_action_id(binding_name: &str) -> Option<&str> {
    binding_name
        .strip_prefix("script.")
        .and_then(|rest| rest.strip_suffix(".run"))
}

/// Register editable bindings for the given project action ids (no
/// default chord: the person's own binding arrives as a custom
/// trigger through [`apply_shortcut_overrides`]). Already-registered
/// ids are skipped.
pub fn register_script_bindings(ctx: &mut AppContext, ids: &[String]) {
    let context = id!("WorkspaceView") | id!("TerminalView");
    let mut fresh: Vec<EditableBinding> = Vec::new();
    if let Ok(mut registered) = SCRIPT_BINDINGS.lock() {
        for action_id in ids {
            let name = format!("script.{action_id}.run");
            if !registered.insert(name.clone()) {
                continue;
            }
            let leaked_name: &'static str = Box::leak(name.into_boxed_str());
            let description: &'static str = crate::i18n::intern_label(crate::i18n::translate_fmt(
                "workspace.bindings.run-project-action",
                "Run project action {action}",
                &[("action", action_id.as_str())],
            ));
            fresh.push(
                EditableBinding::new(
                    leaked_name,
                    description,
                    WorkspaceAction::RunScriptById {
                        id: action_id.clone(),
                    },
                )
                .with_context_predicate(context.clone()),
            );
        }
    }
    if !fresh.is_empty() {
        ctx.register_editable_bindings(fresh);
    }
}

/// Re-apply the user's `custom_bindings` to the live keymap: overrides
/// become custom triggers, and ids without an override return to default.
/// Called at startup (end of [`register`]) and live on every
/// `AppSettingsChanged` via [`super::sync_shortcut_bindings`], so Reset
/// restores defaults without a restart.
pub fn apply_shortcut_overrides(ctx: &mut AppContext) {
    let settings = crate::settings::AppSettings::global();
    for (id, _default_chord) in EDITABLE_DEFAULTS {
        match settings.shortcuts.custom_bindings.get(*id) {
            Some(chord) => match parse_trigger(chord) {
                Some(trigger) => ctx.set_custom_trigger(id.to_string(), trigger),
                None => log::warn!("[shortcuts] ignoring invalid chord for “{id}”: {chord}"),
            },
            None => ctx.remove_custom_trigger(*id),
        }
    }
    // Dynamic project-action bindings (`script.<id>.run`): register
    // one per bound id, apply its trigger, and drop triggers for ids
    // whose binding was reset since.
    let script_customs: Vec<(String, String)> = settings
        .shortcuts
        .custom_bindings
        .iter()
        .filter_map(|(name, chord)| {
            script_action_id(name).map(|action_id| (action_id.to_string(), chord.clone()))
        })
        .collect();
    register_script_bindings(
        ctx,
        &script_customs
            .iter()
            .map(|(action_id, _)| action_id.clone())
            .collect::<Vec<_>>(),
    );
    let bound: std::collections::HashSet<String> = script_customs
        .iter()
        .map(|(action_id, _)| format!("script.{action_id}.run"))
        .collect();
    if let Ok(registered) = SCRIPT_BINDINGS.lock() {
        for name in registered.iter() {
            if !bound.contains(name) {
                ctx.remove_custom_trigger(name.clone());
            }
        }
    }
    for (action_id, chord) in &script_customs {
        match parse_trigger(chord) {
            Some(trigger) => ctx.set_custom_trigger(format!("script.{action_id}.run"), trigger),
            None => log::warn!(
                "[shortcuts] ignoring invalid chord for “script.{action_id}.run”: {chord}"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::script_action_id;

    #[test]
    fn script_binding_names_round_trip() {
        assert_eq!(
            script_action_id("script.dev-server.run"),
            Some("dev-server")
        );
        assert_eq!(script_action_id("script.a_b-1.run"), Some("a_b-1"));
        assert_eq!(script_action_id("new-tab"), None);
        assert_eq!(script_action_id("script.run"), None);
    }
}
