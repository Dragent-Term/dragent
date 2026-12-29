//! Machine-page actions that bypass or remove the workspace runtime: the
//! plain-SSH terminal escape hatch and remote decommission. Rendered from
//! the detail page's menu and connection-problem notice.
use super::{MachineAction, SettingsView};
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{self as mui, Size, Variant};
use crate::settings::SettingsAction;
use crate::theme::Theme;
use dragent_host::machine_registry::Machine;
use warpui::elements::Element;

fn act(action: MachineAction) -> SettingsAction {
    SettingsAction::Machine(action)
}

impl SettingsView {
    /// A local terminal running plain `ssh -t` to this machine.
    pub(super) fn plain_ssh_button(&self, theme: &Theme, machine: &Machine) -> Box<dyn Element> {
        mui::button(
            theme,
            self.ui_font,
            self.view_id,
            self.hover("machines:plain-ssh"),
            Some(AppIcon::Terminal),
            &crate::i18n::translate("settings.remote_actions.open-plain-ssh-terminal", "Open plain SSH terminal"),
            Variant::Secondary,
            Size::Xs,
            true,
            act(MachineAction::OpenPlainSsh(machine.id.clone())),
        )
    }

    pub(super) fn plain_ssh_menu_row(&self, theme: &Theme, machine: &Machine) -> Box<dyn Element> {
        mui::menu_row(
            theme,
            self.ui_font,
            self.view_id,
            self.hover("machines:menu:plain-ssh"),
            Some(render_icon(AppIcon::Terminal, theme.sub_text(), 14.0)),
            &crate::i18n::translate("settings.remote_actions.open-plain-ssh-terminal", "Open plain SSH terminal"),
            None,
            false,
            false,
            act(MachineAction::OpenPlainSsh(machine.id.clone())),
        )
    }

    /// Ask first (the confirm dialog names what is removed); the removal
    /// itself runs from [`MachineAction::ConfirmDecommission`].
    pub(super) fn decommission_menu_row(&self, theme: &Theme) -> Box<dyn Element> {
        mui::menu_row(
            theme,
            self.ui_font,
            self.view_id,
            self.hover("machines:menu:decommission"),
            Some(render_icon(AppIcon::Trash, theme.ui_red(), 14.0)),
            &crate::i18n::translate("settings.remote_actions.remove-dragent-from-this-machine", "Remove Dragent from this machine"),
            None,
            false,
            true,
            act(MachineAction::RequestDecommission),
        )
    }
}
