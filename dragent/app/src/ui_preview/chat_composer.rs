//! Preview scenes for an agent chat's message box, each on a fresh box with
//! made-up sample state.

use std::path::PathBuf;

use dragent_host::chat::{Access, Chat, ChatState, Waiting};
use uuid::Uuid;
use warpui::elements::{Align, ChildView, ConstrainedBox, Container, Element};
use warpui::{TypedActionView as _, UpdateView as _, ViewContext};
use warpui_core::keymap::Keystroke;

use crate::chat::composer::{
    ChatComposer, ComposerAction, ComposerFonts, ComposerState, Menu, MenuChoice,
};
use crate::theme::Theme;

const WIDE: f32 = 760.0;
const NARROW: f32 = 400.0;
/// The narrowest the panes get beside the right sidebar.
const TINY: f32 = 224.0;

fn theme(dark: bool) -> Theme {
    if dark {
        Theme::dark()
    } else {
        Theme::light()
    }
}

fn choice(id: &str, name: &str, about: Option<&str>) -> MenuChoice {
    MenuChoice {
        id: id.into(),
        name: name.into(),
        about: about.map(str::to_string),
    }
}

pub(super) fn chat() -> Chat {
    Chat {
        id: Uuid::from_u128(1),
        workspace: None,
        folder: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/chat"),
        agent: "claude".into(),
        account: "system".into(),
        session: None,
        title: "Fix the sign-in loop".into(),
        model: Some("opus".into()),
        effort: Some("medium".into()),
        access: Access::Ask,
        created_at_ms: 0,
        updated_at_ms: 0,
        state: ChatState::Idle,
        waiting: Vec::new(),
        paused: None,
            sign_ins: Vec::new(),
            more: Default::default(),
    }
}

fn waiting(n: u128, text: &str) -> Waiting {
    Waiting {
        id: Uuid::from_u128(100 + n),
        text: text.into(),
        files: Vec::new(),
        from: None,
    }
}

fn base() -> ComposerState {
    ComposerState {
        chat: Some(chat()),
        agent: "claude".into(),
        agents: vec![
            choice("claude", "Claude Code", None),
            choice("codex", "Codex", None),
        ],
        models: vec![
            choice("opus", "Opus", Some("For the hardest work")),
            choice("sonnet", "Sonnet", Some("Quick and capable")),
            choice("haiku", "Haiku", Some("Fastest")),
        ],
        model: Some("opus".into()),
        efforts: ["low", "medium", "high", "max"]
            .into_iter()
            .map(|id| {
                let name = crate::workspace::effort_stop_label(id);
                choice(id, &name, None)
            })
            .collect(),
        effort: Some("medium".into()),
        access: Access::Ask,
        context: Some(memory()),
        folder: chat().folder,
        ..Default::default()
    }
}

fn memory() -> crate::chat::composer::Memory {
    let part = |id: &str, tokens| dragent_host::chat::ContextPart {
        id: id.into(),
        name: id.into(),
        tokens,
    };
    crate::chat::composer::Memory {
        used: 84_000,
        size: 200_000,
        parts: vec![
            part("system_prompt", 3_600),
            part("system_tools", 10_400),
            part("skills", 9_000),
            part("messages", 61_000),
        ],
    }
}

fn new_chat() -> ComposerState {
    ComposerState {
        chat: None,
        context: None,
        place: Some(crate::chat::composer::Place {
            computer: "This Mac".into(),
            project: "acme-app".into(),
            branch: Some("fix/sign-in".into()),
            root: Some("/work/acme-app".into()),
            can_move: true,
        }),
        ..base()
    }
}

fn queued(mut state: ComposerState, paused: Option<&str>) -> ComposerState {
    if let Some(chat) = &mut state.chat {
        chat.waiting = vec![
            waiting(1, "Then add a test for the expired token case"),
            waiting(
                2,
                "After that, update the changelog and the sign-in notes in the guide, \
                 keeping the wording short",
            ),
        ];
        chat.paused = paused.map(str::to_string);
    }
    state
}

const PROMPT: &str = "The sign-in page reloads forever when the session has expired.\n\
                      Find out why and fix it, then run the tests.";

