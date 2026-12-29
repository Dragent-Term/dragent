//! Drawing link cards: the hover card over a conversation, and the card of a
//! pull request a turn opened. Colours come from the theme, so cards follow
//! a theme change; a pull request's state takes the colours the code-review
//! screens use.

use warpui::color::ColorU;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, Image,
    MainAxisSize, ParentElement, Shrinkable, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::platform::Cursor;
use warpui_core::elements::MouseStateHandle;
use warpui_core::image_cache::CacheOption;
use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
use warpui_core::text_layout::ClipConfig;

use super::page::PageInfo;
use super::pull::{Checks, PullInfo, PullRef, PullState, RefKind};
use crate::chat::media::ImageSource;
use crate::chat::tab::image_sites;
use crate::icons::{render_icon, AppIcon};
use crate::terminal::view::actions::TerminalAction;
use crate::theme::{text_size, Theme};

/// How wide a hover card is.
pub const CARD_WIDTH: f32 = 320.0;
/// Transparent room on every side of a hover card, so the pointer crosses
/// from the link onto the card without leaving it.
pub const BRIDGE: f32 = 10.0;

fn tint(color: ColorU, a: u8) -> ColorU {
    ColorU { a, ..color }
}

fn word(
    text: impl Into<String>,
    font: FamilyId,
    size: f32,
    color: ColorU,
    semibold: bool,
) -> Box<dyn Element> {
    let mut look = Text::new(text.into(), font, text_size(size)).with_color(color);
    if semibold {
        look = look.with_style(Properties {
            weight: Weight::Semibold,
            ..Default::default()
        });
    }
    look.finish()
}

/// One line, cut off rather than wrapped.
fn one_line(
    text: impl Into<String>,
    font: FamilyId,
    size: f32,
    color: ColorU,
    semibold: bool,
) -> Box<dyn Element> {
    let mut look = Text::new(text.into(), font, text_size(size))
        .with_color(color)
        .soft_wrap(false)
        .with_clip(ClipConfig::ellipsis());
    if semibold {
        look = look.with_style(Properties {
            weight: Weight::Semibold,
            ..Default::default()
        });
    }
    look.finish()
}

/// The chrome every hover card shares.
fn shell(theme: &Theme, child: Box<dyn Element>) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(
            Container::new(child)
                .with_padding_left(12.0)
                .with_padding_right(12.0)
                .with_padding_top(10.0)
                .with_padding_bottom(10.0)
                .finish(),
        )
        .with_background_color(theme.sidebar_menu_background())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .with_drop_shadow(DropShadow {
            color: theme.popover_shadow(),
            offset: warpui::geometry::vector::vec2f(0.0, 4.0),
            blur_radius: 16.0,
            spread_radius: 0.0,
        })
        .finish(),
    )
    .with_width(CARD_WIDTH)
    .finish()
}

/// A pull request's state colour, as the review screens draw it.
pub fn state_color(theme: &Theme, state: PullState) -> ColorU {
    match state {
        PullState::Merged => theme.accent,
        PullState::Closed => theme.ui_red(),
        PullState::Draft => theme.sub_text(),
        PullState::Open => theme.ui_green(),
    }
}

fn state_pill(theme: &Theme, state: PullState, ui: FamilyId) -> Box<dyn Element> {
    let color = state_color(theme, state);
    Container::new(word(state.label(), ui, 11.0, color, true))
        .with_background_color(tint(color, 26))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .with_padding_left(8.0)
        .with_padding_right(8.0)
        .with_padding_top(3.0)
        .with_padding_bottom(3.0)
        .finish()
}

fn tally(
    additions: Option<u32>,
    deletions: Option<u32>,
    mono: FamilyId,
    theme: &Theme,
) -> Option<Box<dyn Element>> {
    if additions.is_none() && deletions.is_none() {
        return None;
    }
    Some(
        Flex::row()
            .with_spacing(4.0)
            .with_child(word(
                format!("+{}", additions.unwrap_or(0)),
                mono,
                12.0,
                theme.ui_green(),
                false,
            ))
            .with_child(word(
                format!("−{}", deletions.unwrap_or(0)),
                mono,
                12.0,
                theme.ui_red(),
                false,
            ))
            .finish(),
    )
}

