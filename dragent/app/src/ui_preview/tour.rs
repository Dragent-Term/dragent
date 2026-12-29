//! The guided tour over sample screens, and the agent menu it opens.

use std::collections::HashSet;

use warpui::elements::{
    ChildAnchor, ConstrainedBox, Element, OffsetPositioning, ParentAnchor, ParentElement,
    ParentOffsetBounds, Stack,
};
use warpui::geometry::vector::vec2f;
use warpui::{AppContext, ViewContext};

use super::Preview;
use crate::theme::Theme;
use crate::workspace::tour::{
    steps::{Menu, STEPS},
    Shown,
};
use crate::workspace::{PromptAgent, PromptMenu, WindowPreviewScreen};

impl Preview {
    pub(super) fn prepare_tour(&mut self, step: &str, dark: bool, ctx: &mut ViewContext<Self>) {
        let state = match step {
            "chat-project" => "projects",
            "chats" => "rows",
            _ => return,
        };
        self.prepare_chat_list(state, dark, ctx);
    }

    pub(super) fn tour_preview(
        &self,
        id: &str,
        theme: &Theme,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let step = STEPS.iter().find(|step| step.id == id).expect("a step");
        let mut root = Stack::new().with_child(crate::workspace::window_screens_preview(
            self.ui,
            theme,
            self.view_id,
            &self.search,
            WindowPreviewScreen::Home,
            self.demo.ambient_screen(true, self, theme),
        ));
        if step.opens == Some(Menu::Agent) {
            root = root.with_positioned_overlay_child(
                self.agent_menu(theme),
                OffsetPositioning::offset_from_parent(
                    vec2f(330.0, 60.0),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::TopLeft,
                    ChildAnchor::TopLeft,
                ),
            );
        }
        if step.id.starts_with("chat") && step.opens != Some(Menu::Agent) {
            root = root.with_positioned_overlay_child(
                ConstrainedBox::new(self.chat_list_preview("rows", app))
                    .with_width(1000.0)
                    .with_height(850.0)
                    .finish(),
                OffsetPositioning::offset_from_parent(
                    vec2f(51.0, 42.0),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::TopLeft,
                    ChildAnchor::TopLeft,
                ),
            );
        }
        let root = root.finish();
        let steps = || {
            STEPS
                .iter()
                .filter(|other| other.place == step.place && !other.first_tour)
        };
        // Known from the second frame on, as in the app.
        match app.element_position_by_id_at_last_frame(self.window_id, step.anchor) {
            Some(target) => Shown {
                theme,
                ui: self.ui,
                view_id: self.view_id,
                hovers: &self.hovers,
                step,
                index: steps().position(|other| other.id == id).unwrap_or(0),
                total: steps().count(),
                is_new: true,
                target,
                window: vec2f(1180.0, 900.0),
            }
            .over(root),
            None => root,
        }
    }

    pub(super) fn agent_menu(&self, theme: &Theme) -> Box<dyn Element> {
        use dragent_host::agent_accounts::Selection;
        let installed: HashSet<PromptAgent> = [
            PromptAgent::Claude,
            PromptAgent::Codex,
            PromptAgent::Gemini,
            PromptAgent::OpenCode,
            PromptAgent::Copilot,
        ]
        .into();
        let work = Selection::Profile(uuid::Uuid::from_u128(2));
        let accounts = vec![
            crate::workspace::PickerAccount {
                label: "Personal".into(),
                short: "Personal".into(),
                selection: Selection::Profile(uuid::Uuid::from_u128(1)),
                accent: Some(theme.ansi_normal[2]),
            },
            crate::workspace::PickerAccount {
                label: "Work".into(),
                short: "Work".into(),
                selection: work.clone(),
                accent: Some(theme.ansi_normal[4]),
            },
            crate::workspace::PickerAccount {
                label: "System login".into(),
                short: "System".into(),
                selection: Selection::System,
                accent: None,
            },
        ];
        let models: Vec<(Option<String>, String)> = vec![
            (Some("opus".into()), "Opus 5.5".into()),
            (Some("sonnet".into()), "Sonnet 5.5".into()),
            (Some("fable".into()), "Fable 5.2".into()),
            (Some("haiku".into()), "Haiku 5.5".into()),
        ];
        let stops: Vec<String> = ["low", "medium", "high", "xhigh", "max"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let strip_scroll = warpui::elements::ClippedScrollStateHandle::new();
        crate::workspace::render_prompt_menu(
            self.view_id,
            theme,
            self.ui,
            &self.hovers,
            &self.scroll,
            &strip_scroll,
            PromptMenu::Agent,
            PromptAgent::Claude,
            (false, &[], dragent_host::team::Cost::Balanced),
            &[],
            None,
            None,
            &installed,
            false,
            "This Mac",
            false,
            &[],
            &[],
            None,
            None,
            &[],
            &Default::default(),
            None,
            &self.search,
            "",
            &self.search,
            "",
            &self.search,
            &[],
            &[],
            false,
            None,
            false,
            &[],
            &accounts,
            &work,
            &models,
            Some("opus"),
            Some("high"),
            &stops,
            false,
            &Default::default(),
            None,
            false,
            None,
            crate::workspace::CreationReposMenu {
                expanded: None,
                statuses: &Default::default(),
                pinned: &[],
                notice: None,
                member_bases: &Default::default(),
                member_branches: None,
                workspace_repos: &[],
                batch_excluded: &Default::default(),
                batch_busy: None,
            },
        )
    }
}
