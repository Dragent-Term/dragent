use super::terminal_cli_chat::{instant_choices, known_efforts, usual_choice};
use super::terminal_view::TerminalView;
use std::time::Duration;
use warpui::elements::Element;
use warpui::r#async::Timer;
use warpui::{AppContext, ViewContext};

impl TerminalView {
    /// The model selector's list for the CLI's own session: what it runs
    /// now and the models it can run. Claude Code switches live with its
    /// `/model`; every other agent is started again on the same
    /// conversation with its model flag (between turns).
    pub(crate) fn cli_model_picker<C: warpui::ReadModel>(
        &self,
        ctx: &C,
    ) -> Option<dragent_acp::Picker> {
        if self.acp_chat.is_some() || !self.showing_cli_chat(ctx) {
            return None;
        }
        let provider = self.cli_chat_provider(ctx)?;
        if provider == "claude" {
            let choices = claude_models()?;
            let current = self
                .cli_chat_model_pick
                .clone()
                .or_else(|| {
                    self.cli_chat
                        .as_ref()?
                        .model
                        .as_deref()
                        .map(|m| claude_choice_for(&choices, m))
                })
                .unwrap_or_else(|| usual_choice(&provider));
            return Some(dragent_acp::Picker {
                current,
                choices,
                via: dragent_acp::SetVia::Model,
            });
        }
        if !super::agent_launch_choices::takes_model(&provider) {
            return None;
        }
        let choices = instant_choices(&provider);
        let launched = self
            .cli_launch_options()
            .and_then(|options| super::agent_launch_choices::current_model(&provider, &options));
        let current = self
            .cli_chat_model_pick
            .clone()
            .or(launched)
            .unwrap_or_else(|| usual_choice(&provider));
        Some(dragent_acp::Picker {
            current,
            choices,
            via: dragent_acp::SetVia::Model,
        })
    }

