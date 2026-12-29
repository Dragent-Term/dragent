//! The screens that set an agent up.

use warpui::elements::{ChildView, ConstrainedBox, Container, Element};
use warpui::ViewContext;

use super::Preview;
use crate::agent_setup::AgentSetupView;
use crate::theme::Theme;

impl Preview {
    pub(super) fn prepare_agent_setup(&mut self, state: &'static str, dark: bool, ctx: &mut ViewContext<Self>) {
        let theme = if dark { Theme::default() } else { Theme::light() };
        self.agent_setup = Some(ctx.add_typed_action_view(|ctx| AgentSetupView::posed(state, theme, ctx)));
    }

    pub(super) fn agent_setup_preview(&self, state: &str) -> Box<dyn Element> {
        let Some(view) = &self.agent_setup else { return warpui::elements::Empty::new().finish() };
        let screen = ChildView::new(view).finish();
        if matches!(state, "code" | "failed" | "projects-window") {
            return screen;
        }
        let theme = Theme::default();
        let beside = crate::setup::checklist_slide::beside_the_story(&theme, self.ui, "YOUR PLAN, YOUR AGENT", screen);
        Container::new(ConstrainedBox::new(beside).with_height(820.0).finish()).finish()
    }
}
