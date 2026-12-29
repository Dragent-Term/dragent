//! Drives a coordination's screens for the test control (`crate::automation`),
//! by the same actions its buttons send.

use std::path::PathBuf;

use serde_json::{json, Value};
use warpui::{TypedActionView, UpdateView, ViewContext};

use super::action::{PromptAgent, WorkspaceAction};
use super::pane::WorkspacePane;
use super::team_place::TeamPlaceAction;
use super::WorkspaceView;

impl WorkspaceView {
    /// `ask`: `{"action": "fill|send|lead|board|worker|back|page|allow|deny|answer|picture|state", …}`.
    pub(super) fn team_automation(&mut self, ask: &Value, ctx: &mut ViewContext<Self>) -> Value {
        let text = |name: &str| ask.get(name).and_then(Value::as_str).unwrap_or_default().to_string();
        let agent = |name: &str| crate::automations::executor::prompt_agent(name);
        let team = self.coordination_groups.first().map(|group| group.id.clone());
        let place = |action| WorkspaceAction::TeamPlace(action);
        let action = text("action");
        match (action.as_str(), team) {
            ("state", _) => {}
            // The window as it is drawn, for a picture of it while the
            // screen is locked.
            ("picture", _) => {
                let path = PathBuf::from(text("path"));
                let window = ctx.window_id();
                let Some(window) = ctx.windows().platform_window(window) else {
                    return json!({"ok": false, "error": "no window"});
                };
                window.as_ctx().request_frame_capture(Box::new(move |frame| {
                    std::thread::spawn(move || save(frame, &path));
                }));
                ctx.notify();
            }
            ("fill", _) => {
                let project = PathBuf::from(text("project"));
                self.workspace_trust.trust(&project);
                self.handle_action(
                    &WorkspaceAction::ProjectFolderSelected {
                        root: project,
                        intent: super::ProjectFolderIntent::OpenFolder,
                    },
                    ctx,
                );
                let Some(lead) = agent(&text("agent")) else {
                    return json!({"ok": false, "error": "no such agent"});
                };
                self.turn_prompt_to(lead);
                self.prompt_mode_chat = true;
                let helpers = ask.get("helpers").and_then(Value::as_array).cloned().unwrap_or_default();
                self.prompt_team_agents = helpers.iter().filter_map(Value::as_str).filter_map(agent).collect::<Vec<PromptAgent>>();
                self.prompt_team = !self.prompt_team_agents.is_empty();
                self.prompt_text = text("prompt");
                let (editor, prompt) = (self.prompt_editor.clone(), self.prompt_text.clone());
                ctx.update_view(&editor, |editor, ctx| editor.set_text(&prompt, ctx));
                ctx.notify();
            }
            ("send", _) => self.handle_action(&WorkspaceAction::SubmitPrompt, ctx),
            ("page", _) => self.open_teams(None, ctx),
            ("back", _) => self.handle_action(&place(TeamPlaceAction::Back), ctx),
            ("lead", Some(team)) => self.handle_action(&place(TeamPlaceAction::Lead(team)), ctx),
            ("board", Some(team)) => self.handle_action(&place(TeamPlaceAction::Board(team)), ctx),
            ("worker", Some(team)) => {
                let wanted = text("task");
                let from_board = self.teams_open.then_some(team);
                self.close_teams(ctx);
                let task = self.coordination_groups[0].tasks.iter().find(|task| task.id == wanted);
                let Some((pane, folder)) = task.and_then(|task| Some((task.worker_pane.clone()?, task.workspace.clone())))
                else {
                    return json!({"ok": false, "error": "no worker on that task"});
                };
                self.open_worker(&pane, folder, from_board, ctx);
            }
            ("answer", Some(_)) => {
                let front = self.tabs.iter().find(|tab| tab.id == self.active_tab_id);
                let Some(WorkspacePane::Chat(chat)) = front.map(|tab| &tab.pane) else {
                    return json!({"ok": false, "error": "the lead's chat isn't in front"});
                };
                let words = text("text");
                if !chat.clone().update(ctx, |chat, ctx| chat.answer_open_ask(&words, ctx)) {
                    return json!({"ok": false, "error": "the lead asks nothing"});
                }
            }
            ("allow" | "deny", Some(team)) => {
                let front = self.tabs.iter().find(|tab| tab.id == self.active_tab_id);
                let Some(WorkspacePane::Chat(chat)) = front.map(|tab| &tab.pane) else {
                    return json!({"ok": false, "error": "the lead's chat isn't in front"});
                };
                let (task, allow) = (text("task"), action == "allow");
                chat.clone().update(ctx, |chat, ctx| chat.answer_worker(team, task, allow, ctx));
            }
            _ => return json!({"ok": false, "error": "unknown action, or no team yet"}),
        }
        json!({
            "ok": true,
            "teams": self.coordination_groups,
            "error": self.project_start_error,
            "busy": self.project_start_busy,
            "board": self.teams_open,
            "tabs": self.tabs.len(),
        })
    }
}

fn save(mut frame: warpui::platform::CapturedFrame, path: &std::path::Path) {
    frame.ensure_rgba();
    let (width, height) = (frame.width, frame.height);
    let Some(picture) = image::RgbaImage::from_raw(width, height, frame.data) else { return };
    if let Err(why) = picture.save_with_format(path, image::ImageFormat::Png) {
        log::warn!("[automation] couldn't save the window's picture: {why}");
    }
}
