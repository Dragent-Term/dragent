//! What the message box of an agent chat does, picked in Settings → Agents.

use warpui::elements::Element;

use super::action::SettingsAction;
use super::settings_view::{SettingsEvent, SettingsView};
use super::widgets::{card_rows, segmented_control, setting_row, toggle_row, SegmentOption};
use crate::i18n::translate;
use crate::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ChatBoxSettings {
    /// While the agent works, Enter sends into the running turn, and with
    /// Cmd/Ctrl the message waits. Off: the other way around.
    pub steer_on_enter: bool,
    /// Offer what the person may want to say next, in the empty box. The
    /// host reads this too, under this name.
    pub suggest_next: bool,
    /// Bold, code and lists look like it while they are typed.
    pub live_formatting: bool,
}

impl Default for ChatBoxSettings {
    fn default() -> Self {
        Self {
            steer_on_enter: false,
            suggest_next: true,
            live_formatting: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatBoxAction {
    SteerOnEnter(bool),
    ToggleSuggestNext,
    ToggleLiveFormatting,
}

impl SettingsView {
    pub(super) fn change_chat_box(
        &mut self,
        action: ChatBoxAction,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        let set = &mut self.app_settings.chat_box;
        match action {
            ChatBoxAction::SteerOnEnter(on) => set.steer_on_enter = on,
            ChatBoxAction::ToggleSuggestNext => set.suggest_next = !set.suggest_next,
            ChatBoxAction::ToggleLiveFormatting => set.live_formatting = !set.live_formatting,
        }
        self.app_settings.save();
        ctx.emit(SettingsEvent::AppSettingsChanged);
        ctx.notify();
    }
}

pub(crate) fn card(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let (font, id) = (view.ui_font, view.view_id);
    let set = view.app_settings.chat_box;
    let enter = [
        (
            false,
            translate("settings.chat-box.enter-waits", "Waits its turn"),
        ),
        (
            true,
            translate("settings.chat-box.enter-joins", "Goes in now"),
        ),
    ]
    .into_iter()
    .map(|(steer, label)| SegmentOption {
        label: label.to_string(),
        selected: set.steer_on_enter == steer,
        hover: view.hover(&format!("chat_box_enter_{steer}")),
        action: SettingsAction::ChatBox(ChatBoxAction::SteerOnEnter(steer)),
    })
    .collect();
    let other = if cfg!(target_os = "macos") {
        translate(
            "settings.chat-box.enter-desc-mac",
            "What Enter does with a message while the agent is working. ⌘Enter does the other.",
        )
    } else {
        translate(
            "settings.chat-box.enter-desc",
            "What Enter does with a message while the agent is working. Ctrl+Enter does the other.",
        )
    };
    card_rows(
        theme,
        vec![
            setting_row(
                theme,
                font,
                &translate("settings.chat-box.enter", "Enter while the agent works"),
                Some(&other),
                segmented_control(theme, font, id, enter),
            ),
            toggle_row(
                theme,
                font,
                id,
                view.hover("chat_box_suggest"),
                &translate("settings.chat-box.suggest", "Suggest the next message"),
                Some(&translate(
                    "settings.chat-box.suggest-desc",
                    "Shows in the empty box what you may want to say next. Tab takes it. Works with Claude Code and Codex, and uses a little of your plan after each turn. Open chats follow once their agent starts again.",
                )),
                set.suggest_next,
                SettingsAction::ChatBox(ChatBoxAction::ToggleSuggestNext),
            ),
            toggle_row(
                theme,
                font,
                id,
                view.hover("chat_box_formatting"),
                &translate("settings.chat-box.formatting", "Format while typing"),
                Some(&translate(
                    "settings.chat-box.formatting-desc",
                    "Bold, code, lists and headings look like it in the message box. The agent gets exactly what you typed.",
                )),
                set.live_formatting,
                SettingsAction::ChatBox(ChatBoxAction::ToggleLiveFormatting),
            ),
        ],
    )
}
