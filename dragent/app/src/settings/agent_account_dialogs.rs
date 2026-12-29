//! The Provider accounts page's Add account dialog. Signing in happens in
//! the workspace's guided sign-in dialog; removing is immediate.
use super::agent_account_detail::{accent_control, dir_field, input, labelled};
use super::agent_accounts::{provider_icon, AccountAction};
use super::{SettingsAction, SettingsView};
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{self as mui, Size, Variant};
use crate::theme::Theme;
use dragent_host::provider_accounts as pa;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex, ParentElement,
};
use warpui::platform::Cursor;
use warpui_core::elements::Hoverable;
use warpui_core::scene::{Border, CornerRadius, Radius};

const WIDTH: f32 = 448.0;

fn act(action: AccountAction) -> SettingsAction {
    SettingsAction::AgentAccount(action)
}

impl SettingsView {
    /// The pop-up over the Provider accounts page, if one is open.
    pub(super) fn render_account_dialog(
        &self,
        theme: &Theme,
        app: &warpui::AppContext,
    ) -> Option<Box<dyn Element>> {
        let add = self.agent_accounts.add.as_ref()?;
        let ui = self.ui_font;
        let editors = &self.agent_accounts.editors;
        let provider = add.provider.clone();

        // Provider: a select listing every provider that can hold accounts.
        let select = {
            let theme_c = *theme;
            let id = self.view_id;
            let name = pa::provider_name(&provider);
            let icon_provider = provider.clone();
            Hoverable::new(self.hover("accounts-add-provider"), move |state| {
                let border = if state.is_hovered() {
                    theme_c.border()
                } else {
                    theme_c.outline()
                };
                ConstrainedBox::new(
                    Container::new(
                        Flex::row()
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_spacing(8.0)
                            .with_child(provider_icon(&theme_c, &icon_provider, 14.0))
                            .with_child(
                                Expanded::new(
                                    1.0,
                                    mui::line(ui, name.clone(), 13.0, theme_c.main_text()),
                                )
                                .finish(),
                            )
                            .with_child(render_icon(AppIcon::ChevronDown, theme_c.sub_text(), 12.0))
                            .finish(),
                    )
                    .with_background_color(theme_c.surface_1())
                    .with_border(Border::all(1.0).with_border_color(border))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(mui::RADIUS_CONTROL)))
                    .with_padding_left(10.0)
                    .with_padding_right(10.0)
                    .finish(),
                )
                .with_height(mui::CONTROL_HEIGHT_SM + 2.0)
                .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(id, act(AccountAction::ToggleAddProvider))
            })
            .finish()
        };
        let menu = add.provider_open.then(|| {
            let rows = pa::PROVIDERS
                .iter()
                .map(|p| {
                    mui::menu_row(
                        theme,
                        ui,
                        self.view_id,
                        self.hover(&format!("accounts-add-provider-{p}")),
                        Some(provider_icon(theme, p, 14.0)),
                        &pa::provider_name(p),
                        None,
                        *p == provider,
                        false,
                        act(AccountAction::AddProvider(p.to_string())),
                    )
                })
                .collect();
            mui::menu_panel(theme, rows, WIDTH - 48.0)
        });
        let select = mui::with_menu(select, menu, false);

        let id_error = self.add_id_error(app);
        let id_help = match &id_error {
            Some(error) => Some((error.clone(), true)),
            None => Some((crate::i18n::translate("settings.agent-dialogs.id-help", "Internal key that threads and sessions use to find this account. Allowed: letters, digits, '-' and '_'."), false)),
        };
        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(14.0)
            .with_child(labelled(theme, ui, &crate::i18n::translate("settings.agent-dialogs.provider", "Provider"), select, None))
            .with_child(labelled(
                theme,
                ui,
                &crate::i18n::translate("settings.agent-dialogs.name", "Name"),
                input(theme, &editors.add_name),
                Some((
                    crate::i18n::translate("settings.agent_account_dialogs.name-shown-in-the-accounts-list-and-model-picker", "Name shown in the accounts list and model picker. You can skip it.")
                        .to_string(),
                    false,
                )),
            ))
            .with_child(labelled(
                theme,
                ui,
                &crate::i18n::translate("settings.agent_account_dialogs.account-id", "Account ID"),
                input(theme, &editors.add_id),
                id_help,
            ))
            .with_child(labelled(
                theme,
                ui,
                &crate::i18n::translate("settings.agent_account_dialogs.accent-color", "Accent color"),
                accent_control(
                    self,
                    theme,
                    "add",
                    add.accent.as_deref(),
                    AccountAction::AddAccent,
                ),
                Some((
                    crate::i18n::translate("settings.agent_account_dialogs.optional-tint-that-marks-this-account-s-icon-in", "Optional tint that marks this account's icon in the model picker.").to_string(),
                    false,
                )),
            ));
        if let Some((label, _, help)) = dir_field(&provider) {
            if self.agent_accounts.selected.is_none() {
                body = body.with_child(labelled(
                    theme,
                    ui,
                    label,
                    input(theme, &editors.add_dir),
                    Some((help.to_string(), false)),
                ));
            }
        }
        if let Some(error) = &add.error {
            body = body.with_child(mui::text(ui, error.clone(), 12.0, theme.ui_red()));
        }
        let footer = mui::dialog_footer(
            None,
            vec![
                mui::button(
                    theme,
                    ui,
                    self.view_id,
                    self.hover("accounts-add-cancel"),
                    None,
                    &crate::i18n::translate("settings.agent-dialogs.cancel", "Cancel"),
                    Variant::Secondary,
                    Size::Md,
                    true,
                    act(AccountAction::CloseAdd),
                ),
                mui::button(
                    theme,
                    ui,
                    self.view_id,
                    self.hover("accounts-add-confirm"),
                    None,
                    &if add.saving {
                        crate::i18n::translate("settings.integrations.adding", "Adding…")
                    } else {
                        crate::i18n::translate("settings.agent-dialogs.add-account", "Add account")
                    },
                    Variant::Primary,
                    Size::Md,
                    !add.saving,
                    act(AccountAction::ConfirmAdd),
                ),
            ],
        );
        let title = mui::dialog_title(
            theme,
            ui,
            AppIcon::User,
            &crate::i18n::translate("settings.agent_account_dialogs.add-account", "Add account"),
            Some(&crate::i18n::translate("settings.agent_account_dialogs.every-account-has-its-own-login-and-its-own-tab", "Every account has its own login and its own tab in the model picker.")),
        );
        Some(mui::dialog::<SettingsAction>(
            theme,
            ui,
            self.view_id,
            self.hover("accounts-add-x"),
            &self.agent_accounts.scroll,
            title,
            body.finish(),
            Some(footer),
            WIDTH,
            Some(act(AccountAction::CloseAdd)),
        ))
    }
}
