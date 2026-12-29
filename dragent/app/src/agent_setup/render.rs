//! How the set-up looks: in the welcome screens' right half, and as a
//! dialog over the window.

use warpui::elements::{
    Align, Border, ChildView, ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment, DispatchEventResult, Element, Empty,
    EventHandler, Expanded,
    Flex, Hoverable, MainAxisSize, ParentElement, ScrollbarWidth, Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::AppContext;
use warpui_core::platform::Cursor;
use warpui_core::scene::{CornerRadius, Radius};

use dragent_host::known_projects::KnownProject;

use super::engine::{SigningIn, Stage};
use super::view::{AgentSetupView, Page, Place, SetupAction};
use super::{offers, projects};
use crate::i18n::{translate, translate_fmt};
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{self as mui, Size, Tone, Variant};
use crate::workspace::project_prompt::agent_image;
use crate::workspace::PromptAgent;

const DIALOG_WIDTH: f32 = 560.0;

pub(super) fn render(view: &AgentSetupView, app: &AppContext) -> Box<dyn Element> {
    match view.place {
        Place::FirstLaunch => first_launch(view, app),
        Place::Window => dialog(view, app),
    }
}

fn button(view: &AgentSetupView, key: &str, label: String, variant: Variant, size: Size, enabled: bool, action: SetupAction) -> Box<dyn Element> {
    mui::button(&view.theme, view.ui, view.view_id, view.hover(key), None, &label, variant, size, enabled, action)
}

fn first_launch(view: &AgentSetupView, app: &AppContext) -> Box<dyn Element> {
    let theme = &view.theme;
    let (eyebrow, title, subtitle) = match view.page {
        Page::Agents => (
            translate("agent-setup.eyebrow", "YOUR AGENT"),
            translate("agent-setup.title", "Choose your agent"),
            translate("agent-setup.subtitle", "Pick the plan or account you already have. Dragent installs its agent and opens your browser to sign in."),
        ),
        Page::Projects => (
            translate("agent-setup.projects.eyebrow", "YOUR PROJECTS"),
            translate("agent-setup.projects.title", "Carry on where you were"),
            projects_subtitle(),
        ),
    };
    let header = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(8.0)
        .with_child(mui::text(view.ui, eyebrow, 11.0, theme.accent))
        .with_child(
            Text::new(title, view.ui, crate::theme::text_size(26.0))
                .with_color(theme.foreground)
                .with_style(Properties::default().weight(Weight::Bold))
                .finish(),
        )
        .with_child(mui::text(view.ui, subtitle, 13.0, theme.sub_text()))
        .finish();
    let body = match view.page {
        Page::Agents => agents(view, app),
        Page::Projects => project_rows(view),
    };
    let list = ClippedScrollable::vertical(
        view.scroll.clone(),
        body,
        ScrollbarWidth::Auto,
        theme.outline().into(),
        theme.sub_text().into(),
        warpui::color::ColorU::transparent_black().into(),
    )
    .with_overlayed_scrollbar()
    .finish();
    let back = button(view, "back", translate("agent-setup.back", "← Back"), Variant::Ghost, Size::Md, true, SetupAction::Back);
    let (skip, go) = match view.page {
        Page::Agents if view.some_ready() => (None, (translate("agent-setup.continue", "Continue"), true, SetupAction::Next)),
        Page::Agents => (None, (translate("agent-setup.skip", "Skip for now"), true, SetupAction::Next)),
        Page::Projects => (Some(SetupAction::Next), (bring_label(view), !view.chosen.is_empty(), SetupAction::BringIn)),
    };
    let ready = view.page == Page::Projects || view.some_ready();
    let mut actions = Vec::new();
    if let Some(skip) = skip {
        actions.push(button(view, "skip", translate("agent-setup.skip", "Skip for now"), Variant::Ghost, Size::Md, true, skip));
    }
    let (label, enabled, action) = go;
    let variant = if ready { Variant::Primary } else { Variant::Secondary };
    actions.push(button(view, "go", label, variant, Size::Md, enabled, action));
    let content = Flex::column()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(18.0)
        .with_child(header)
        .with_child(Shrinkable::new(1.0, list).finish())
        .with_child(mui::dialog_footer(Some(mui::hug(back)), actions))
        .finish();
    Container::new(Align::new(ConstrainedBox::new(content).with_max_width(560.0).finish()).finish())
        .with_background_color(theme.solid_bg())
        .with_uniform_padding(40.0)
        .finish()
}

fn dialog(view: &AgentSetupView, app: &AppContext) -> Box<dyn Element> {
    let (icon, title, subtitle, body) = match (view.page, view.asked) {
        (Page::Projects, _) => (
            AppIcon::Folder,
            translate("agent-setup.projects.window-title", "Bring in your projects"),
            projects_subtitle(),
            project_rows(view),
        ),
        (Page::Agents, Some(agent)) => (
            AppIcon::Agent,
            translate_fmt("agent-setup.title-one", "Set up {agent}", &[("agent", agent.label())]),
            translate("agent-setup.subtitle-one", "Dragent installs it and opens your browser to sign in."),
            agents(view, app),
        ),
        (Page::Agents, None) => (
            AppIcon::Agent,
            translate("agent-setup.title-window", "Set up an agent"),
            translate("agent-setup.subtitle", "Pick the plan or account you already have. Dragent installs its agent and opens your browser to sign in."),
            agents(view, app),
        ),
    };
    let (left, actions) = match view.page {
        Page::Projects => (
            Some(button(view, "back", translate("agent-setup.back", "← Back"), Variant::Ghost, Size::Md, true, SetupAction::Back)),
            vec![button(view, "go", bring_label(view), Variant::Primary, Size::Md, !view.chosen.is_empty(), SetupAction::BringIn)],
        ),
        Page::Agents => (
            view.has_projects().then(|| {
                button(
                    view,
                    "projects",
                    translate("agent-setup.projects.window-title", "Bring in your projects"),
                    Variant::Ghost,
                    Size::Md,
                    true,
                    SetupAction::Projects,
                )
            }),
            vec![button(view, "done", translate("agent-setup.done", "Done"), Variant::Secondary, Size::Md, true, SetupAction::Close)],
        ),
    };
    mui::dialog(
        &view.theme,
        view.ui,
        view.view_id,
        view.hover("close"),
        &view.scroll,
        mui::dialog_title(&view.theme, view.ui, icon, &title, Some(&subtitle)),
        body,
        Some(mui::dialog_footer(left.map(mui::hug), actions)),
        DIALOG_WIDTH,
        Some(SetupAction::Close),
    )
}

fn agents(view: &AgentSetupView, app: &AppContext) -> Box<dyn Element> {
    // One field for a code is enough: two sign-ins at once are rare.
    let mut field = Some(());
    let rows = view.listed().into_iter().map(|agent| agent_row(view, agent, &mut field, app)).collect();
    let more = if view.more {
        translate("agent-setup.fewer", "Show fewer")
    } else if view.asked.is_some() {
        translate("agent-setup.others", "Set up another agent")
    } else {
        translate("agent-setup.more", "More agents")
    };
    let more = button(view, "more", more, Variant::Ghost, Size::Xs, true, SetupAction::More);
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(mui::list_card(&view.theme, rows))
        .with_child(Flex::row().with_child(more).finish())
        .finish()
}

fn agent_row(view: &AgentSetupView, agent: PromptAgent, field: &mut Option<()>, app: &AppContext) -> Box<dyn Element> {
    let (theme, ui) = (&view.theme, view.ui);
    let offer = offers::offer(agent);
    let id = agent.command_key();
    let stage = if offers::alone(agent) { view.stage(agent) } else { Stage::Missing };
    let set_up = |label: String, variant| button(view, &format!("setup_{id}"), label, variant, Size::Xs, true, SetupAction::SetUp(agent));
    let cancel = || button(view, &format!("stop_{id}"), translate("agent-setup.cancel", "Cancel"), Variant::Ghost, Size::Xs, true, SetupAction::Stop(agent));
    let mut detail = offer.with;
    let (trailing, below): (Vec<Box<dyn Element>>, _) = match &stage {
        Stage::Looking => (vec![mui::text(ui, translate("agent-setup.checking", "Checking…"), 12.0, theme.sub_text())], None),
        Stage::Missing => (vec![set_up(translate("agent-setup.set-up", "Set up"), Variant::Primary)], None),
        Stage::SignedOut => (vec![set_up(translate("agent-setup.sign-in", "Sign in"), Variant::Primary)], None),
        Stage::Installing => {
            detail = translate("agent-setup.installing-detail", "Downloading it from its maker. This can take a minute or two.");
            (vec![mui::pill(theme, ui, &translate("agent-setup.installing", "Installing"), Tone::Info)], None)
        }
        Stage::SigningIn(how) => {
            detail = signing_in_words(how);
            (vec![cancel()], sign_in_steps(view, agent, how, field, app))
        }
        Stage::Ready if !crate::agent_offer::is_on(id) => {
            let label = translate("teams.facts.turn-on", "Turn on");
            (vec![button(view, &format!("on_{id}"), label, Variant::Secondary, Size::Xs, true, SetupAction::TurnOn(agent))], None)
        }
        Stage::Ready => (vec![mui::pill(theme, ui, &translate("agent-setup.ready", "Ready"), Tone::Success)], None),
        Stage::Failed { why, get_node } => {
            let title = if view.engine.was_installed(agent) {
                translate("agent-setup.failed-sign-in", "Signing in didn't work")
            } else {
                translate("agent-setup.failed-install", "Installing it didn't work")
            };
            let action = get_node.then(|| {
                button(view, &format!("node_{id}"), translate("agent-setup.get-node", "Get Node.js"), Variant::Secondary, Size::Xs, true, SetupAction::GetNode)
            });
            let said = mui::notice(theme, ui, if *get_node { Tone::Warning } else { Tone::Error }, &title, Some(why.clone()), action);
            (vec![set_up(translate("agent-setup.try-again", "Try again"), Variant::Secondary)], Some(said))
        }
    };
    let title = mui::medium(ui, agent.label(), 13.0, theme.main_text());
    let labels = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(crate::settings::widgets::ROW_TEXT_GAP)
        .with_child(title)
        .with_child(mui::text(ui, detail, 12.0, theme.sub_text()))
        .finish();
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0)
        .with_child(agent_image(agent, theme, 24.0, 1.0))
        .with_child(Expanded::new(1.0, labels).finish());
    for control in trailing {
        row = row.with_child(control);
    }
    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_spacing(12.0).with_child(row.finish());
    if let Some(below) = below {
        column = column.with_child(below);
    }
    Container::new(column.finish())
        .with_horizontal_padding(mui::ROW_PAD_X)
        .with_vertical_padding(mui::ROW_PAD_Y)
        .finish()
}