    /// The agent's screen as plain text (what it shows right now).
    pub(super) fn agent_screen_text<C: warpui::ReadModel>(&self, ctx: &C) -> String {
        self.model.read(ctx, |m, _| {
            m.with_core(|core| {
                // Full-screen agents draw on the alternate screen, others
                // (Claude Code inline) on the normal one: read what shows.
                let alt = core.alt_screen_emulator();
                let lines = if alt.alt_screen_active() {
                    alt.alt_screen_all_lines()
                } else {
                    core.active_emulator().grid().screen_styled_lines()
                };
                lines
                    .iter()
                    .map(|line| line.plain_text())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
        })
    }

    /// Switch OpenCode's model in the running session, as a person does:
    /// open its model list (`/models`), type the model's name, press Enter.
    /// (OpenCode takes a resumed session's model from its last message, so
    /// a restart with `--model` can't change it.) Nothing is typed unless
    /// OpenCode's list is on screen: typed into its prompt instead, the name
    /// would be sent as a message.
    pub(crate) fn switch_opencode_model(
        &mut self,
        id: String,
        name: String,
        ctx: &mut ViewContext<Self>,
    ) {
        if self.cli_chat_busy(ctx) {
            self.show_chat_notice(crate::i18n::translate(
                    crate::terminal::ids::CHAT_WAIT_FINISH,
                    "Wait until it finishes, then pick again.",
                ).into(), ctx);
            return;
        }
        self.cli_chat_model_pick = Some(id.clone());
        // The new model starts on its Default variant (picked below).
        self.cli_chat_effort_pick = None;
        self.manager.writer().write(b"/models");
        ctx.spawn(Timer::after(Duration::from_millis(250)), |view, _, _| {
            view.manager.writer().write(b"\r");
        });
        // Wait for the list (up to ~3 s), then filter it by name and pick.
        fn when_open(
            view: &mut TerminalView,
            name: String,
            tries: u32,
            ctx: &mut ViewContext<TerminalView>,
        ) {
            if view.agent_screen_text(ctx).contains("Select model") {
                view.manager.writer().write(name.as_bytes());
                ctx.spawn(Timer::after(Duration::from_millis(450)), |view, _, ctx| {
                    view.manager.writer().write(b"\r");
                    // A model with variants opens a second list next.
                    ctx.spawn(Timer::after(Duration::from_millis(300)), |view, _, ctx| {
                        settle(view, 10, ctx)
                    });
                });
                return;
            }
            if tries == 0 {
                view.show_chat_notice(
                    crate::i18n::translate(
                        crate::terminal::ids::CHAT_OPENCODE_NO_LIST,
                        "OpenCode didn't open its model list; nothing was changed.",
                    ).into(),
                    ctx,
                );
                return;
            }
            ctx.spawn(
                Timer::after(Duration::from_millis(200)),
                move |view, _, ctx| when_open(view, name, tries - 1, ctx),
            );
        }
        // After the pick: a model with variants asks which one in a second
        // list. Take its Default (typed as the filter, so the right row is
        // picked wherever the cursor starts). Whatever list is still open at
        // the end is closed with Esc, so the prompt always takes input again.
        fn settle(view: &mut TerminalView, tries: u32, ctx: &mut ViewContext<TerminalView>) {
            let screen = view.agent_screen_text(ctx);
            if screen.contains("Select variant") {
                view.manager.writer().write(b"Default");
                ctx.spawn(Timer::after(Duration::from_millis(400)), |view, _, ctx| {
                    view.manager.writer().write(b"\r");
                    ctx.spawn(Timer::after(Duration::from_millis(500)), |view, _, ctx| {
                        close_leftover(view, ctx)
                    });
                });
                return;
            }
            if tries == 0 {
                close_leftover(view, ctx);
                return;
            }
            ctx.spawn(
                Timer::after(Duration::from_millis(200)),
                move |view, _, ctx| settle(view, tries - 1, ctx),
            );
        }
        fn close_leftover(view: &mut TerminalView, ctx: &mut ViewContext<TerminalView>) {
            let screen = view.agent_screen_text(ctx);
            if screen.contains("Select model") || screen.contains("Select variant") {
                view.manager.writer().write(b"\x1b");
                view.show_chat_notice(
                    crate::i18n::translate(
                        crate::terminal::ids::CHAT_OPENCODE_PICK_FAILED,
                        "OpenCode's list didn't take the pick; it was closed. Try again.",
                    ).into(),
                    ctx,
                );
            }
        }
        ctx.spawn(
            Timer::after(Duration::from_millis(400)),
            move |view, _, ctx| when_open(view, name, 14, ctx),
        );
        ctx.notify();
    }

    /// Switch OpenCode's variant in the running session, as a person does:
    /// open its variant list (`/variants`), type the variant, press Enter.
    /// Nothing is typed unless the list is on screen; a list left open is
    /// closed, so the prompt always takes input again.
    pub(crate) fn switch_opencode_variant(&mut self, level: String, ctx: &mut ViewContext<Self>) {
        if self.cli_chat_busy(ctx) {
            self.show_chat_notice(crate::i18n::translate("terminal.chat.wait-finish", "Wait until it finishes, then pick again."), ctx);
            return;
        }
        self.cli_chat_effort_pick = Some(level.clone());
        self.manager.writer().write(b"/variants");
        ctx.spawn(Timer::after(Duration::from_millis(250)), |view, _, _| {
            view.manager.writer().write(b"\r");
        });
        // OpenCode's list names its first row "Default".
        let typed = if level == "default" {
            "Default".to_string()
        } else {
            level
        };
        fn when_open(
            view: &mut TerminalView,
            typed: String,
            tries: u32,
            ctx: &mut ViewContext<TerminalView>,
        ) {
            if view.agent_screen_text(ctx).contains("Select variant") {
                view.manager.writer().write(typed.as_bytes());
                ctx.spawn(Timer::after(Duration::from_millis(400)), |view, _, ctx| {
                    view.manager.writer().write(b"\r");
                    ctx.spawn(Timer::after(Duration::from_millis(600)), |view, _, ctx| {
                        if view.agent_screen_text(ctx).contains("Select variant") {
                            view.manager.writer().write(b"\x1b");
                            view.show_chat_notice(
                                crate::i18n::translate(
                                    crate::terminal::ids::CHAT_OPENCODE_PICK_FAILED,
                                    "OpenCode's list didn't take the pick; it was closed. Try again.",
                                ),
                                ctx,
                            );
                        }
                    });
                });
                return;
            }
            if tries == 0 {
                view.cli_chat_effort_pick = None;
                view.show_chat_notice(
                    crate::i18n::translate(
                        crate::terminal::ids::CHAT_OPENCODE_NO_VARIANTS,
                        "OpenCode didn't open its variant list; nothing was changed.",
                    ).into(),
                    ctx,
                );
                return;
            }
            ctx.spawn(
                Timer::after(Duration::from_millis(200)),
                move |view, _, ctx| when_open(view, typed, tries - 1, ctx),
            );
        }
        ctx.spawn(
            Timer::after(Duration::from_millis(400)),
            move |view, _, ctx| when_open(view, typed, 14, ctx),
        );
        ctx.notify();
    }

    /// The options the agent in this pane was launched with, from its
    /// session record (read at most every couple of seconds: the chat's
    /// pickers ask on every frame).
    pub(crate) fn cli_launch_options(&self) -> Option<Vec<String>> {
        #[cfg(not(target_family = "wasm"))]
        {
            let fresh = self
                .cli_launch_options
                .borrow()
                .as_ref()
                .is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(2));
            if !fresh {
                let options = dragent_host::agent_sessions::load(self.pane_uuid)
                    .filter(|record| record.active)
                    .and_then(|record| record.resume_options);
                *self.cli_launch_options.borrow_mut() = Some((std::time::Instant::now(), options));
            }
            self.cli_launch_options
                .borrow()
                .as_ref()
                .and_then(|(_, options)| options.clone())
        }
        #[cfg(target_family = "wasm")]
        None
    }

    /// The chat agent's access levels and the one it runs with now; `None`
    /// for an agent without access flags or one Dragent can't restart.
    pub(crate) fn chat_access<C: warpui::ReadModel>(
        &self,
        ctx: &C,
    ) -> Option<(
        Vec<super::agent_launch_choices::Access>,
        super::agent_launch_choices::Access,
    )> {
        use super::agent_launch_choices::{access_levels, current_access, Access};
        if self.acp_chat.is_some() || !self.showing_cli_chat(ctx) {
            return None;
        }
        let provider = self.cli_chat_provider(ctx)?;
        let levels = access_levels(&provider);
        let options = self.cli_launch_options()?;
        if levels.is_empty() {
            return None;
        }
        let launched = current_access(&provider, &options);
        // A pick shows at once; the record catches up when the agent is back.
        let picked = self
            .cli_chat_access_pick
            .as_ref()
            .filter(|(_, at)| at.elapsed() < Duration::from_secs(30))
            .and_then(|(id, _)| Access::from_id(id))
            .filter(|picked| *picked != launched);
        Some((levels, picked.unwrap_or(launched)))
    }

    /// The access picker in the chat's input: a soft pill naming the level,
    /// its menu above it. Picking another restarts the agent with it.
    pub(crate) fn render_access_selector(
        &self,
        app: &AppContext,
        theme: &crate::theme::Theme,
        mono: warpui::fonts::FamilyId,
    ) -> Option<Box<dyn Element>> {
        use crate::terminal::view::actions::TerminalAction;
        use crate::terminal::view::terminal_chips::PillMenuRow;
        let (levels, current) = self.chat_access(app)?;
        let rows = levels
            .iter()
            .map(|level| PillMenuRow {
                label: level.label().to_string(),
                subtitle: level.subtitle().to_string(),
                selected: *level == current,
                action: TerminalAction::ChatAccessPicked {
                    access: level.id().to_string(),
                },
                then: (*level != current).then(|| {
                    crate::workspace::WorkspaceAction::RelaunchAgentWith {
                        pane_uuid: self.pane_uuid,
                        access: Some(level.id().to_string()),
                        model: None,
                        effort: None,
                    }
                }),
            })
            .collect();
        Some(self.render_pill_menu(app, theme, mono, current.short_label().to_string(), rows))
    }

    /// The effort (variant) picker for the CLI's own session, under the
    /// models: Claude Code's `/effort`; OpenCode's variants of the model it
    /// runs (switched live in its own list); Codex's and Copilot's reasoning
    /// effort (the agent restarted on the same conversation with its flag).
    /// `None` for an agent without one (Gemini, Qwen; Cursor's effort is in
    /// its model names).
    pub(crate) fn cli_effort_picker<C: warpui::ReadModel>(
        &self,
        ctx: &C,
    ) -> Option<dragent_acp::Picker> {
        let models = self.cli_model_picker(ctx)?;
        let provider = self.cli_chat_provider(ctx)?;
        if !matches!(provider.as_str(), "claude" | "opencode" | "codex" | "copilot") {
            return None;
        }
        let levels = crate::teams::efforts::levels(&provider, Some(&models.current));
        if levels.is_empty() {
            return None;
        }
        // Picked here, else what it was started with, else what it does by
        // itself; blank when that isn't known.
        let launched = || {
            let options = self.cli_launch_options()?;
            super::agent_launch_choices::current_effort(&provider, &options)
        };
        let current = self
            .cli_chat_effort_pick
            .clone()
            .or_else(launched)
            .or_else(|| crate::teams::efforts::usual(&provider, Some(&models.current)))
            .unwrap_or_default();
        let choices = levels
            .into_iter()
            .map(|level| dragent_acp::Choice { id: level.clone(), name: level, description: None })
            .collect();
        Some(dragent_acp::Picker {
            current,
            choices,
            via: dragent_acp::SetVia::ConfigOption("effort".into()),
        })
    }

    /// The effort picker in the chat, however the chat runs.
    pub(crate) fn chat_effort_picker<C: warpui::ReadModel>(
        &self,
        ctx: &C,
    ) -> Option<dragent_acp::Picker> {
        self.acp_effort_picker(ctx)
            .or_else(|| self.cli_effort_picker(ctx))
    }

    /// Set the chat agent's effort, however the chat runs.
    pub(crate) fn set_chat_effort(&mut self, level: String, ctx: &mut ViewContext<Self>) {
        if self
            .chat_effort_picker(ctx)
            .is_some_and(|picker| picker.current == level)
        {
            return;
        }
        if self.acp_effort_picker(ctx).is_some() {
            self.acp_choose_effort(level, ctx);
        } else if self.cli_effort_picker(ctx).is_some() {
            match self.cli_chat_provider(ctx).as_deref() {
                Some("claude") => self.switch_cli_effort(level, ctx),
                Some("opencode") => self.switch_opencode_variant(level, ctx),
                Some(_) => {
                    // Codex, Copilot: started again with the effort flag.
                    self.cli_chat_effort_pick = Some(level.clone());
                    ctx.dispatch_typed_action_deferred(
                        crate::workspace::WorkspaceAction::RelaunchAgentWith {
                            pane_uuid: self.pane_uuid,
                            access: None,
                            model: None,
                            effort: Some(level),
                        },
                    );
                    ctx.notify();
                }
                None => {}
            }
        }
    }

    /// Where the effort slider's track is, by name in the frame.
    pub(crate) fn effort_track_id(&self) -> String {
        format!("chat-effort-track-{}", self.pane_uuid)
    }

    /// The effort level nearest window x on the slider's track.
    pub(crate) fn effort_level_at(&self, x: f32, ctx: &ViewContext<Self>) -> Option<String> {
        let picker = self.chat_effort_picker(ctx)?;
        let track = ctx.element_position_by_id(self.effort_track_id())?;
        let stops = picker.choices.len();
        if stops == 0 || track.width() <= 0.0 {
            return None;
        }
        // Each stop sits in the middle of an equal share of the track.
        let share = track.width() / stops as f32;
        let index = ((x - track.min_x()) / share)
            .floor()
            .clamp(0.0, (stops - 1) as f32) as usize;
        Some(picker.choices[index].id.clone())
    }

    /// Switch the CLI's own session to effort `level`, as you would: type
    /// `/effort <level>` at its prompt and press Enter.
    pub(crate) fn switch_cli_effort(&mut self, level: String, ctx: &mut ViewContext<Self>) {
        self.cli_chat_effort_pick = Some(level.clone());
        self.manager
            .writer()
            .write(format!("/effort {level}").as_bytes());
        let delay = self
            .active_ai_tool(ctx)
            .map(|t| t.submit_cr_delay_ms())
            .unwrap_or(160)
            .max(300);
        ctx.spawn(Timer::after(Duration::from_millis(delay)), |view, _, _| {
            view.manager.writer().write(b"\r");
        });
        ctx.notify();
    }

    /// The model selector's list in the chat, however the chat runs.
    pub(crate) fn chat_model_picker<C: warpui::ReadModel>(
        &self,
        ctx: &C,
    ) -> Option<dragent_acp::Picker> {
        self.acp_model_picker(ctx)
            .or_else(|| self.cli_model_picker(ctx))
    }

    /// Switch the CLI's own session to model `id`, the way you would: type
    /// `/model <id>` at its prompt and press Enter. (Claude Code also keeps
    /// it as the default for new sessions, as when you type it yourself.)
    pub(crate) fn switch_cli_model(&mut self, id: String, ctx: &mut ViewContext<Self>) {
        self.cli_chat_model_pick = Some(id.clone());
        self.manager
            .writer()
            .write(format!("/model {id}").as_bytes());
        let delay = self
            .active_ai_tool(ctx)
            .map(|t| t.submit_cr_delay_ms())
            .unwrap_or(160)
            .max(300);
        ctx.spawn(Timer::after(Duration::from_millis(delay)), |view, _, _| {
            view.manager.writer().write(b"\r");
        });
        // Mid-conversation Claude asks "Switch model? This conversation is
        // cached for the current model…" (Yes is preselected). The pick
        // already said switch: answer it, or it holds every prompt after.
        fn confirm(view: &mut TerminalView, tries: u32, ctx: &mut ViewContext<TerminalView>) {
            let compact: String = view
                .agent_screen_text(ctx)
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_lowercase();
            if compact.contains("switchmodel?") && compact.contains("thisconversationiscached") {
                view.manager.writer().write(b"\r");
                return;
            }
            if tries > 0 {
                ctx.spawn(
                    Timer::after(Duration::from_millis(250)),
                    move |view, _, ctx| confirm(view, tries - 1, ctx),
                );
            }
        }
        ctx.spawn(
            Timer::after(Duration::from_millis(delay as u64 + 300)),
            |view, _, ctx| confirm(view, 16, ctx),
        );
        ctx.notify();
    }
}

/// Claude Code's models, listed once per run by asking a throwaway
/// `claude` (in a scratch folder, no message sent, so no conversation is
/// made). `None` until the answer is in.
/// Claude Code's models for the chat's picker, at once: its own list when
/// known (this run or saved), else the bundled catalog, after its default.
fn claude_models() -> Option<Vec<dragent_acp::Choice>> {
    Some(instant_choices("claude"))
}

/// The choice a reply's model (`claude-opus-5-5`) belongs to: itself when
/// listed, else its family's alias (`opus`), else the id as it is.
fn claude_choice_for(choices: &[dragent_acp::Choice], model: &str) -> String {
    if choices.iter().any(|c| c.id == model) {
        return model.to_string();
    }
    ["opus", "sonnet", "haiku", "fable"]
        .into_iter()
        .find(|family| model.contains(family) && choices.iter().any(|c| c.id == *family))
        .map(str::to_string)
        .unwrap_or_else(|| model.to_string())
}

/// The model of the latest reply in a Claude Code transcript (its last part
/// is enough: replies name their model).
pub(super) fn last_claude_model(path: &std::path::Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(512 * 1024)))
        .ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    let tail = String::from_utf8_lossy(&tail);
    let key = "\"model\":\"claude-";
    let at = tail.rfind(key)? + "\"model\":\"".len();
    let rest = &tail[at..];
    Some(rest[..rest.find('"')?].to_string())
}

