//! The screens as they are at chosen moments, for pictures of them.

use warpui::ViewContext;

use dragent_host::known_projects::KnownProject;

use super::engine::{Engine, SigningIn, Stage};
use super::view::{AgentSetupView, Page, Place};
use crate::theme::Theme;
use crate::workspace::PromptAgent;

impl AgentSetupView {
    pub fn posed(scene: &str, theme: Theme, ctx: &mut ViewContext<Self>) -> Self {
        use PromptAgent::{Antigravity, Auggie, Claude, Codex, Copilot, Cursor, Grok};
        let link = Some("https://example.com/sign-in".to_string());
        let page = SigningIn { url: link.clone(), ..Default::default() };
        let stages: Vec<(PromptAgent, Stage)> = match scene {
            "working" => vec![
                (Claude, Stage::SigningIn(SigningIn { asks_code: true, ..page.clone() })),
                (Codex, Stage::Installing),
                (Antigravity, Stage::Ready),
            ],
            "code" => vec![(Copilot, Stage::SigningIn(SigningIn { shows_code: Some("K7QM-4X2P".into()), ..page.clone() }))],
            "failed" => vec![
                (Claude, Stage::Ready),
                (Codex, Stage::Failed { why: "Error: this account has no access.".into(), get_node: false }),
                (Auggie, Stage::Failed { why: "Auggie runs on Node.js, which isn't on this computer yet. Install Node.js, then try again.".into(), get_node: true }),
                (Cursor, Stage::SignedOut),
                (Grok, Stage::SigningIn(page)),
            ],
            "projects" => vec![(Claude, Stage::Ready)],
            _ => vec![(Claude, Stage::Looking)],
        };
        let all = PromptAgent::ALL.into_iter().map(|agent| (agent, Stage::Missing));
        let place = match scene {
            "code" | "failed" | "projects-window" => Place::Window,
            _ => Place::FirstLaunch,
        };
        let mut view = Self::with_engine(Engine::still(all.chain(stages)), place, theme, ctx);
        view.asked = (scene == "code").then_some(Copilot);
        view.more = scene == "failed";
        view.page = if scene.starts_with("projects") { Page::Projects } else { Page::Agents };
        view.heard(ctx);
        view.found_projects(some_projects(), ctx);
        view
    }
}

fn some_projects() -> Vec<KnownProject> {
    let home = dirs::home_dir().unwrap_or_default();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |now| now.as_secs() as i64);
    [("code/shop", 24, false, 1), ("code/website", 3, true, 2), ("work/reports", 0, true, 5), ("code/old-game", 1, false, 90)]
        .into_iter()
        .map(|(path, conversations, in_editor, days)| KnownProject {
            root: home.join(path),
            conversations,
            in_editor,
            used_at: now - days * 24 * 60 * 60,
        })
        .collect()
}