fn signing_in_words(how: &SigningIn) -> String {
    match how {
        SigningIn { url: Some(_), asks_code: true, .. } => {
            translate("agent-setup.browser-code", "Sign in on the page in your browser. If it shows a code, paste it here.")
        }
        SigningIn { url: Some(_), .. } => {
            translate("agent-setup.browser-opened", "Your browser opened. Sign in there, then come back.")
        }
        SigningIn { says: Some(_), .. } => translate("agent-setup.asks", "It asks something before it goes on."),
        _ => translate("agent-setup.browser-opening", "Opening your browser to sign in…"),
    }
}

fn sign_in_steps(view: &AgentSetupView, agent: PromptAgent, how: &SigningIn, field: &mut Option<()>, app: &AppContext) -> Option<Box<dyn Element>> {
    let (theme, ui, id) = (&view.theme, view.ui, agent.command_key());
    let mut steps = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_spacing(10.0);
    let mut any = false;
    let copied = |action: &SetupAction| view.copied.as_ref() == Some(action);
    let copy_label = |action: &SetupAction, label: String| if copied(action) { translate("agent-setup.copied", "Copied") } else { label };
    if let Some(code) = &how.shows_code {
        any = true;
        let copy = SetupAction::CopyCode(agent);
        let label = copy_label(&copy, translate("agent-setup.copy-code", "Copy code"));
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(12.0)
            .with_child(
                Expanded::new(
                    1.0,
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                        .with_spacing(4.0)
                        .with_child(mui::text(ui, translate("agent-setup.type-code", "Type this code on the page:"), 12.0, theme.sub_text()))
                        .with_child(mui::semibold(ui, code.as_str(), 18.0, theme.main_text()))
                        .finish(),
                )
                .finish(),
            )
            .with_child(button(view, &format!("copycode_{id}"), label, Variant::Secondary, Size::Xs, true, copy))
            .finish();
        steps = steps.with_child(mui::sunken(theme, row));
    }
    if let Some(says) = &how.says {
        any = true;
        steps = steps.with_child(mui::sunken(theme, mui::text(ui, says.as_str(), 12.0, theme.sub_text())));
    }
    if (how.asks_code || how.says.is_some()) && field.take().is_some() {
        any = true;
        let ready = !view.code.as_ref(app).get_text().trim().is_empty();
        let go = button(view, &format!("answer_{id}"), translate("agent-setup.continue", "Continue"), Variant::Primary, Size::Md, ready, SetupAction::Answer(agent));
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(Expanded::new(1.0, crate::workspace::provider_sign_in::code_field(theme, &view.code)).finish())
            .with_child(go);
        let view_id = view.view_id;
        let row = EventHandler::new(row.finish()).on_keydown(move |ctx, _, key| {
            if key.key != "enter" {
                return DispatchEventResult::PropagateToParent;
            }
            ctx.dispatch_typed_action_for(view_id, SetupAction::Answer(agent));
            DispatchEventResult::StopPropagation
        });
        steps = steps.with_child(row.finish());
    }
    if how.url.is_some() {
        any = true;
        let copy = SetupAction::CopyPage(agent);
        let label = copy_label(&copy, translate("agent-setup.copy-link", "Copy link"));
        let row = Flex::row()
            .with_spacing(6.0)
            .with_child(button(view, &format!("page_{id}"), translate("agent-setup.open-page", "Open the page again"), Variant::Secondary, Size::Xs, true, SetupAction::OpenPage(agent)))
            .with_child(button(view, &format!("copy_{id}"), label, Variant::Ghost, Size::Xs, true, copy));
        steps = steps.with_child(row.finish());
    }
    any.then(|| steps.finish())
}

