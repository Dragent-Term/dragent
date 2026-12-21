//! A two-panel setup screen, using Dragent's theme and Stellar artwork.

use warpui::color::ColorU;
use warpui::elements::{
    Align, Border, ChildView, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty,
    Expanded, Flex, Image, MainAxisSize, ParentElement, Shrinkable, Stack, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::{EntityId, ViewHandle};
use warpui_core::assets::asset_cache::AssetSource;
use warpui_core::elements::{Clipped, Hoverable, MouseStateHandle};
use warpui_core::image_cache::CacheOption;
use warpui_core::scene::{CornerRadius, Radius};

use crate::theme::Theme;
use crate::workspace::InputEditor;

use super::browser_auth_view::render_browser_auth_view;
use super::chrome::render_logo;
use super::git_provider::GitProvider;
use super::onboarding_flow::{GitCliState, OnboardingAction};

pub struct ChecklistViewState<'a> {
    pub account_connected: bool,
    pub browser_auth_active: bool,
    pub auth_error: Option<&'a str>,
    pub sign_in_code: Option<String>,
    pub provider: GitProvider,
    pub git: &'a GitCliState,
    pub token_editor: Option<&'a ViewHandle<InputEditor>>,
    pub token_status: Option<&'a str>,
    pub token_busy: bool,
}

pub fn render_checklist(
    theme: &Theme,
    font: FamilyId,
    flow_id: EntityId,
    state: ChecklistViewState<'_>,
    hover_for: impl Fn(&str) -> MouseStateHandle,
    back_hover: MouseStateHandle,
    finish_hover: MouseStateHandle,
) -> Box<dyn Element> {
    let ready =
        u8::from(state.account_connected) + u8::from(matches!(state.git, GitCliState::Connected));
    Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(Expanded::new(0.9, story_panel(theme, font, ready)).finish())
        .with_child(
            Expanded::new(
                1.3,
                setup_panel(
                    theme,
                    font,
                    flow_id,
                    &state,
                    &hover_for,
                    back_hover,
                    finish_hover,
                ),
            )
            .finish(),
        )
        .finish()
}

fn story_panel(theme: &Theme, font: FamilyId, ready: u8) -> Box<dyn Element> {
    let image = Image::new(
        AssetSource::Bundled {
            path: "dragent/stellar_bg.jpg",
        },
        CacheOption::Original,
    )
    .cover()
    .finish();
    let tint = Container::new(Empty::new().finish())
        .with_background_color(ColorU::new(
            theme.background.r,
            theme.background.g,
            theme.background.b,
            170,
        ))
        .finish();
    let content = Container::new(
        Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_child(render_logo(52.0))
            .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
            .with_child(label("Everything", font, 35.0, theme.foreground))
            .with_child(label("starts here.", font, 35.0, theme.foreground))
            .with_child(
                Container::new(label(
                    "Connect the essentials, then make this workspace yours.",
                    font,
                    14.0,
                    theme.sub_text(),
                ))
                .with_padding_top(14.0)
                .finish(),
            )
            .with_child(
                Container::new(label(
                    &format!("0{ready} / 02  CONNECTIONS · OPTIONAL"),
                    font,
                    11.0,
                    theme.accent,
                ))
                .with_padding_top(44.0)
                .finish(),
            )
            .finish(),
    )
    .with_padding_left(52.0)
    .with_padding_right(40.0)
    .with_padding_top(52.0)
    .with_padding_bottom(50.0)
    .finish();
    Container::new(
        Clipped::new(
            Stack::new()
                .with_child(image)
                .with_child(tint)
                .with_child(content)
                .finish(),
        )
        .finish(),
    )
    .with_background_color(theme.solid_bg())
    .with_border(Border::right(1.0).with_border_color(theme.outline()))
    .finish()
}

