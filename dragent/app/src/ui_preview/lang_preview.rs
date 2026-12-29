//! Language preview scenes: General settings, a chat conversation and the
//! workspace sidebar drawn in German, Japanese and Russian, light and dark,
//! so translated words can be looked at (and checked for overflow) without
//! running the app. Each scene switches the active language, then draws the
//! surface through its usual preview path.

use warpui::elements::Element;
use warpui::{AppContext, ViewContext};

use super::demo::{DemoScene, ThemedScreen};
use super::Preview;
use crate::settings::SettingsSection;
use crate::theme::Theme;

/// Which surface a language scene draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum LangSurface {
    /// Settings on its General section.
    Settings,
    /// The Agent chat tab with a finished conversation.
    ChatTab,
    /// The workspace window with its right sidebar.
    Sidebar,
    /// The rail's usage card with long names in it.
    UsageCard,
}

impl Preview {
    pub(super) fn prepare_lang(
        &mut self,
        surface: LangSurface,
        locale: &'static str,
        dark: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        crate::i18n::set_main_ui_language(locale);
        match surface {
            LangSurface::Settings => {
                if dark {
                    self.demo
                        .prepare(DemoScene::Settings(SettingsSection::General), ctx);
                } else {
                    self.demo.prepare(
                        DemoScene::SettingsAfter(SettingsSection::General, "lang_light"),
                        ctx,
                    );
                }
            }
            LangSurface::ChatTab => self.prepare_chat_tab("conversation", dark, ctx),
            LangSurface::UsageCard => {}
            LangSurface::Sidebar => {
                self.demo.prepare_themed_window(
                    ThemedScreen::Home,
                    if dark { "dark" } else { "light" },
                    ctx,
                );
            }
        }
    }

    pub(super) fn lang_preview(
        &self,
        surface: LangSurface,
        dark: bool,
        app: &AppContext,
    ) -> Box<dyn Element> {
        match surface {
            LangSurface::Settings => {
                self.demo
                    .render(DemoScene::Settings(SettingsSection::General), self, app)
            }
            LangSurface::ChatTab => self.chat_tab_preview("conversation", dark, app),
            LangSurface::UsageCard => crate::workspace::usage_card_long_preview(
                self.ui,
                &Theme::from_id(if dark { "dark" } else { "light" }),
                self.view_id,
            ),
            LangSurface::Sidebar => {
                let theme = Theme::from_id(if dark { "dark" } else { "light" });
                let content = self
                    .demo
                    .themed_window_content(ThemedScreen::Home, self.ui, &theme);
                crate::workspace::window_screens_preview(
                    self.ui,
                    &theme,
                    self.view_id,
                    &self.search,
                    ThemedScreen::Home.window(),
                    content,
                )
            }
        }
    }
}