fn checks_row(checks: &Checks, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    let tr = |k: &str, en: &str| crate::i18n::translate(k, en);
    let trf =
        |k: &str, en: &str, n: u32| crate::i18n::translate_fmt(k, en, &[("count", &n.to_string())]);
    let (icon, color, label) = if checks.failed > 0 {
        let n = checks.failed;
        (
            AppIcon::CircleX,
            theme.ui_red(),
            if n == 1 {
                trf(
                    "chat.link-card.checks-failing-one",
                    "{count} check failing",
                    n,
                )
            } else {
                trf(
                    "chat.link-card.checks-failing-other",
                    "{count} checks failing",
                    n,
                )
            },
        )
    } else if checks.running > 0 {
        let n = checks.running;
        (
            AppIcon::Clock,
            theme.sub_text(),
            if n == 1 {
                trf(
                    "chat.link-card.checks-running-one",
                    "{count} check running",
                    n,
                )
            } else {
                trf(
                    "chat.link-card.checks-running-other",
                    "{count} checks running",
                    n,
                )
            },
        )
    } else if checks.passed > 0 {
        (
            AppIcon::CircleCheck,
            theme.ui_green(),
            tr("chat.link-card.checks-passing", "Checks passing"),
        )
    } else {
        (
            AppIcon::CircleCheck,
            theme.sub_text(),
            tr("chat.link-card.checks-none", "No checks"),
        )
    };
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(5.0)
        .with_child(render_icon(icon, color, 12.0))
        .with_child(word(label, ui, 12.0, theme.sub_text(), false))
        .finish()
}

/// "5m ago", "3h ago", "2d ago"; older, a date.
fn time_word(created_at: &str) -> String {
    let Ok(at) = chrono::DateTime::parse_from_rfc3339(created_at) else {
        return created_at.chars().take(10).collect();
    };
    let seconds = (chrono::Utc::now() - at.with_timezone(&chrono::Utc)).num_seconds();
    if seconds < 0 {
        return created_at.chars().take(10).collect();
    }
    let trf = |key: &str, english: &str, n: i64| {
        crate::i18n::translate_fmt(key, english, &[("count", &n.to_string())])
    };
    let minutes = seconds / 60;
    if minutes < 60 {
        trf("chat.link-card.minutes-ago", "{count}m ago", minutes.max(1))
    } else if minutes < 60 * 48 {
        trf("chat.link-card.hours-ago", "{count}h ago", minutes / 60)
    } else if minutes < 60 * 24 * 30 {
        trf(
            "chat.link-card.days-ago",
            "{count}d ago",
            minutes / (60 * 24),
        )
    } else {
        at.format("%b %-d, %Y").to_string()
    }
}

fn meta_row(icon: AppIcon, text: String, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(5.0)
        .with_child(render_icon(icon, theme.sub_text(), 11.0))
        .with_child(
            Shrinkable::new(1.0, one_line(text, ui, 12.0, theme.sub_text(), false)).finish(),
        )
        .finish()
}

/// A pull request's or issue's hover card: state, title, repository,
/// author, time, checks and line counts.
pub fn pull_hover_card(
    reference: &PullRef,
    info: &PullInfo,
    theme: &Theme,
    ui: FamilyId,
    mono: FamilyId,
) -> Box<dyn Element> {
    let color = state_color(theme, info.state);
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(6.0);
    column = column.with_child(
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(AppIcon::PullRequest, color, 14.0))
            .with_child(word(
                format!("#{}", info.number),
                ui,
                13.0,
                theme.main_text(),
                true,
            ))
            .with_child(Expanded::new(1.0, Flex::row().finish()).finish())
            .with_child(state_pill(theme, info.state, ui))
            .finish(),
    );
    if !info.title.is_empty() {
        column = column.with_child(word(info.title.clone(), ui, 13.5, theme.main_text(), true));
    }
    column = column.with_child(meta_row(AppIcon::FolderGit, reference.slug(), theme, ui));
    if !info.author.is_empty() {
        column = column.with_child(meta_row(AppIcon::User, info.author.clone(), theme, ui));
    }
    if !info.created_at.is_empty() {
        column = column.with_child(meta_row(
            AppIcon::Clock,
            time_word(&info.created_at),
            theme,
            ui,
        ));
    }
    if let Some(checks) = &info.checks {
        column = column.with_child(checks_row(checks, theme, ui));
    }
    let mut footer = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0);
    if !info.head_ref.is_empty() {
        let branches = if info.base_ref.is_empty() {
            info.head_ref.clone()
        } else {
            format!("{} → {}", info.head_ref, info.base_ref)
        };
        footer = footer
            .with_child(render_icon(AppIcon::GitBranch, theme.sub_text(), 11.0))
            .with_child(
                Shrinkable::new(1.0, one_line(branches, mono, 11.5, theme.sub_text(), false))
                    .finish(),
            );
    }
    if let Some(tally) = tally(info.additions, info.deletions, mono, theme) {
        footer = footer.with_child(tally);
    }
    column = column.with_child(footer.finish());
    shell(theme, column.finish())
}