#[allow(clippy::too_many_arguments)]
fn setup_panel(
    theme: &Theme,
    font: FamilyId,
    flow_id: EntityId,
    state: &ChecklistViewState<'_>,
    hover_for: &impl Fn(&str) -> MouseStateHandle,
    back_hover: MouseStateHandle,
    finish_hover: MouseStateHandle,
) -> Box<dyn Element> {
    let header = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(8.0)
        .with_child(label("SETUP", font, 11.0, theme.accent))
        .with_child(strong("Ready your workspace", font, 26.0, theme.foreground))
        .with_child(label(
            "Connect what you need. Everything here is optional.",
            font,
            13.0,
            theme.sub_text(),
        ))
        .finish();

    let footer = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(action_button(
            theme,
            font,
            flow_id,
            back_hover,
            "← Back",
            OnboardingAction::Back,
            false,
        ))
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
        .with_child(action_button(
            theme,
            font,
            flow_id,
            finish_hover,
            "Open Dragent  →",
            OnboardingAction::Finish,
            true,
        ))
        .finish();

    let content = Flex::column()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(16.0)
        .with_child(header)
        .with_child(account_card(theme, font, flow_id, state, hover_for))
        .with_child(provider_card(theme, font, flow_id, state, hover_for))
        .with_child(
            Container::new(label(
                "You can connect GitHub or GitLab later in Settings → Integrations.",
                font,
                12.0,
                theme.sub_text(),
            ))
            .with_padding_left(2.0)
            .finish(),
        )
        .with_child(Container::new(footer).with_padding_top(6.0).finish())
        .finish();

    Container::new(Align::new(ConstrainedBox::new(content).with_max_width(560.0).finish()).finish())
        .with_background_color(theme.solid_bg())
        .with_padding_left(40.0)
        .with_padding_right(40.0)
        .with_padding_top(40.0)
        .with_padding_bottom(40.0)
        .finish()
}

fn account_card(
    theme: &Theme,
    font: FamilyId,
    flow_id: EntityId,
    state: &ChecklistViewState<'_>,
    hover_for: &impl Fn(&str) -> MouseStateHandle,
) -> Box<dyn Element> {
    let description = if state.account_connected {
        "Signed in on this machine."
    } else if state.browser_auth_active {
        "Finish signing in through your browser."
    } else {
        "Sign in to sync your work and cloud agents."
    };
    let action = if state.account_connected {
        status_pill(theme, font, "Connected", true)
    } else if state.browser_auth_active {
        status_pill(theme, font, "Waiting", false)
    } else {
        action_button(
            theme,
            font,
            flow_id,
            hover_for("signin"),
            "Sign in  ↗",
            OnboardingAction::StartBrowserAuth,
            true,
        )
    };
    let head = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0)
        .with_child(
            Shrinkable::new(
                1.0,
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_spacing(3.0)
                    .with_child(strong("Dragent account", font, 13.0, theme.foreground))
                    .with_child(label(description, font, 12.0, theme.sub_text()))
                    .finish(),
            )
            .finish(),
        )
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
        .with_child(action)
        .finish();
    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(12.0)
        .with_child(head);
    if state.browser_auth_active {
        body = body.with_child(render_browser_auth_view(
            theme,
            font,
            flow_id,
            state.auth_error,
            state.sign_in_code.as_deref(),
            hover_for("cancel_browser"),
        ));
    } else if let Some(error) = state.auth_error {
        body = body.with_child(label(error, font, 12.0, theme.ansi_red()));
    }
    surface(theme, body.finish())
}

