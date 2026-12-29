//! The agent menu's ways to the set-up: the **+** under the agents, and the
//! button where the chosen one can't be used yet.

use super::*;
use crate::i18n::{translate, translate_fmt};
use crate::machine_ui as mui;

type Hovers = RefCell<HashMap<String, MouseStateHandle>>;

fn open(event_ctx: &mut EventContext, act: &AgentMenuTell, agent: Option<PromptAgent>) {
    act(event_ctx, AgentMenuAct::Close);
    // Whatever page the menu is on, the window answers.
    event_ctx.dispatch_typed_action(WorkspaceAction::SetUpAgent { agent });
}

pub(super) fn plus(theme: &Theme, ui: FamilyId, states: &Hovers, act: AgentMenuTell) -> Box<dyn Element> {
    let mouse = mouse_state(states, "prompt_agent_plus");
    let hovered = mouse.lock().ok().is_some_and(|state| state.is_hovered());
    let theme_owned = *theme;
    let tile = Hoverable::new(mouse, move |state| {
        let theme = theme_owned;
        let (color, back) = if state.is_hovered() {
            (theme.main_text(), theme.menu_pane())
        } else {
            (theme.sub_text(), ColorU::transparent_black())
        };
        Container::new(mui::sized(Align::new(render_icon(AppIcon::Plus, color, 16.0)).finish(), 36.0, 36.0))
            .with_background_color(back)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _, _| open(event_ctx, &act, None))
    .finish();
    let label = translate("agent-setup.add", "Set up another agent");
    mui::with_tooltip(theme, ui, tile, hovered, &label)
}

pub(super) fn not_ready(
    theme: &Theme,
    ui: FamilyId,
    states: &Hovers,
    act: AgentMenuTell,
    agent: PromptAgent,
    missing: bool,
) -> Box<dyn Element> {
    let name = [("agent", agent.label())];
    let words = if missing {
        translate_fmt("agent-setup.menu-missing", "{agent} isn't installed yet.", &name)
    } else {
        translate_fmt("agent-setup.menu-signed-out", "{agent} isn't signed in yet.", &name)
    };
    let label = translate("agent-setup.set-up", "Set up");
    let (theme_owned, mouse) = (*theme, mouse_state(states, "prompt_agent_set_up"));
    let button = Hoverable::new(mouse, move |state| {
        let theme = theme_owned;
        let back = if state.is_hovered() { theme.solid_button_hover() } else { theme.solid_button_background() };
        Container::new(mui::medium(ui, label.as_str(), 12.0, theme.solid_button_text()))
            .with_background_color(back)
            .with_corner_radius(CornerRadius::with_all(crate::theme::PILL))
            .with_horizontal_padding(10.0)
            .with_vertical_padding(5.0)
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _, _| open(event_ctx, &act, Some(agent)))
    .finish();
    let row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(agent_image(agent, theme, 16.0, 1.0))
        .with_child(Expanded::new(1.0, mui::text(ui, words, 12.0, theme.main_text())).finish())
        .with_child(button)
        .finish();
    Container::new(row)
        .with_background_color(theme.surface_2())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .with_horizontal_padding(10.0)
        .with_vertical_padding(8.0)
        .with_margin_bottom(4.0)
        .finish()
}