/// The card while its pull request is being read.
pub fn loading_card(theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    shell(
        theme,
        word(
            crate::i18n::translate("chat.link-card.loading", "Loading…"),
            ui,
            12.0,
            theme.sub_text(),
            false,
        ),
    )
}

fn site_icon(info: &PageInfo, theme: &Theme) -> Box<dyn Element> {
    // A site's own icon is a picture like any other: only with permission.
    if image_sites::allowed(&info.site) {
        let scheme = info.final_url.split("://").next().unwrap_or("https");
        let source = ImageSource::web(format!("{scheme}://{}/favicon.ico", info.site));
        return ConstrainedBox::new(
            Image::new(source.asset_source(), CacheOption::BySize)
                .contain()
                .finish(),
        )
        .with_width(16.0)
        .with_height(16.0)
        .finish();
    }
    render_icon(AppIcon::Globe, theme.sub_text(), 14.0)
}

fn page_picture(info: &PageInfo) -> Option<Box<dyn Element>> {
    let image = info.image.as_ref()?;
    let site = ImageSource::web(image).web_site()?;
    if !image_sites::allowed(&site) {
        return None;
    }
    let source = ImageSource::web(image.clone());
    Some(
        ConstrainedBox::new(
            Image::new(source.asset_source(), CacheOption::BySize)
                .cover()
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .finish(),
        )
        .with_width(CARD_WIDTH - 24.0)
        .with_height(128.0)
        .finish(),
    )
}

/// A web page's hover card: site icon, title, description, picture.
pub fn page_card(info: &PageInfo, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(5.0);
    column = column.with_child(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(site_icon(info, theme))
            .with_child(
                Shrinkable::new(
                    1.0,
                    one_line(info.site.clone(), ui, 11.5, theme.sub_text(), false),
                )
                .finish(),
            )
            .finish(),
    );
    if !info.title.is_empty() {
        column = column.with_child(word(info.title.clone(), ui, 13.5, theme.main_text(), true));
    }
    if !info.description.is_empty() {
        column = column.with_child(word(
            info.description.clone(),
            ui,
            12.0,
            theme.sub_text(),
            false,
        ));
    }
    if let Some(picture) = page_picture(info) {
        column = column.with_child(Container::new(picture).with_padding_top(3.0).finish());
    }
    shell(theme, column.finish())
}

/// The card of a pull request a turn opened, drawn under its reply: title,
/// state, branch, lines and an Open button. `info` is known a moment later.
pub fn pull_card(
    reference: &PullRef,
    info: Option<&PullInfo>,
    theme: &Theme,
    ui: FamilyId,
    mono: FamilyId,
    mouse: MouseStateHandle,
) -> Box<dyn Element> {
    let color = info.map_or(theme.sub_text(), |info| state_color(theme, info.state));
    let title = info
        .map(|info| info.title.clone())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| crate::i18n::translate("chat.link-card.opened", "Pull request opened"));
    let mut meta = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(word(format!("#{}", reference.number), ui, 11.5, color, true))
        .with_child(one_line(
            reference.slug(),
            ui,
            11.5,
            theme.sub_text(),
            false,
        ));
    if let Some(info) = info {
        if !info.head_ref.is_empty() {
            let branches = if info.base_ref.is_empty() {
                info.head_ref.clone()
            } else {
                format!("{} → {}", info.head_ref, info.base_ref)
            };
            meta = meta
                .with_child(render_icon(AppIcon::GitBranch, theme.sub_text(), 11.0))
                .with_child(
                    Shrinkable::new(1.0, one_line(branches, mono, 11.5, theme.sub_text(), false))
                        .finish(),
                );
        }
        if let Some(tally) = tally(info.additions, info.deletions, mono, theme) {
            meta = meta.with_child(tally);
        }
    }
    let text_column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(3.0)
        .with_child(one_line(title, ui, 13.0, theme.main_text(), true))
        .with_child(meta.finish());
    let button = {
        let url = reference.url.clone();
        let pill = Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(4.0)
                .with_child(render_icon(AppIcon::ExternalLink, theme.accent, 11.0))
                .with_child(word(
                    crate::i18n::translate("chat.link-card.open", "Open"),
                    ui,
                    12.0,
                    theme.accent,
                    true,
                ))
                .finish(),
        )
        .with_background_color(tint(theme.accent, 28))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .with_padding_left(8.0)
        .with_padding_right(8.0)
        .with_padding_top(4.0)
        .with_padding_bottom(4.0)
        .finish();
        Hoverable::new(mouse, move |_| pill)
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(TerminalAction::OpenLinkExternal { block_id: 0, url: url.clone() })
            })
            .finish()
    };
    let row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(render_icon(AppIcon::PullRequest, color, 18.0))
        .with_child(Expanded::new(1.0, text_column.finish()).finish())
        .with_child(button)
        .finish();
    Container::new(row)
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.card_edge()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(crate::theme::CARD_RADIUS)))
        .with_padding_left(12.0)
        .with_padding_right(12.0)
        .with_padding_top(9.0)
        .with_padding_bottom(9.0)
        .finish()
}