fn projects_subtitle() -> String {
    translate("agent-setup.projects.subtitle", "Found on this computer, from Claude, Codex and your editors. Nothing is moved or changed. Agents can read and run what is in these folders, so only bring in ones you trust.")
}

fn bring_label(view: &AgentSetupView) -> String {
    match view.chosen.len() {
        0 => translate("agent-setup.projects.choose", "Choose projects"),
        1 => translate("agent-setup.projects.bring-one", "Bring in 1 project"),
        count => translate_fmt("agent-setup.projects.bring-many", "Bring in {count} projects", &[("count", &count.to_string())]),
    }
}

fn project_rows(view: &AgentSetupView) -> Box<dyn Element> {
    let rows = view.projects.iter().flatten().map(|project| project_row(view, project)).collect();
    mui::list_card(&view.theme, rows)
}

fn project_row(view: &AgentSetupView, project: &KnownProject) -> Box<dyn Element> {
    let (theme, ui, view_id) = (view.theme, view.ui, view.view_id);
    let on = view.chosen.contains(&project.root);
    let (name, about) = (projects::name(project), projects::about(project));
    let action = SetupAction::Toggle(project.root.clone());
    Hoverable::new(view.hover(&format!("project_{}", project.root.display())), move |state| {
        let row = mui::list_row(
            ui,
            &theme,
            Some(tick(&theme, on)),
            mui::medium(ui, name.as_str(), 13.0, theme.main_text()),
            Some(about.clone()),
            Vec::new(),
        );
        mui::row_hover(&theme, state.is_hovered(), row)
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view_id, action.clone()))
    .finish()
}

fn tick(theme: &crate::theme::Theme, on: bool) -> Box<dyn Element> {
    let mark = if on { render_icon(AppIcon::Check, theme.accent_text(), 12.0) } else { Empty::new().finish() };
    let edge = if on { theme.accent } else { theme.disabled_text() };
    let mut inside = Container::new(mui::sized(Align::new(mark).finish(), 16.0, 16.0))
        .with_border(Border::all(1.0).with_border_color(edge))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)));
    if on {
        inside = inside.with_background_color(theme.accent);
    }
    inside.finish()
}