#[cfg(test)]
mod model_tests {
    use super::*;

    fn choices(ids: &[&str]) -> Vec<dragent_acp::Choice> {
        ids.iter()
            .map(|id| dragent_acp::Choice {
                id: id.to_string(),
                name: id.to_string(),
                description: None,
            })
            .collect()
    }

    #[test]
    fn a_replys_model_maps_to_its_listed_choice() {
        let list = choices(&["default", "opus", "sonnet", "haiku", "claude-sonnet-5"]);
        assert_eq!(
            claude_choice_for(&list, "claude-opus-5-5"),
            "opus",
            "the family's alias"
        );
        assert_eq!(
            claude_choice_for(&list, "claude-sonnet-5"),
            "claude-sonnet-5",
            "listed as itself"
        );
        assert_eq!(
            claude_choice_for(&list, "claude-mystery-1"),
            "claude-mystery-1",
            "unknown: as it is"
        );
    }

    #[test]
    fn the_latest_model_is_read_from_the_transcripts_end() {
        let path = std::env::temp_dir().join(format!("claude-model-{}.jsonl", std::process::id()));
        std::fs::write(
            &path,
            "{\"message\":{\"model\":\"claude-opus-5-5\"}}\n{\"type\":\"user\"}\n{\"message\":{\"model\":\"claude-haiku-5-5\",\"id\":\"m\"}}\n",
        )
        .unwrap();
        assert_eq!(
            last_claude_model(&path).as_deref(),
            Some("claude-haiku-5-5")
        );
        std::fs::remove_file(&path).ok();
    }
}