/// Where a hover card goes, in the root's coordinates: beside the pointer,
/// clamped inside the window, above the link when below would overflow.
/// `anchor`, `origin` and `window` are window coordinates; `card` is the
/// card's laid-out size.
pub fn place(
    anchor: (f32, f32),
    origin: (f32, f32),
    window: (f32, f32),
    card: (f32, f32),
) -> (f32, f32) {
    let rel_x = anchor.0 - origin.0;
    let rel_y = anchor.1 - origin.1;
    let room_right = (window.0 - origin.0 - card.0).max(0.0);
    let room_down = (window.1 - origin.1).max(0.0);
    let x = (rel_x - 12.0).clamp(0.0, room_right);
    let below = rel_y + 14.0;
    let y = if below + card.1 <= room_down {
        below
    } else {
        (rel_y - card.1 - 10.0).max(0.0)
    };
    (x, y)
}

/// Sample cards for `ui_preview`.
pub fn previews(theme: &Theme, ui: FamilyId, mono: FamilyId) -> Box<dyn Element> {
    let reference = PullRef {
        host: "github.com".into(),
        owner: "o".into(),
        repo: "r".into(),
        kind: RefKind::Pull,
        number: 123,
        url: "https://github.com/o/r/pull/123".into(),
    };
    let draft = PullInfo {
        kind: RefKind::Pull,
        number: 123,
        title: "Add the sign-in page".into(),
        state: PullState::Draft,
        author: "kim".into(),
        created_at: "2026-12-20T10:00:00Z".into(),
        head_ref: "feat/sign-in".into(),
        base_ref: "main".into(),
        additions: Some(214),
        deletions: Some(37),
        checks: Some(Checks {
            passed: 9,
            failed: 1,
            running: 0,
        }),
        url: reference.url.clone(),
    };
    let open = PullInfo {
        state: PullState::Open,
        ..draft.clone()
    };
    let page = PageInfo {
        url: "https://example.com/docs/page".into(),
        final_url: "https://example.com/docs/page".into(),
        site: "example.com".into(),
        title: "Getting started".into(),
        description: "Install the app, open a project, and send your first message.".into(),
        image: Some("https://example.com/cover.png".into()),
    };
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(12.0)
        .with_child(pull_card(&reference, Some(&open), theme, ui, mono, Default::default()))
        .with_child(pull_hover_card(&reference, &draft, theme, ui, mono))
        .with_child(page_card(&page, theme, ui))
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_opens_below_the_pointer_when_there_is_room() {
        assert_eq!(
            place((300.0, 200.0), (0.0, 0.0), (1000.0, 800.0), (320.0, 180.0)),
            (288.0, 214.0)
        );
    }

    #[test]
    fn a_card_opens_above_near_the_bottom() {
        assert_eq!(
            place((300.0, 700.0), (0.0, 0.0), (1000.0, 800.0), (320.0, 180.0)),
            (288.0, 510.0)
        );
    }

    #[test]
    fn a_card_stays_in_the_window_at_the_right_edge() {
        let (x, y) = place((980.0, 100.0), (0.0, 0.0), (1000.0, 800.0), (320.0, 180.0));
        assert_eq!(x, 680.0);
        assert_eq!(y, 114.0);
    }

    #[test]
    fn a_card_relative_to_a_pane_offset_stays_in_the_window() {
        // Pane starts 200px into the window: the pointer's window place
        // minus the pane's origin is where the card goes.
        let (x, y) = place(
            (250.0, 90.0),
            (200.0, 40.0),
            (1000.0, 800.0),
            (320.0, 180.0),
        );
        assert_eq!((x, y), (38.0, 64.0));
    }

    #[test]
    fn times_read_compactly() {
        assert!(time_word("2026-12-20T10:00:00Z").len() <= 12);
        assert_eq!(time_word("not a date"), "not a date");
    }
}
