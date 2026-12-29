//! Outside services the agent can't use until the person signs in to them:
//! said over the message box, with the way in.

use dragent_host::chat::ChatRequest;
use warpui::elements::{
    Border, Container, CornerRadius, CrossAxisAlignment, Element, Expanded, Flex, MainAxisSize,
    ParentElement, Radius,
};
use warpui::ViewContext;

use super::pinned::{small, words};
use super::view::{ChatTabEvent, ChatTabView};
use super::welcome::{button, Look};
use super::acts::Act;
use crate::chat::actions::ChatAction;
use crate::chat::layout::first_line;
use crate::icons::{render_icon, AppIcon};
use crate::theme::type_scale;

/// More than this are not all shown at once.
const MOST: usize = 3;

/// "linear" is written "Linear", and "plugin:acme:linear" too.
fn shown(service: &str) -> String {
    let service = first_line(service.rsplit(':').find(|part| !part.is_empty()).unwrap_or(service), 60);
    let mut letters = service.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

fn line(look: &Look<'_>, service: &str, opening: bool) -> Box<dyn Element> {
    let theme = look.theme;
    let name = shown(service);
    let says = crate::i18n::translate_fmt("chat.sign-in.needs", "{service} needs you to sign in", &[("service", &name)]);
    let begin = if opening {
        words(look, crate::i18n::translate("chat.sign-in.opening", "Opening…"), type_scale::small(), theme.sub_text())
    } else {
        let act = Act::Row(ChatAction::SignIn(service.to_string()));
        button(look, &format!("sign-in:{service}"), crate::i18n::translate("chat.sign-in.begin", "Sign in"), true, act)
    };
    let hide = crate::i18n::translate("chat.sign-in.hide", "Don’t show again in this project");
    Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(render_icon(AppIcon::Lock, theme.sub_text(), 13.0))
        .with_child(Expanded::new(1.0, words(look, says, type_scale::body(), theme.main_text())).finish())
        .with_child(begin)
        .with_child(small(look, &format!("sign-in-hide:{service}"), AppIcon::XClose, hide, ChatAction::HideSignIn(service.to_string())))
        .finish()
}

/// The card; `None` when nothing waits for a sign-in.
pub(super) fn card(look: &Look<'_>, services: &[&String], opening: Option<&String>) -> Option<Box<dyn Element>> {
    if services.is_empty() {
        return None;
    }
    let theme = look.theme;
    let mut body = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_spacing(6.0);
    for service in services.iter().take(MOST) {
        body = body.with_child(line(look, service, opening == Some(*service)));
    }
    Some(
        Container::new(body.finish())
            .with_horizontal_padding(12.0)
            .with_vertical_padding(7.0)
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.card_edge()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(crate::theme::CARD_RADIUS)))
            .finish(),
    )
}

impl ChatTabView {
    /// The services to say this of. Not on another computer: the page would
    /// send the person back to the wrong one.
    pub(super) fn sign_ins(&self) -> Vec<&String> {
        let Some(chat) = self.chat.chat() else { return Vec::new() };
        if crate::remote_fs::is_remote(&chat.folder) {
            return Vec::new();
        }
        let hidden = self.hidden_sign_ins();
        chat.sign_ins.iter().filter(|service| !hidden.contains(service)).collect()
    }

    pub(super) fn begin_sign_in(&mut self, service: String) {
        if let Some(chat) = self.chat.id() {
            self.signing_in = Some(service.clone());
            self.link.ask(ChatRequest::SignIn { chat, service });
        }
    }

    /// The page to sign in on, or why there is none.
    pub(super) fn sign_in_page(&mut self, page: Result<String, String>, ctx: &mut ViewContext<Self>) {
        self.signing_in = None;
        match page {
            Ok(url) => ctx.emit(ChatTabEvent::OpenLink(url)),
            Err(why) => self.notice = Some(why),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::shown;

    #[test]
    fn a_service_reads_as_a_name() {
        assert_eq!(shown("linear"), "Linear");
        assert_eq!(shown("GitHub"), "GitHub");
        assert_eq!(shown(""), "");
    }
}