fn set_up(view: &mut ChatComposer, scene: &str, ctx: &mut ViewContext<ChatComposer>) {
    let working = |can_steer| ComposerState {
        working: true,
        can_steer,
        ..base()
    };
    let files = || {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        vec![
            root.join("../brand/dragent-avatar-512.png"),
            root.join("../brand/dragent-icon-light-512.png"),
            root.join("Cargo.toml"),
            root.join("src/chat"),
        ]
    };
    match scene {
        "empty" => view.set_state(new_chat(), ctx),
        "project_menu" => {
            let mut state = new_chat();
            state.place = Some(crate::chat::composer::Place {
                computer: "This Mac".into(),
                project: crate::chat::composer::no_project(),
                branch: None,
                root: None,
                can_move: true,
            });
            state.projects = ["acme-app", "billing", "design-notes", "website"]
                .map(|name| crate::chat::composer::ProjectChoice {
                    root: PathBuf::from("/work").join(name),
                    name: name.into(),
                })
                .to_vec();
            view.set_state(state, ctx);
            view.toggle_menu(Menu::Project, ctx);
        }
        "typing" => {
            view.set_state(new_chat(), ctx);
            view.insert_text(PROMPT, ctx);
        }
        "full" => {
            view.set_state(
                ComposerState {
                    access: Access::Full,
                    ..base()
                },
                ctx,
            );
            view.insert_text("Ship it.", ctx);
        }
        "attachments" => {
            view.set_state(base(), ctx);
            view.attach(files(), ctx);
            view.insert_text("Use these as the reference.", ctx);
        }
        "working" => view.set_state(working(false), ctx),
        "working_typed" => {
            view.set_state(working(true), ctx);
            view.insert_text("Use the existing token helper.", ctx);
        }
        "waiting" => view.set_state(queued(working(true), None), ctx),
        "waiting_files" => {
            view.set_state(queued(working(true), None), ctx);
            view.attach(files(), ctx);
        }
        "editing" => {
            view.set_state(queued(working(true), None), ctx);
            view.handle_action(&ComposerAction::Edit(Uuid::from_u128(101)), ctx);
        }
        "put_aside" => {
            view.set_state(base(), ctx);
            let draft = |text: &str, files: &[&str]| crate::chat::composer::Draft {
                text: text.into(),
                files: files.iter().map(PathBuf::from).collect(),
                ..Default::default()
            };
            view.preview_aside(
                vec![
                    draft("Add a test for the expired token case", &[]),
                    draft("Use these as the reference for the new sign-in page, and keep the spacing of the old one", &["/a.png", "/b.png"]),
                    draft("", &["/notes.md"]),
                ],
                ctx,
            );
        }
        "paused" => view.set_state(queued(base(), Some("you stopped the turn.")), ctx),
        "agent_menu" => {
            view.set_state(new_chat(), ctx);
            view.toggle_menu(Menu::Agent, ctx);
        }
        "fast_menu" => {
            let mut state = base();
            state.fast = true;
            if let Some(chat) = &mut state.chat {
                chat.more.can_go_fast = true;
                chat.more.fast = true;
                chat.more.can_ultracode = true;
            }
            view.set_state(state, ctx);
            view.toggle_menu(Menu::Agent, ctx);
        }
        "fast_on" => {
            let mut state = base();
            state.fast = true;
            if let Some(chat) = &mut state.chat {
                chat.more.can_go_fast = true;
                chat.more.fast = true;
            }
            view.set_state(state, ctx);
            view.insert_text("Ship it.", ctx);
        }
        "snooze_menu" => {
            view.set_state(base(), ctx);
            view.toggle_menu(Menu::Snooze, ctx);
        }
        "agent_picker" => {
            let mut state = new_chat();
            state.agents = dragent_acp::agents::AGENTS
                .iter()
                .map(|known| choice(known.id, known.name, None))
                .collect();
            state.installed_agents = Some(
                ["claude", "codex"].into_iter().map(str::to_string).collect(),
            );
            view.set_state(state, ctx);
            view.toggle_menu(Menu::Agent, ctx);
            ctx.update_view(&view.filter_editor, |editor, ctx| editor.set_text("co", ctx));
        }
        // Only agents that are switched on and signed in show; the second has
        // a model without effort levels.
        "signed_out_menu" | "no_effort_menu" => {
            let mut state = new_chat();
            state.agents = dragent_acp::agents::AGENTS
                .iter()
                .map(|known| choice(known.id, known.name, None))
                .collect();
            let installed = ["claude", "codex", "opencode", "gemini", "qwen", "auggie"];
            state.installed_agents = Some(installed.into_iter().map(str::to_string).collect());
            state.signed_out_agents = ["gemini", "qwen", "auggie"].into_iter().map(str::to_string).collect();
            state.agent = "opencode".into();
            state.models = vec![
                choice("opencode/big-pickle", "Big Pickle", None),
                choice("opencode-go/gpt-6-luna", "GPT-6 Luna", None),
                choice("opencode-go/glm-5.4", "GLM-5.4", None),
            ];
            state.model = Some("opencode-go/gpt-6-luna".into());
            state.effort = Some("high".into());
            if scene == "no_effort_menu" {
                state.model = Some("opencode/big-pickle".into());
                state.effort = None;
                state.efforts.clear();
                state.no_effort = true;
            }
            view.set_state(state, ctx);
            view.toggle_menu(Menu::Agent, ctx);
        }
        "access_menu" => {
            view.set_state(base(), ctx);
            view.toggle_menu(Menu::Access, ctx);
        }
        "model_menu" => {
            view.set_state(base(), ctx);
            view.toggle_menu(Menu::Agent, ctx);
        }
        "model_filter" => {
            let mut state = base();
            state.models.extend(
                (1..=12).map(|n| choice(&format!("extra-{n}"), &format!("Model {n}"), None)),
            );
            view.set_state(state, ctx);
            view.toggle_menu(Menu::Agent, ctx);
        }
        "effort_menu" => {
            view.set_state(
                ComposerState {
                    accounts: ["system", "work", "home"]
                        .map(|id| crate::chat::composer::Account {
                            id: id.into(),
                            name: format!("Claude · {id}"),
                            accent: (id == "work").then(|| "blue".into()),
                        })
                        .into(),
                    account: "system".into(),
                    ..new_chat()
                },
                ctx,
            );
            view.toggle_menu(Menu::Agent, ctx);
        }
        "mention" => {
            view.set_state(base(), ctx);
            let files = [
                "src/sign_in.rs",
                "src/session.rs",
                "docs/sign-in.md",
                "Cargo.toml",
            ]
            .map(PathBuf::from);
            let mut rows = crate::terminal::view::chat_mentions::source_rows("", &[]);
            rows.extend(crate::terminal::view::chat_mentions::at_candidates(
                "",
                &files,
                &chat().folder,
                &[],
            ));
            view.preview_mention(rows, ctx);
        }
        "quote_comment" => {
            view.set_state(base(), ctx);
            view.quote("The guard sends the person back before the token is refreshed.", ctx);
            view.quote("All 41 tests pass.", ctx);
            view.insert_text("Fix the first one.", ctx);
            view.handle_action(&ComposerAction::CommentQuote(0), ctx);
        }
        "skills" => {
            view.set_state(base(), ctx);
            let skills = [
                ("code-review", "Reviews the changes in depth and lists what is wrong"),
                ("release-notes", "Writes the notes for a release. Use it when a version is about to go out, when somebody asks what changed since the last one, or when a list of merged work has to be turned into words that people outside the team will read"),
                ("tidy", "Tidies up after a change"),
            ]
            .map(|(name, about)| (name.to_string(), about.to_string()));
            view.preview_named('$', &skills, &[], ctx);
        }
        "pulls" => {
            view.set_state(base(), ctx);
            let pulls = [
                (212, "Stop the sign-in page from reloading forever", "fix/sign-in"),
                (208, "Faster search over large projects", "search"),
                (199, "Docs: how to set up billing", "docs"),
            ]
            .map(|(number, title, branch)| {
                serde_json::from_value(serde_json::json!({
                    "kind": "PullRequest",
                    "identifier": format!("#{number}"),
                    "title": title,
                    "url": format!("https://example.com/pull/{number}"),
                    "number": number,
                    "head_branch": branch,
                }))
                .expect("a pull request")
            });
            view.preview_named('#', &[], &pulls, ctx);
        }
        "others" => {
            let mut state = base();
            state.can_ask_others = true;
            view.set_state(state, ctx);
            view.insert_text("Why does the sign-in page reload forever?", ctx);
            let other = |agent: &str, model: &str, name: &str| crate::chat::composer::Other {
                agent: agent.into(),
                model: Some(model.into()),
                name: name.into(),
            };
            view.preview_others(vec![other("claude", "sonnet", "Sonnet")], ctx);
        }
        "formatted" => {
            view.set_state(
                ComposerState {
                    live_formatting: true,
                    ..base()
                },
                ctx,
            );
            let text = "## Sign-in loop\nThe page **reloads forever** when the session is *old*, so `refresh()` never runs and the person is sent back, **again and again**, to where they began.\n1. Find the guard\n2. Fix it\n> Keep the wording short\n```rust\nfn refresh() -> bool { false }\n```\nThen run **all** tests in `a.rs`, `b.rs`, `c.rs` and **d**, `e.rs`, `f.rs`, **g** and `h.rs`, *i*, `j.rs` and **k** again, `l.rs`, **m**, `n.rs`";
            view.insert_text(text, ctx);
            view.preview_wrap(WIDE - 50.0, ctx);
        }
        "context" => {
            view.set_state(base(), ctx);
            view.preview_context(ctx);
        }
        "slash" => {
            let mut state = base();
            state.sent = vec!["Fix the sign-in loop".into()];
            if let Some(chat) = &mut state.chat {
                chat.more.can_go_fast = true;
            }
            let command = |name: &str, about: &str, hint: Option<&str>, skill: bool| {
                dragent_host::chat::AgentCommand {
                    name: name.into(),
                    about: about.into(),
                    hint: hint.map(str::to_string),
                    skill,
                }
            };
            state.commands = vec![
                command("review", "Review the changed files", Some("<file>"), false),
                command("release-notes", "Write the release notes", None, false),
                command("reviewer", "Reviews code, in depth", None, true),
                command("tidy", "Tidy up after a change", None, true),
            ];
            view.set_state(state, ctx);
            view.preview_slash(ctx);
        }
        "keyboard" => {
            view.set_state(queued(working(true), None), ctx);
            let tab = ComposerAction::Key(Keystroke::parse("tab").expect("a key"));
            view.handle_action(&tab, ctx);
        }
        "narrow" => {
            view.set_state(new_chat(), ctx);
            view.insert_text(PROMPT, ctx);
            view.preview_wrap(NARROW - 32.0, ctx);
        }
        "tiny_working" => view.set_state(working(true), ctx),
        "narrow_working" => {
            view.set_state(
                queued(
                    ComposerState {
                        access: Access::Full,
                        ..working(true)
                    },
                    None,
                ),
                ctx,
            );
            view.insert_text("And check the phone app too.", ctx);
        }
        _ => view.set_state(base(), ctx),
    }
}

impl super::Preview {
    /// A fresh box in the scene's state.
    pub(super) fn prepare_chat_composer(
        &mut self,
        scene: &'static str,
        dark: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let (ui, mono) = (self.ui, self.code);
        let composer = ctx.add_typed_action_view(|ctx| {
            ChatComposer::new(theme(dark), ComposerFonts { ui, mono }, ctx)
        });
        ctx.update_view(&composer, |view, ctx| set_up(view, scene, ctx));
        self.chat_composer = Some(composer);
        ctx.notify();
    }

    pub(super) fn chat_composer_preview(&self, scene: &str, dark: bool) -> Box<dyn Element> {
        let theme = theme(dark);
        let width = if scene.starts_with("narrow") {
            NARROW
        } else if scene.starts_with("tiny") {
            TINY
        } else {
            WIDE
        };
        let mut column = ConstrainedBox::new(warpui::elements::Empty::new().finish());
        if let Some(composer) = &self.chat_composer {
            column = ConstrainedBox::new(ChildView::new(composer).finish()).with_width(width);
        }
        Container::new(Align::new(column.finish()).bottom_center().finish())
            .with_background_color(theme.pane_surface())
            .with_uniform_padding(24.0)
            .finish()
    }
}
