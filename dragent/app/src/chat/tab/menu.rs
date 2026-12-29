//! The menu a right click opens on a picture, a file or a link of the
//! conversation.

use std::path::{Path, PathBuf};

use warpui::elements::{
    Border, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, DropShadow, Element,
    Expanded, Flex, ParentElement, Radius, Text,
};
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{EventContext, ViewContext};
use warpui_core::clipboard::ClipboardContent;

use super::acts::Act;
use super::pictures::web_address;
use super::view::{in_background, ChatTabEvent, ChatTabView};
use super::welcome::{mouse, Look};
use super::whole_chat::Whole;
use crate::chat::chat_links::{chat_of, link_to};
use crate::chat::link_cards;
use crate::chat::media;
use crate::chat::words as chat_words;
use crate::icons::{render_icon, AppIcon};
use crate::theme::type_scale;
use crate::workspace::panel_nav::{menu_row, menu_separator};

/// What was clicked.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuOn {
    Picture(PathBuf),
    /// Video or audio.
    Media(PathBuf),
    /// A file, as written: maybe with the line it is about.
    File(String),
    /// A web page, another chat, an email address.
    Link(String),
    /// An answer, by the reply's id: its turn and the chat.
    Reply(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuItem {
    /// As a left click does.
    Open,
    OpenInEditor,
    /// In the browser, or the program the system has for it.
    OpenOutside,
    CopyPicture,
    CopyPath,
    CopyLink,
    SaveAs,
    ShowInFolder,
    CopyTurn,
    CopyChat,
    SaveChat,
    CopyChatLink,
}

pub struct Menu {
    on: MenuOn,
    /// Where the pointer was, in the window.
    at: Vector2F,
}

/// Which of them, in groups. `here`: it is a file on this computer.
fn items(on: &MenuOn, here: bool) -> Vec<Vec<MenuItem>> {
    use MenuItem::*;
    let web = |path: &Path| web_address(path).is_some();
    let mut groups = match on {
        MenuOn::Picture(path) if web(path) => {
            vec![
                vec![Open, OpenOutside],
                vec![CopyPicture, CopyLink],
                vec![SaveAs],
            ]
        }
        MenuOn::Picture(_) => vec![
            vec![Open, OpenInEditor, OpenOutside],
            vec![CopyPicture, CopyPath],
            vec![SaveAs, ShowInFolder],
        ],
        MenuOn::Media(path) if web(path) => vec![vec![OpenOutside], vec![CopyLink]],
        MenuOn::Media(_) => vec![
            vec![OpenOutside],
            vec![CopyPath],
            vec![SaveAs, ShowInFolder],
        ],
        MenuOn::File(_) => vec![
            vec![OpenInEditor, OpenOutside],
            vec![CopyPath],
            vec![SaveAs, ShowInFolder],
        ],
        MenuOn::Link(_) => vec![vec![Open], vec![CopyLink]],
        MenuOn::Reply(_) => vec![vec![CopyTurn, CopyChat], vec![SaveChat], vec![CopyChatLink]],
    };
    let from_disk = matches!(on, MenuOn::Media(_) | MenuOn::File(_));
    for group in &mut groups {
        group.retain(|item| match item {
            ShowInFolder => here,
            // A web page opens in the browser wherever this runs.
            OpenOutside => {
                here || matches!(on, MenuOn::Picture(path) | MenuOn::Media(path) if web(path))
            }
            SaveAs => !from_disk || here,
            _ => true,
        });
    }
    groups.retain(|group| !group.is_empty());
    groups
}

impl MenuItem {
    fn label(self, on: &MenuOn) -> String {
        use crate::i18n::translate;
        match self {
            MenuItem::Open => translate("chat.menu.open", "Open"),
            MenuItem::OpenInEditor => translate("chat.menu.editor", "Open in editor"),
            MenuItem::OpenOutside => match on {
                MenuOn::Picture(path) | MenuOn::Media(path) if web_address(path).is_some() => {
                    translate("chat.menu.browser", "Open in browser")
                }
                _ => translate("chat.menu.default-app", "Open in default app"),
            },
            MenuItem::CopyPicture => translate("chat.menu.copy-picture", "Copy picture"),
            MenuItem::CopyPath => translate("chat.menu.copy-path", "Copy path"),
            MenuItem::CopyLink => translate("chat.menu.copy-link", "Copy link"),
            MenuItem::SaveAs => translate("chat.menu.save-as", "Save as…"),
            MenuItem::ShowInFolder => translate("chat.menu.show-in-folder", "Show in folder"),
            MenuItem::CopyTurn => translate("chat.menu.copy-turn", "Copy question and answer"),
            MenuItem::CopyChat => translate("chat.menu.copy-chat", "Copy the whole chat"),
            MenuItem::SaveChat => translate("chat.menu.save-chat", "Save the chat as a file…"),
            MenuItem::CopyChatLink => {
                translate("chat.menu.copy-chat-link", "Copy link to this chat")
            }
        }
    }

    fn icon(self) -> AppIcon {
        match self {
            MenuItem::Open => AppIcon::Eye,
            MenuItem::OpenInEditor => AppIcon::Edit,
            MenuItem::OpenOutside => AppIcon::ExternalLink,
            MenuItem::CopyPicture | MenuItem::CopyPath | MenuItem::CopyLink => AppIcon::Copy,
            MenuItem::CopyTurn | MenuItem::CopyChat => AppIcon::Copy,
            MenuItem::CopyChatLink => AppIcon::Asset("icons/link.svg"),
            MenuItem::SaveChat => AppIcon::Asset("icons/download.svg"),
            MenuItem::SaveAs => AppIcon::Asset("icons/download.svg"),
            MenuItem::ShowInFolder => AppIcon::Folder,
        }
    }
}

impl ChatTabView {
    /// What `target`, a link of a reply, is.
    pub(super) fn link_menu(&mut self, target: &str, at: Vector2F, ctx: &mut ViewContext<Self>) {
        let away =
            target.contains("://") || target.starts_with("mailto:") || chat_of(target).is_some();
        let on = if away {
            MenuOn::Link(target.to_string())
        } else {
            MenuOn::File(target.to_string())
        };
        self.open_menu(on, at, ctx);
    }

    pub(super) fn open_menu(&mut self, on: MenuOn, at: Vector2F, ctx: &mut ViewContext<Self>) {
        // Someone the chat is shared with has none of its files.
        if self.is_share_guest() {
            return;
        }
        self.links.clear_hover();
        self.links.set_window(super::picture_host::viewport(ctx));
        self.menu = Some(Menu { on, at });
        ctx.notify();
    }

    pub(super) fn close_menu(&mut self, ctx: &mut ViewContext<Self>) {
        self.menu = None;
        ctx.notify();
    }

    /// The file on this computer that `on` is.
    fn file_of(&self, on: &MenuOn) -> Option<PathBuf> {
        let path = match on {
            MenuOn::Picture(path) | MenuOn::Media(path) => {
                self.pictures.source(path).resolved_path()?
            }
            MenuOn::File(target) => self.path_of(target),
            MenuOn::Link(_) | MenuOn::Reply(_) => return None,
        };
        (!cfg!(target_family = "wasm") && !crate::remote_fs::is_remote(&path)).then_some(path)
    }

    pub(super) fn pick_from_menu(&mut self, item: MenuItem, ctx: &mut ViewContext<Self>) {
        let Some(Menu { on, .. }) = self.menu.take() else {
            return;
        };
        ctx.notify();
        if let MenuOn::Reply(id) = &on {
            return self.pick_for_reply(item, id, ctx);
        }
        let file = self.file_of(&on);
        match (item, on) {
            (MenuItem::Open, MenuOn::Picture(path)) => {
                let all = vec![path];
                self.act(Act::OpenPicture { all, at: 0 }, ctx);
            }
            (
                MenuItem::Open | MenuItem::OpenInEditor,
                MenuOn::File(target) | MenuOn::Link(target),
            ) => self.open_target(&target, ctx),
            (
                MenuItem::Open | MenuItem::OpenInEditor,
                MenuOn::Picture(path) | MenuOn::Media(path),
            ) => {
                let path = self.pictures.source(&path).resolved_path().unwrap_or(path);
                ctx.emit(ChatTabEvent::OpenFile {
                    path,
                    line: None,
                    column: None,
                });
            }
            (MenuItem::OpenOutside, on) => match (&on, file) {
                (MenuOn::Picture(path) | MenuOn::Media(path), _) if web_address(path).is_some() => {
                    let url = web_address(path).unwrap_or_default().to_string();
                    ctx.emit(ChatTabEvent::OpenLink(url));
                }
                (_, Some(file)) => ctx.open_file_path(&file),
                _ => {}
            },
            (MenuItem::ShowInFolder, _) => {
                if let Some(file) = file {
                    ctx.open_file_path_in_explorer(&file);
                }
            }
            (MenuItem::CopyPicture, MenuOn::Picture(path)) => {
                let source = self.pictures.source(&path);
                in_background(
                    ctx,
                    move || media::prepare_clipboard_image(&source),
                    |view, content, ctx| match content {
                        Ok(content) => {
                            ctx.clipboard().write(content);
                            view.show_toast(ctx);
                        }
                        Err(why) => view.say(why, ctx),
                    },
                );
            }
            (MenuItem::CopyPath | MenuItem::CopyLink | MenuItem::CopyPicture, on) => {
                let text = match &on {
                    MenuOn::Picture(path) | MenuOn::Media(path) => {
                        media::copy_path_text(&self.pictures.source(path))
                            .unwrap_or_else(|| path.display().to_string())
                    }
                    MenuOn::File(target) => self.path_of(target).display().to_string(),
                    MenuOn::Link(target) => target.clone(),
                    MenuOn::Reply(_) => return,
                };
                ctx.clipboard().write(ClipboardContent::plain_text(text));
                self.show_toast(ctx);
            }
            (MenuItem::SaveAs, MenuOn::Picture(path)) => {
                let source = self.pictures.source(&path);
                let name = source.display_name();
                self.save_as(name, move |to| media::save_image_copy(&source, to), ctx);
            }
            (MenuItem::SaveAs, _) => {
                let Some(file) = file else { return };
                let name = file
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let copy = move |to: &Path| {
                    std::fs::copy(&file, to).map(|_| ()).map_err(|_| {
                        crate::i18n::translate_fmt(
                            "chat.menu.not-saved",
                            "Couldn’t save it to {path}",
                            &[("path", &to.display().to_string())],
                        )
                    })
                };
                self.save_as(name, copy, ctx);
            }
            // What is offered on a reply was done above.
            _ => {}
        }
    }

    fn pick_for_reply(&mut self, item: MenuItem, id: &str, ctx: &mut ViewContext<Self>) {
        let (rows, agent) = (self.chat.shown().rows(), self.chat.agent_name());
        let text = match item {
            MenuItem::SaveChat => return self.whole_chat(Whole::Save, ctx),
            MenuItem::CopyTurn => chat_words::of(chat_words::turn_of(rows, id), &agent),
            MenuItem::CopyChat => return self.whole_chat(Whole::Copy, ctx),
            MenuItem::CopyChatLink => match self.chat.id() {
                Some(chat) => link_to(chat),
                None => return,
            },
            _ => return,
        };
        ctx.clipboard().write(ClipboardContent::plain_text(text));
        self.show_toast(ctx);
    }

    fn save_as(
        &mut self,
        name: String,
        save: impl FnOnce(&Path) -> Result<(), String> + Send + Sync + 'static,
        ctx: &mut ViewContext<Self>,
    ) {
        let config =
            warpui_core::platform::SaveFilePickerConfiguration::new().with_default_filename(name);
        ctx.open_save_file_picker(
            move |chosen, _, ctx| {
                let Some(chosen) = chosen else { return };
                in_background(
                    ctx,
                    move || save(Path::new(&chosen)),
                    |view: &mut Self, saved, ctx| {
                        if let Err(why) = saved {
                            view.say(why, ctx);
                        }
                    },
                );
            },
            config,
        );
    }

    /// `root` with the open menu over it.
    pub(super) fn with_menu(&self, root: Box<dyn Element>, look: &Look<'_>) -> Box<dyn Element> {
        let Some(menu) = &self.menu else {
            return root;
        };
        let theme = look.theme;
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (index, group) in items(&menu.on, self.file_of(&menu.on).is_some())
            .into_iter()
            .enumerate()
        {
            if index > 0 {
                column = column.with_child(menu_separator(&theme));
            }
            for item in group {
                let label = Text::new(item.label(&menu.on), look.ui, type_scale::small())
                    .with_color(theme.main_text())
                    .soft_wrap(false)
                    .finish();
                let tell = look.tell.clone();
                column = column.with_child(menu_row(
                    &theme,
                    Expanded::new(1.0, label).finish(),
                    render_icon(item.icon(), theme.sub_text(), 13.0),
                    false,
                    mouse(look, &format!("menu:{item:?}")),
                    move |_| tell.act(Act::MenuPick(item)),
                ));
            }
        }
        let card = Container::new(column.finish())
            .with_uniform_padding(3.0)
            .with_background_color(theme.sidebar_menu_background())
            .with_border(Border::all(1.0).with_border_color(theme.border()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
            .with_drop_shadow(DropShadow {
                color: theme.shadow(90),
                offset: vec2f(0.0, 3.0),
                blur_radius: 14.0,
                spread_radius: 0.0,
            })
            .finish();
        let card = ConstrainedBox::new(card)
            .with_width(crate::theme::scaled(210.0))
            .finish();
        let tell = look.tell.clone();
        let close = move |_: &mut EventContext| tell.act(Act::MenuClose);
        link_cards::menu_over(root, card, menu.at, self.links.window(), Box::new(close))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_can_be_done_with_it_is_offered() {
        use MenuItem::*;
        let all = |on: MenuOn, here| items(&on, here).concat();
        let picture = || MenuOn::Picture("/a/shot.png".into());
        assert_eq!(
            all(picture(), true),
            [
                Open,
                OpenInEditor,
                OpenOutside,
                CopyPicture,
                CopyPath,
                SaveAs,
                ShowInFolder
            ]
        );
        // On another machine there is no folder here to show it in.
        assert_eq!(
            all(picture(), false),
            [Open, OpenInEditor, CopyPicture, CopyPath, SaveAs]
        );
        let web = MenuOn::Picture("https://example.com/a.png".into());
        assert_eq!(
            all(web, false),
            [Open, OpenOutside, CopyPicture, CopyLink, SaveAs]
        );
        assert_eq!(all(MenuOn::Media("/a/clip.mp4".into()), false), [CopyPath]);
        assert_eq!(
            all(MenuOn::File("a.rs:4".into()), false),
            [OpenInEditor, CopyPath]
        );
        assert_eq!(
            all(MenuOn::Reply("1".into()), false),
            [CopyTurn, CopyChat, SaveChat, CopyChatLink]
        );
        assert_eq!(
            all(MenuOn::Link("https://example.com".into()), false),
            [Open, CopyLink]
        );
    }
}