fn provider_card(
    theme: &Theme,
    font: FamilyId,
    flow_id: EntityId,
    state: &ChecklistViewState<'_>,
    hover_for: &impl Fn(&str) -> MouseStateHandle,
) -> Box<dyn Element> {
    let provider = state.provider;
    let name = provider.label();
    let (description, action) = match state.git {
        GitCliState::Checking => (
            format!("Checking for {name} CLI on this machine."),
            status_pill(theme, font, "Checking", false),
        ),
        GitCliState::Missing => (
            format!(
                "Install {} to connect your {name} repositories.",
                provider.cli()
            ),
            action_button(
                theme,
                font,
                flow_id,
                hover_for("github_action"),
                "Install",
                OnboardingAction::InstallGitCli,
                true,
            ),
        ),
        GitCliState::Installing => (
            format!("Installing {name} CLI. This may take a moment."),
            status_pill(theme, font, "Installing", false),
        ),
        GitCliState::ReadyToConnect => (
            "Sign in through the built-in terminal on this machine.".into(),
            action_button(
                theme,
                font,
                flow_id,
                hover_for("github_action"),
                "Connect",
                OnboardingAction::ConnectGitCli,
                true,
            ),
        ),
        GitCliState::AwaitingAuthentication => (
            format!("Finish {name} sign-in, then check your connection."),
            action_button(
                theme,
                font,
                flow_id,
                hover_for("github_action"),
                "Verify",
                OnboardingAction::CheckGitCli,
                true,
            ),
        ),
        GitCliState::Connected => (
            format!("Your {name} repositories are connected on this machine."),
            status_pill(theme, font, "Connected", true),
        ),
        GitCliState::Error(_) => (
            format!("{name} setup needs attention."),
            action_button(
                theme,
                font,
                flow_id,
                hover_for("github_action"),
                "Retry",
                OnboardingAction::CheckGitCli,
                true,
            ),
        ),
    };
    let segmented = Flex::row()
        .with_spacing(4.0)
        .with_child(segment(
            theme,
            font,
            flow_id,
            hover_for("provider_github"),
            "GitHub",
            OnboardingAction::SelectGitProvider(GitProvider::Github),
            provider == GitProvider::Github,
        ))
        .with_child(segment(
            theme,
            font,
            flow_id,
            hover_for("provider_gitlab"),
            "GitLab",
            OnboardingAction::SelectGitProvider(GitProvider::Gitlab),
            provider == GitProvider::Gitlab,
        ))
        .finish();
    let section_head = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0)
        .with_child(
            Shrinkable::new(1.0, strong("Git provider", font, 13.0, theme.foreground)).finish(),
        )
        .with_child(segmented)
        .finish();
    let cli = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(option_heading(
            theme,
            font,
            true,
            &format!("{name} CLI"),
            &description,
        ))
        .with_child(
            Flex::row()
                .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
                .with_child(action)
                .finish(),
        )
        .finish();
    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(14.0)
        .with_child(section_head)
        .with_child(cli);
    if provider == GitProvider::Github && matches!(state.git, GitCliState::Missing) {
        body = body.with_child(divider(theme)).with_child(label(
            "Personal access token sign-in needs the GitHub CLI. Install it above first.",
            font,
            12.0,
            theme.sub_text(),
        ));
    } else if provider == GitProvider::Github {
        let token_status = if state.token_busy {
            Some(label("Connecting…", font, 12.0, theme.sub_text()))
        } else {
            state
                .token_status
                .map(|status| label(status, font, 12.0, theme.ansi_red()))
        };
        let mut token_row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(12.0)
            .with_child(action_button(
                theme,
                font,
                flow_id,
                hover_for("token_connect"),
                "Connect token  →",
                OnboardingAction::ConnectWithToken,
                false,
            ));
        if let Some(status) = token_status {
            token_row = token_row.with_child(status);
        }
        body = body
            .with_child(divider(theme))
            .with_child(option_heading(
                theme,
                font,
                false,
                "Personal access token",
                "Paste a token with repo access. The GitHub CLI stores it for you.",
            ))
            .with_child(token_input(theme, font, state))
            .with_child(token_row.finish());
    }
    if provider == GitProvider::Gitlab {
        body = body.with_child(label(
            "Supports GitLab.com and self-managed GitLab. Choose your host in the sign-in prompts.",
            font,
            12.0,
            theme.sub_text(),
        ));
    }
    if let GitCliState::Error(error) = state.git {
        body = body.with_child(label(error, font, 12.0, theme.ansi_red()));
    }
    surface(theme, body.finish())
}

fn option_heading(
    theme: &Theme,
    font: FamilyId,
    selected: bool,
    title: &str,
    description: &str,
) -> Box<dyn Element> {
    Flex::row()
        .with_spacing(10.0)
        .with_child(dot_ring(theme, selected))
        .with_child(
            Shrinkable::new(
                1.0,
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_spacing(3.0)
                    .with_child(strong(title, font, 13.0, theme.foreground))
                    .with_child(label(description, font, 12.0, theme.sub_text()))
                    .finish(),
            )
            .finish(),
        )
        .finish()
}

fn dot_ring(theme: &Theme, selected: bool) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .with_border(if selected {
                Border::all(3.0).with_border_color(theme.accent)
            } else {
                Border::all(1.0).with_border_color(theme.outline())
            })
            .finish(),
    )
    .with_width(10.0)
    .with_height(10.0)
    .finish()
}

fn divider(theme: &Theme) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(theme.outline())
            .finish(),
    )
    .with_height(1.0)
    .finish()
}

fn token_input(theme: &Theme, font: FamilyId, state: &ChecklistViewState<'_>) -> Box<dyn Element> {
    let editor = match state.token_editor {
        Some(editor) => ChildView::new(editor).finish(),
        None => label("ghp_… or github_pat_…", font, 12.0, theme.sub_text()),
    };
    Container::new(editor)
        .with_background_color(theme.surface_2())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .with_padding_left(12.0)
        .with_padding_right(12.0)
        .with_padding_top(9.0)
        .with_padding_bottom(9.0)
        .finish()
}

fn surface(theme: &Theme, content: Box<dyn Element>) -> Box<dyn Element> {
    Container::new(content)
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
        .with_padding_left(16.0)
        .with_padding_right(16.0)
        .with_padding_top(16.0)
        .with_padding_bottom(16.0)
        .finish()
}

fn status_pill(theme: &Theme, font: FamilyId, text: &str, done: bool) -> Box<dyn Element> {
    let color = if done {
        theme.ansi_green()
    } else {
        theme.ansi(3)
    };
    Container::new(label(text, font, 12.0, color))
        .with_background_color(theme.surface_2())
        .with_padding_left(11.0)
        .with_padding_right(11.0)
        .with_padding_top(7.0)
        .with_padding_bottom(7.0)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
        .finish()
}

fn label(text: &str, font: FamilyId, size: f32, color: ColorU) -> Box<dyn Element> {
    Box::new(Text::new(text.to_string(), font, crate::theme::text_size(size)).with_color(color))
}

fn strong(text: &str, font: FamilyId, size: f32, color: ColorU) -> Box<dyn Element> {
    Box::new(
        Text::new(text.to_string(), font, crate::theme::text_size(size))
            .with_color(color)
            .with_style(Properties::default().weight(Weight::Bold))
            .soft_wrap(false),
    )
}

#[allow(clippy::too_many_arguments)]
fn segment(
    theme: &Theme,
    font: FamilyId,
    flow_id: EntityId,
    hover: MouseStateHandle,
    text: &str,
    action: OnboardingAction,
    selected: bool,
) -> Box<dyn Element> {
    let text = text.to_string();
    let theme = *theme;
    Box::new(
        Hoverable::new(hover, move |state| {
            let background = if selected {
                theme.surface_2()
            } else if state.is_hovered() {
                theme.surface_1()
            } else {
                ColorU::transparent_black()
            };
            let foreground = if selected {
                theme.foreground
            } else {
                theme.sub_text()
            };
            Container::new(label(&text, font, 12.0, foreground))
                .with_background_color(background)
                .with_border(Border::all(1.0).with_border_color(if selected {
                    theme.outline()
                } else {
                    ColorU::transparent_black()
                }))
                .with_padding_left(12.0)
                .with_padding_right(12.0)
                .with_padding_top(6.0)
                .with_padding_bottom(6.0)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
                .finish()
        })
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(flow_id, action.clone())),
    )
}

#[allow(clippy::too_many_arguments)]
fn action_button(
    theme: &Theme,
    font: FamilyId,
    flow_id: EntityId,
    hover: MouseStateHandle,
    text: &str,
    action: OnboardingAction,
    primary: bool,
) -> Box<dyn Element> {
    let text = text.to_string();
    let theme = *theme;
    Box::new(
        Hoverable::new(hover, move |state| {
            let background = if primary {
                if state.is_hovered() {
                    theme.foreground
                } else {
                    theme.accent
                }
            } else if state.is_hovered() {
                theme.surface_2()
            } else {
                ColorU::transparent_black()
            };
            let foreground = if primary {
                theme.accent_text()
            } else if state.is_hovered() {
                theme.foreground
            } else {
                theme.sub_text()
            };
            Container::new(label(&text, font, 13.0, foreground))
                .with_background_color(background)
                .with_padding_left(if primary { 16.0 } else { 8.0 })
                .with_padding_right(if primary { 16.0 } else { 8.0 })
                .with_padding_top(10.0)
                .with_padding_bottom(10.0)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .finish()
        })
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(flow_id, action.clone())),
    )
}
