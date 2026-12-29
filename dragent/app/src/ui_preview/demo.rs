//! Sample-only capture fixtures. These views never sign in, dial SSH, run a
//! scheduler, or execute an agent. Feature pages use the production renderers.
use super::*;
use crate::settings::{SettingsSection, SettingsView};
use crate::workspace::project_sidebar::{
    GitPanelState, ProjectSidebarModel, ProjectSidebarView, ReviewCheck, ReviewCheckStatus,
    ReviewComment, ReviewPrState, ReviewPullRequest, SidebarTab,
};
use warpui::elements::{ChildView, CrossAxisAlignment, Expanded, Flex, MainAxisSize, Text};
use warpui::{UpdateModel, ViewContext};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum DemoScene {
    Terminal,
    Solo,
    SoloBusy,
    Coordinate,
    Machines,
    MachinesLight,
    MachineSystem,
    MachineSystemLight,
    MachineAgents,
    Editor,
    EditorFind {
        matches: usize,
    },
    Diff,
    Review,
    /// The sidebar's Search tab with every field filled in.
    SidebarSearch,
    /// Source Control with its file filter filled in.
    SidebarGitFilter,
    Automations,
    Accounts,
    Models,
    Mcp,
    Skills,
    Notifications,
    Appearance,
    Privacy,
    /// A settings section with the editors it creates when opened. Its other
    /// on-open work (refreshes, account fetches) is skipped: some of it starts
    /// background services by relaunching the current executable, which here
    /// is the preview itself.
    Settings(SettingsSection),
    /// A settings section in a named state (see [`settings_state`]), e.g. with
    /// a picker or an editor open.
    SettingsAfter(SettingsSection, &'static str),
}

/// Real folders for the preview's projects, so the project settings page has
/// a repository to read: `acme-app` has a remote and a commands file,
/// `design-system` has neither.
fn preview_project_root(name: &str) -> PathBuf {
    std::env::temp_dir()
        .join("dragent-preview-projects")
        .join(name)
}

fn prepare_preview_projects() {
    let acme = preview_project_root("acme-app");
    let _ = std::fs::create_dir_all(acme.join(".git"));
    let _ = std::fs::create_dir_all(acme.join(".dragent"));
    let _ = std::fs::write(
        acme.join(".git/config"),
        "[remote \"origin\"]\n\turl = git@github.com:acme/acme-app.git\n",
    );
    let _ = std::fs::write(
        acme.join(".dragent/workspace.json"),
        r#"{
  "version": 1,
  "init": [{"shell": "pnpm install"}, {"shell": "pnpm db:migrate"}],
  "launch": {"dev": {"steps": [{"shell": "docker compose up -d db"}, {"shell": "pnpm dev"}], "ready": {"port": 3000}}},
  "cleanup": [{"shell": "docker compose down"}],
  "env_required": ["DATABASE_URL", "STRIPE_KEY"],
  "copy": [{"from_example": ".env.example", "to": ".env"}, {"from": ".env.local", "to": ".env.local"}]
}
"#,
    );
    let _ = std::fs::create_dir_all(preview_project_root("design-system"));
    crate::settings::RepoSettingsStore::set(
        &acme,
        crate::settings::RepoSettings {
            display_name: Some("Acme app".into()),
            color: Some("#3780e9".into()),
            base_ref: Some("main".into()),
            identity: Some("Ada Lovelace <ada@acme.dev>".into()),
            symlink_paths: vec!["node_modules".into(), ".next/cache".into()],
            default_agent: Some("claude".into()),
            dev_command: Some("pnpm dev".into()),
            ..Default::default()
        },
    );
}

fn sample_projects() -> Vec<crate::settings::ProjectSettingsEntry> {
    prepare_preview_projects();
    let project = |name: &str, path: PathBuf, machine: &str, workspaces, hidden| {
        crate::settings::ProjectSettingsEntry {
            origin: crate::settings::project_config::origin_url(&path),
            root: path.clone(),
            name: name.into(),
            path: path.display().to_string(),
            machine: machine.into(),
            remote: machine != "This computer",
            workspaces,
            groups: 0,
            hidden,
            in_sidebar: !hidden,
        }
    };
    vec![
        project(
            "Acme app",
            preview_project_root("acme-app"),
            "This computer",
            3,
            false,
        ),
        project(
            "design-system",
            preview_project_root("design-system"),
            "This computer",
            1,
            false,
        ),
        project(
            "marketing-site",
            PathBuf::from("/demo/code/marketing-site"),
            "This computer",
            0,
            true,
        ),
        project(
            "payments-api",
            PathBuf::from("/srv/payments-api"),
            "Development server",
            2,
            false,
        ),
    ]
}

/// The clicks that put a settings page into a named preview state.
fn settings_state(state: &str) -> Vec<crate::settings::SettingsAction> {
    use crate::settings::agent_accounts::AccountAction;
    use crate::settings::integrations::{IntegrationAction, IntegrationsTab};
    use crate::settings::SettingsAction as A;
    match state.trim_end_matches("_light") {
        "theme_editor" => {
            return vec![A::OpenThemeEditor {
                family: None,
                duplicate: false,
            }]
        }
        "theme_editor_advanced" => {
            return vec![
                A::OpenThemeEditor {
                    family: None,
                    duplicate: false,
                },
                A::ThemeEditorToggleAdvanced,
            ]
        }
        "theme_import" => return vec![A::ImportTheme],
        _ => {}
    }
    if let Some(rest) = state.strip_prefix("project_") {
        use crate::settings::{ProjectPageAction as P, ProjectSection as S};
        let rest = rest.trim_end_matches("_light").trim_end_matches("_dark");
        let (name, section) = match rest {
            "general" | "general_saved" => ("acme-app", S::General),
            "workspaces" => ("acme-app", S::Workspaces),
            "commands" | "commands_unsaved" | "commands_error" => ("acme-app", S::Commands),
            "commands_empty" => ("design-system", S::Commands),
            "files" => ("acme-app", S::Files),
            "defaults" | "defaults_menu" => ("acme-app", S::Defaults),
            "danger" => ("acme-app", S::Danger),
            _ => ("acme-app", S::General),
        };
        let mut actions = vec![
            A::SelectRepoProject(preview_project_root(name)),
            A::ProjectPage(P::Section(section)),
        ];
        if rest == "defaults_menu" {
            actions.push(A::TogglePicker("project_agent".into()));
        }
        return actions;
    }
    match state {
        _ if state.starts_with("accounts") => {
            use crate::settings::agent_accounts::AccountRef;
            let work = AccountRef::Profile(uuid::Uuid::from_u128(2));
            match state.trim_end_matches("_light").trim_end_matches("_dark") {
                // The Add account dialog, as it opens…
                "accounts_add" => vec![A::AgentAccount(AccountAction::StartAdd("claude".into()))],
                // …and after Add with no name or ID.
                "accounts_add_error" => vec![
                    A::AgentAccount(AccountAction::StartAdd("codex".into())),
                    A::AgentAccount(AccountAction::ConfirmAdd),
                ],
                "accounts_new_chat" => vec![A::TogglePicker("new_chat_account".into())],
                "accounts_detail" => vec![
                    A::AgentAccount(AccountAction::Open(work)),
                    A::AgentAccount(AccountAction::ToggleAdvanced),
                ],
                "accounts_detail_default" => {
                    vec![A::AgentAccount(AccountAction::Open(AccountRef::System(
                        "claude".into(),
                    )))]
                }
                "accounts_detail_signed_out" => {
                    vec![A::AgentAccount(AccountAction::Open(AccountRef::Profile(
                        uuid::Uuid::from_u128(6),
                    )))]
                }
                _ => Vec::new(),
            }
        }
        "rebind" => vec![A::StartRebind("new-tab".into())],
        "custom_prefix" => vec![A::SelectBranchPrefix(crate::settings::BranchPrefix::Custom)],
        "integrations_services" => vec![A::Integration(IntegrationAction::Tab(
            IntegrationsTab::Services,
        ))],
        "integrations_tasks" => vec![A::Integration(IntegrationAction::Tab(
            IntegrationsTab::Tasks,
        ))],
        "integrations_agents" => vec![A::Integration(IntegrationAction::Tab(
            IntegrationsTab::Agents,
        ))],
        // The preview before Dragent's entry goes into Cursor's own settings.
        "integrations_tools_confirm" => vec![
            A::Integration(IntegrationAction::Tab(IntegrationsTab::Agents)),
            A::Integration(IntegrationAction::AllowAgentTools(
                crate::agent::mcp_agent_sync::SyncAgent::Cursor,
            )),
        ],
        // The preview before Dragent's skills go into the shared folders.
        "skills_confirm" => vec![A::InstallAgentSkill("dragent-browser".into())],
        "voice_words" => Vec::new(),
        "voice_system" => vec![A::Voice(crate::settings::pages::voice::VoiceAct::UseSystem)],
        "mcp_form" => vec![A::ShowMcpForm(None)],
        "behavior_agents" | "behavior_closed" => Vec::new(),
        "behavior_helper" => vec![A::TogglePicker(crate::settings::pages::terminal_agent::MENU.into())],
        "writer_menu" => vec![A::TogglePicker(crate::settings::pages::commit_agent::MENU.into())],
        "writer_picked" => vec![A::CommitAgent(crate::settings::pages::terminal_agent::TerminalAgentAct::Agent(
            crate::workspace::PromptAgent::OpenCode,
        ))],
        "behavior_picker" => vec![A::TogglePicker("default_agent".into())],
        "computer_reset" => vec![A::RequestComputerPermissionReset],
        "skills_menu" => crate::agent::skill_discovery::skills_for_scope(None)
            .first()
            .map(|skill| {
                vec![
                    A::UpdateProviderKey("skill_search_query".into(), skill.name.clone()),
                    A::TogglePicker(format!("skill-menu:{}", skill.source_path.display())),
                ]
            })
            .unwrap_or_default(),
        "skills_all" => vec![A::ToggleSkillGroup("shared".into())],
        "skills_search" => vec![A::UpdateProviderKey(
            "skill_search_query".into(),
            "computer".into(),
        )],
        "skills_details" => vec![
            A::UpdateProviderKey("skill_search_query".into(), "dragent-computer".into()),
            A::ToggleSkillDetails(
                crate::agent::skill_discovery::built_in_skills()
                    .into_iter()
                    .find(|skill| skill.name == "dragent-computer")
                    .map(|skill| skill.source_path)
                    .unwrap_or_default(),
            ),
        ],
        "skills_empty" => vec![A::UpdateProviderKey(
            "skill_search_query".into(),
            "no-results-for-this-query".into(),
        )],
        "skills_create" => vec![A::ShowSkillCreator],
        "skills_create_error" => vec![A::ShowSkillCreator, A::SaveSkill],
        // Anything else names a picker to open.
        picker => vec![A::TogglePicker(picker.to_string())],
    }
}

pub(super) fn register(ctx: &mut AppContext) {
    // Sample agents found installed, for pages that list installed agents.
    crate::workspace::remember_installed_agents(
        &[
            PromptAgent::Claude,
            PromptAgent::Codex,
            PromptAgent::Gemini,
            PromptAgent::OpenCode,
        ]
        .into_iter()
        .collect(),
    );
    ctx.add_singleton_model(crate::auth::AuthManager::preview);
    ctx.add_singleton_model(crate::settings::OrgStore::new);
    ctx.add_singleton_model(crate::organisation_context::OrganisationContext::preview);
    ctx.add_singleton_model(crate::settings::machines_store::MachinesStore::preview);
    ctx.add_singleton_model(crate::automations::AutomationRuntime::preview);
    let store = crate::settings::machines_store::MachinesStore::handle(ctx);
    ctx.update_model(&store, |store, _| {
        use crate::settings::machines_store::*;
        use dragent_host::{
            machine_registry::Machine,
            remote::{Authentication, SshHost},
        };
        store.registry.machines = vec![Machine {
            id: "demo-server".into(),
            connection: SshHost {
                host: "192.0.2.42".into(),
                name: "Development server".into(),
                proxy_jump: None,
                user: Some("developer".into()),
                port: Some(22),
                identity_file: Some("~/.ssh/id_ed25519".into()),
                config_file: None,
                forward_agent: false,
                authentication: Authentication::Key,
                proxy_command: None,
                identity_agent: None,
            },
        }];
        let mut conn = MachineConnection::default();
        conn.ssh = SshState::Connected;
        conn.runtime = RuntimeState::Running;
        conn.version = Some(dragent_host::protocol::PROTOCOL_VERSION);
        conn.environment = Some(Environment {
            home: "/home/developer".into(),
            shell: "/bin/bash".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            tools: vec![
                ("git".into(), true),
                ("node".into(), true),
                ("claude".into(), true),
                ("codex".into(), true),
            ],
        });
        conn.metrics = Some(Metrics {
            cpu_percent: 12.0,
            memory_used: 3_000_000_000,
            memory_total: 16_000_000_000,
            disk_used: 24_000_000_000,
            disk_total: 128_000_000_000,
            uptime_seconds: 172_800,
        });
        store.set_preview_connection("demo-server".into(), conn);
    });
}

pub(super) struct DemoViews {
    settings: ViewHandle<SettingsView>,
    automations: ViewHandle<crate::automations::view::AutomationsView>,
    editor: ViewHandle<InputEditor>,
    prompt: ViewHandle<InputEditor>,
    review: ViewHandle<ProjectSidebarView>,
    browser: ViewHandle<crate::browser::BrowserView>,
    mono: FamilyId,
}

/// The screens of a themed whole-window preview.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ThemedScreen {
    /// Home with a terminal pane, an editor pane and the right sidebar.
    Home,
    /// Home with a browser pane.
    Browser,
    Settings,
    Automations,
}

impl ThemedScreen {
    pub(super) fn window(self) -> crate::workspace::WindowPreviewScreen {
        use crate::workspace::WindowPreviewScreen;
        match self {
            Self::Home | Self::Browser => WindowPreviewScreen::Home,
            Self::Settings => WindowPreviewScreen::Settings,
            Self::Automations => WindowPreviewScreen::Automations,
        }
    }
}

const CODE: &str = "import { randomBytes, createHash } from 'node:crypto';\nimport { db } from './database';\nimport { sendEmail } from './mail';\n\n/** Invite a teammate without storing a reusable plaintext token. */\nexport async function inviteTeammate(email: string, organizationId: string) {\n  const normalizedEmail = email.trim().toLowerCase();\n  const token = randomBytes(32).toString('hex');\n  const tokenHash = createHash('sha256').update(token).digest('hex');\n\n  const invitation = await db.invitation.create({\n    data: {\n      email: normalizedEmail,\n      organizationId,\n      tokenHash,\n      expiresAt: new Date(Date.now() + 24 * 60 * 60 * 1000),\n    },\n  });\n\n  await sendEmail({\n    to: normalizedEmail,\n    subject: 'You are invited to Acme',\n    template: 'team-invitation',\n    variables: { invitationUrl: `/accept-invite?token=${token}` },\n  });\n\n  return { id: invitation.id, email: normalizedEmail };\n}\n";

impl DemoViews {
    pub(super) fn recording_prompt(&self) -> ViewHandle<InputEditor> {
        self.prompt.clone()
    }
    pub fn new(ctx: &mut ViewContext<Preview>, ui: FamilyId, mono: FamilyId, theme: Theme) -> Self {
        let id = ctx.view_id();
        let settings =
            ctx.add_typed_action_view(|c| SettingsView::new(c, id, ui, "/demo/acme-app".into()));
        ctx.update_view(&settings, |view, c| {
            view.theme_id = "dark".into();
            view.app_settings = crate::settings::AppSettings::default();
            view.projects = sample_projects();
            view.projects_org = dragent_paths::organisation_id();
            view.app_settings.git.open_in_apps = vec!["Cursor".into(), "VS Code".into()];
            view.integrations.statuses = sample_statuses();
            view.integrations.server = true;
            view.integrations.admin = true;
            {
                use crate::agent::mcp_agent_sync::SyncAgent;
                view.integrations.agents_present =
                    vec![SyncAgent::ClaudeCode, SyncAgent::Codex, SyncAgent::Gemini];
            }
            // This computer: Claude's default login signed out, a signed-in
            // Work account with usage, a turned-off Personal account, Codex
            // signed in and Cursor still being checked; one remote machine.
            view.agent_accounts.selected = None;
            view.agent_accounts.snapshots = preview_accounts();
            view.agent_accounts.usage = preview_account_usage();
            c.notify();
        });
        let automations = ctx.add_typed_action_view(|c| {
            crate::automations::view::AutomationsView::new(c, ui, mono, theme)
        });
        ctx.update_view(&automations, |view, c| {
            view.projects = vec![("/demo/acme-app".into(), "Acme app".into())];
            c.notify();
        });
        let editor = ctx.add_typed_action_view(|c| {
            InputEditor::new(
                "",
                mono,
                crate::theme::type_scale::large(),
                theme.main_text(),
                theme.sub_text(),
                theme.accent,
                theme,
                InputMode::MultiLine {
                    key: "demo_source".into(),
                    max_height: 1000,
                },
                c.focus_handle(),
            )
        });
        ctx.update_view(&editor, |view, c| {
            view.set_text(CODE, c);
            view.set_document_path(Some(std::path::Path::new("src/invitations.ts")), c);
        });
        let prompt = super::editor(ctx, ui, theme, "Describe what you want to build…");
        let model = ctx.add_model(|_| ProjectSidebarModel::new());
        let review = ctx.add_typed_action_view(|c| {
            ProjectSidebarView::new(model, id, theme, ui, mono, Default::default(), c)
        });
        ctx.update_view(&review, |view,c| {
            view.sidebar_tab = SidebarTab::Review;
            view.open_sidebar_tabs = SidebarTab::ALL.to_vec();
            view.review_pr = ReviewPrState { pr: Some(ReviewPullRequest { number: 128, title: "Add secure team invitations".into(), url:"https://github.com/example/acme/pull/128".into(), state:"open".into(), review_decision:"approved".into(), base_branch:"main".into(), head_branch:"feat/team-invites".into(), checks: vec![
                ReviewCheck {name:"Tests".into(),status:ReviewCheckStatus::Success,url:None,duration_text:Some("42s".into())},
                ReviewCheck {name:"Build".into(),status:ReviewCheckStatus::Success,url:None,duration_text:Some("18s".into())},
                ReviewCheck {name:"Lint".into(),status:ReviewCheckStatus::Success,url:None,duration_text:Some("8s".into())},
            ] }), comments:vec![ReviewComment { id:"demo-thread".into(),author:"Reviewer".into(),body:"Please cover expired invitations and make the acceptance action idempotent.".into(),path:Some("src/invitations.ts".into()),line:Some(16),kind:"review".into(),..Default::default()}], error:None,non_git_folder:false,loading_pr:false,loading_comments:false };
            c.notify();
        });
        let browser = ctx.add_typed_action_view(|c| {
            let owner = dragent_workspace_model::BrowserOwner {
                organisation: "preview".into(),
                project_id: dragent_workspace_model::ProjectId::new(),
                workspace_id: uuid::Uuid::new_v4(),
            };
            let url = dragent_workspace_model::BrowserUrl::parse("https://example.com/")
                .expect("valid url");
            crate::browser::BrowserView::new(
                dragent_workspace_model::BrowserPaneSession::new(owner, url),
                None,
                theme,
                ui,
                c,
            )
        });
        Self {
            settings,
            automations,
            editor,
            prompt,
            review,
            browser,
            mono,
        }
    }
    pub fn prepare(&mut self, scene: DemoScene, ctx: &mut ViewContext<Preview>) {
        if let DemoScene::Settings(section) | DemoScene::SettingsAfter(section, _) = scene {
            use warpui::TypedActionView as _;
            let actions = match scene {
                // Mobile states are sample data, not clicks: its actions call the server.
                DemoScene::SettingsAfter(SettingsSection::Mobile, _) => Vec::new(),
                DemoScene::SettingsAfter(_, state) => settings_state(state),
                _ => Vec::new(),
            };
            let auth = crate::auth::AuthManager::handle(ctx);
            ctx.update_model(&auth, |auth, _| {
                auth.preview_set_signed_in(matches!(
                    scene,
                    DemoScene::SettingsAfter(SettingsSection::Mobile, _)
                ));
            });
            ctx.update_view(&self.settings, |view, c| {
                view.section = section;
                if section == SettingsSection::Usage {
                    view.usage = crate::settings::usage::preview_state();
                }
                if let DemoScene::SettingsAfter(SettingsSection::Mobile, state) = scene {
                    view.preview_mobile_state(state, c);
                }
                view.open_picker = None;
                view.theme_editor = None;
                view.theme_import = None;
                view.theme_removal = None;
                crate::theme::Theme::set_preview(None);
                // Editors take their colours when made: rebuild them per scene.
                view.repo_editors.clear();
                view.project_page.root = None;
                view.project_page.just_saved = None;
                view.theme_id = if matches!(scene, DemoScene::SettingsAfter(_, state) if state.ends_with("_light")) {
                    "light"
                } else {
                    "dark"
                }
                .into();
                view.retheme_settings_editors(c);
                // A dialog from an earlier scene would cover this one.
                view.pending_agent_change = None;
                view.mcp_form = None;
                view.skill_draft = None;
                view.expanded_skill = None;
                view.skill_search_query.clear();
                view.skill_groups_expanded.clear();
                view.integrations.open = None;
                view.machines.page = crate::settings::machines::MachinePage::List;
                view.agent_accounts.open = None;
                view.agent_accounts.add = None;
                view.agent_accounts.notice = None;
                view.agent_accounts.advanced_open = false;
                view.agent_accounts.snapshots = preview_accounts();
                match section {
                    SettingsSection::General | SettingsSection::VersionControl => {
                        view.ensure_git_editors(c)
                    }
                    SettingsSection::ComputerUse => view.refresh_computer_permissions(c),
                    SettingsSection::Voice => {
                        view.ensure_voice_fields(c);
                        view.voice_page.microphones = vec![("desk".into(), "Desk microphone".into())];
                    }
                    SettingsSection::CodeIndex => view.ensure_ignore_editor(c),
                    SettingsSection::Projects => view.keep_project_selected(c),
                    _ => {}
                }
                if matches!(scene, DemoScene::SettingsAfter(SettingsSection::Voice, "voice_words")) {
                    view.app_settings.voice.words = vec![
                        crate::settings::voice_settings::Word {
                            word: "Kubernetes".into(),
                            heard_as: vec!["cooper netties".into()],
                        },
                    ];
                }
                for action in &actions {
                    view.handle_action(action, c);
                }
                if let DemoScene::SettingsAfter(SettingsSection::Projects, state) = scene {
                    use crate::settings::ProjectPageAction as P;
                    let state = state.trim_end_matches("_light").trim_end_matches("_dark");
                    let root = view.selected_repo_project.clone().expect("a project is picked");
                    view.project_page.just_saved = None;
                    match state {
                        "project_general_saved" => view.note_project_saved(&root, "display_name"),
                        "project_commands_unsaved" => {
                            view.project_page.draft.setup.push_str("\npnpm build");
                            view.project_page.draft.env.push("SENTRY_DSN".into());
                        }
                        "project_commands_error" => {
                            view.project_page.draft.setup.push_str("\npnpm build");
                            view.project_page.draft.copy.push(crate::settings::project_config::CopyRow {
                                from: ".env.production".into(),
                                to: "../outside/.env".into(),
                                example: false,
                            });
                            view.handle_action(&crate::settings::SettingsAction::ProjectPage(P::Save), c);
                            assert!(!view.project_page.errors.is_empty(), "an escaping path must be refused");
                        }
                        _ => {}
                    }
                }
                match scene {
                    DemoScene::SettingsAfter(SettingsSection::AgentSkills, "skills_search") => assert_eq!(view.skill_search_query, "computer", "Search action must reach the skill inventory"),
                    DemoScene::SettingsAfter(SettingsSection::AgentSkills, "skills_empty") => assert_eq!(view.skill_search_query, "no-results-for-this-query"),
                    DemoScene::SettingsAfter(SettingsSection::AgentSkills, "skills_all") => assert!(view.skill_groups_expanded.contains("shared")),
                    DemoScene::SettingsAfter(SettingsSection::AgentSkills, "skills_details") => assert!(view.expanded_skill.is_some()),
                    DemoScene::SettingsAfter(SettingsSection::AgentSkills, "skills_create_error") => assert!(view.skill_draft.is_some() && view.status_message.is_some(), "Invalid input must keep the form open and explain why it cannot be saved"),
                    _ => {}
                }
                if view.section == SettingsSection::AgentSkills {
                    let query = view.skill_search_query.clone();
                    c.update_view(&view.skill_search_editor, |editor, ec| editor.set_text(&query, ec));
                }
                // Behavior's agent sections sit below the fold.
                use warpui_core::units::IntoPixels as _;
                let behavior = matches!(scene, DemoScene::SettingsAfter(_, state) if (state.starts_with("behavior") && !matches!(state, "behavior_helper" | "behavior_closed_light")) || state.starts_with("accounts_new_chat"));
                // Appearance's Typography group sits under the theme grid.
                let typography = matches!(scene, DemoScene::SettingsAfter(_, state) if state.starts_with("typography"));
                let writer = matches!(scene, DemoScene::SettingsAfter(_, state) if state.starts_with("writer"));
                let offset = if behavior || writer { 880.0 } else if typography { 1900.0 } else { 0.0 };
                view.content_scroll.scroll_to(offset.into_pixels());
                c.notify();
            });
            return;
        }
        let section = match scene {
            DemoScene::Machines
            | DemoScene::MachinesLight
            | DemoScene::MachineSystem
            | DemoScene::MachineSystemLight
            | DemoScene::MachineAgents => Some(SettingsSection::Machines),
            DemoScene::Accounts => Some(SettingsSection::AgentAccounts),
            DemoScene::Models => Some(SettingsSection::AgentModels),
            DemoScene::Mcp => Some(SettingsSection::AgentMcp),
            DemoScene::Skills => Some(SettingsSection::AgentSkills),
            DemoScene::Notifications => Some(SettingsSection::Notifications),
            DemoScene::Appearance => Some(SettingsSection::Appearance),
            DemoScene::Privacy => Some(SettingsSection::Privacy),
            _ => None,
        };
        if let Some(section) = section {
            ctx.update_view(&self.settings, |view, c| {
                view.section = section;
                // The settings view reads its theme from `theme_id` (and its
                // editors cache colours at construction): switch both, as
                // `prepare_window_screen` does for `window_home_light`.
                crate::theme::Theme::set_preview(None);
                let theme_id = if matches!(
                    scene,
                    DemoScene::MachinesLight | DemoScene::MachineSystemLight
                ) {
                    "light"
                } else {
                    "dark"
                };
                view.follow_theme(theme_id, c);
                view.sync_machine_inputs(c);
                // The machines page's limit/routing fields are task-host
                // editors, which `follow_theme` does not re-theme.
                let themed = view.theme();
                let ui_font = view.ui_font;
                view.task_hosts.sync_inputs(themed, ui_font, c);
                view.machines.page =
                    if matches!(scene, DemoScene::Machines | DemoScene::MachinesLight) {
                        crate::settings::machines::MachinePage::List
                    } else {
                        crate::settings::machines::MachinePage::Detail("demo-server".into())
                    };
                view.machines.tab = if scene == DemoScene::MachineAgents {
                    crate::settings::machines::MachineTab::Agents
                } else {
                    crate::settings::machines::MachineTab::System
                };
                c.notify();
            });
        }
        if matches!(
            scene,
            DemoScene::Solo | DemoScene::SoloBusy | DemoScene::Coordinate
        ) {
            ctx.update_view(&self.prompt,|e,c| e.set_text("Add secure team invitations. Cover expiry, retries, and duplicate requests. Review the change and verify it end to end.",c));
        }
        if matches!(
            scene,
            DemoScene::SidebarSearch | DemoScene::SidebarGitFilter
        ) {
            ctx.update_view(&self.review, |view, c| {
                if scene == DemoScene::SidebarSearch {
                    view.sidebar_tab = SidebarTab::Search;
                    view.open_sidebar_tabs = SidebarTab::ALL.to_vec();
                    view.global_search_replace_open = true;
                    view.global_search_details_open = true;
                    for (editor, text) in [
                        (view.global_search_query_editor.clone(), "inviteTeammate"),
                        (view.global_search_replace_editor.clone(), "inviteMember"),
                        (view.global_search_include_editor.clone(), "src/**/*.ts"),
                        (view.global_search_exclude_editor.clone(), "node_modules"),
                    ] {
                        c.update_view(&editor, |e, ec| e.set_text(text, ec));
                    }
                } else {
                    view.sidebar_tab = SidebarTab::SourceControl;
                    view.open_sidebar_tabs = SidebarTab::ALL.to_vec();
                    let editor = view.git_filter_editor.clone();
                    c.update_view(&editor, |e, ec| e.set_text("invitations", ec));
                }
                c.notify();
            });
        }
        if let DemoScene::EditorFind { matches } = scene {
            ctx.update_view(&self.review, |view, c| {
                c.update_view(&view.buffer_search_editor, |editor, ec| {
                    editor.set_text("h", ec)
                });
                view.buffer_search_matches = (0..matches).map(|n| n..n + 1).collect();
                view.buffer_search_active = Some(if matches == 312 { 287 } else { matches - 1 });
                view.buffer_search_error = None;
                view.buffer_replace_open = true;
                c.notify();
            });
        }
        if matches!(
            scene,
            DemoScene::Editor | DemoScene::Diff | DemoScene::Review
        ) {
            ctx.update_view(&self.editor, |view, c| {
                view.set_text(CODE, c);
                if scene == DemoScene::Diff {
                    let before = CODE
                        .replace(
                            "  const tokenHash = createHash('sha256').update(token).digest('hex');",
                            "  const tokenHash = token;",
                        )
                        .replace("24 * 60 * 60 * 1000", "7 * 24 * 60 * 60 * 1000");
                    view.set_git_diff_projection(
                        Some((
                            dragent_document::DocumentDiff::between(&before, CODE),
                            before.lines().count(),
                            CODE.lines().count(),
                            true,
                        )),
                        c,
                    );
                } else {
                    view.set_git_diff_projection(None, c);
                }
            });
        }
    }
    /// Ready the screen a whole-window preview shows, in the given theme.
    pub fn prepare_window_screen(
        &mut self,
        screen: crate::workspace::WindowPreviewScreen,
        dark: bool,
        ctx: &mut ViewContext<Preview>,
    ) {
        use crate::workspace::WindowPreviewScreen;
        let theme = if dark { Theme::dark() } else { Theme::light() };
        match screen {
            WindowPreviewScreen::Home => {}
            WindowPreviewScreen::Automations => {
                ctx.update_view(&self.automations, |view, c| {
                    view.set_theme(theme, c)
                });
            }
            WindowPreviewScreen::Settings => {
                self.prepare(DemoScene::Settings(SettingsSection::General), ctx);
                ctx.update_view(&self.settings, |view, c| {
                    view.follow_theme(if dark { "dark" } else { "light" }, c);
                });
            }
        }
    }

    /// Ready a themed whole-window preview: every real view on `theme_id`.
    pub(super) fn prepare_themed_window(
        &mut self,
        screen: ThemedScreen,
        theme_id: &'static str,
        ctx: &mut ViewContext<Preview>,
    ) {
        let theme = Theme::from_id(theme_id);
        match screen {
            ThemedScreen::Home => {
                ctx.update_view(&self.editor, |view, c| view.set_theme(theme, c));
                ctx.update_view(&self.review, |view, c| view.set_theme(theme, c));
            }
            ThemedScreen::Browser => {
                ctx.update_view(&self.browser, |view, c| view.set_theme(theme, c));
            }
            ThemedScreen::Automations => {
                ctx.update_view(&self.automations, |view, c| {
                    view.set_theme(theme, c)
                });
            }
            ThemedScreen::Settings => {
                self.prepare(DemoScene::Settings(SettingsSection::General), ctx);
                ctx.update_view(&self.settings, |view, c| {
                    view.follow_theme(theme_id, c);
                });
            }
        }
    }

    /// The content of a themed whole-window preview: real panes laid on the
    /// content surface the way the workspace lays them.
    pub(super) fn themed_window_content(
        &self,
        screen: ThemedScreen,
        ui: FamilyId,
        theme: &Theme,
    ) -> Box<dyn Element> {
        match screen {
            ThemedScreen::Home => {
                let divider = || {
                    ConstrainedBox::new(
                        warpui::elements::Container::new(warpui::elements::Empty::new().finish())
                            .with_background_color(theme.outline())
                            .finish(),
                    )
                    .with_width(1.0)
                    .finish()
                };
                let editor_tab = crate::workspace::ide_chrome::nav_header_bar(
                    Text::new(
                        "invitations.ts".to_string(),
                        ui,
                        crate::theme::type_scale::body(),
                    )
                    .with_color(theme.main_text())
                    .finish(),
                    theme,
                    12.0,
                    12.0,
                    crate::theme::PANEL_HEADER_HEIGHT,
                );
                let editor = Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_child(editor_tab)
                    .with_child(Expanded::new(1.0, ChildView::new(&self.editor).finish()).finish())
                    .finish();
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_child(Expanded::new(1.0, terminal_grid(self.mono, theme)).finish())
                    .with_child(divider())
                    .with_child(Expanded::new(1.2, editor).finish())
                    .with_child(
                        ConstrainedBox::new(ChildView::new(&self.review).finish())
                            .with_width(300.0)
                            .finish(),
                    )
                    .finish()
            }
            ThemedScreen::Browser => ChildView::new(&self.browser).finish(),
            ThemedScreen::Settings => ChildView::new(&self.settings).finish(),
            ThemedScreen::Automations => ChildView::new(&self.automations).finish(),
        }
    }

    /// A start screen on its glow: Start with a project, or (with
    /// `prompt`) the New Workspace prompt for a sample project.
    pub(super) fn ambient_screen(
        &self,
        prompt: bool,
        preview: &Preview,
        theme: &Theme,
    ) -> Box<dyn Element> {
        let ui = preview.ui;
        let screen = if prompt {
            crate::workspace::render_demo_project_prompt(crate::workspace::ProjectPromptProps {
                workspace_view_id: preview.view_id,
                theme,
                ui_font: ui,
                mono_font: self.mono,
                editor: &self.prompt,
                project_root: &PathBuf::from("/demo/acme-app"),
                project_name: "Acme app".into(),
                agent: PromptAgent::Claude,
                team_on: false,
                team_agents: Vec::new(),
                lead_model: Some("Sonnet".into()),
                prompt_effort: None,
                access: None,
                prompt_empty: true,
                busy: false,
                attachment_names: Vec::new(),
                attachment_images: Vec::new(),
                linked_items: Vec::new(),
                task: None,
                attachment_scroll: &preview.scroll,
                servers_scroll: &preview.servers_scroll,
                servers_collapsed: false,
                voice_ui: crate::voice::VoiceUiState::Idle,
                voice_spin: 0,
                notice: None,
                current_branch: Some("main".into()),
                worktree_name: "Worktree".into(),
                environment_open: false,
                local_servers: Vec::new(),
                repository_label: None,
                repository_url: None,
                commit_editor: &self.prompt,
                expanded_repository: None,
                pinned_repositories: &[],
                repo_status: &Default::default(),
                repo_busy: None,
                repos_show_all: false,
                member_bases: &Default::default(),
                changes: None,
                changes_base: None,
                ahead_behind: None,
                device_label: "This Mac".into(),
                machine: None,
                error: None,
                available_width: 880.0,
                mouse_states: &preview.hovers,
            })
        } else {
            crate::workspace::render_project_start(crate::workspace::ProjectStartProps {
                workspace_view_id: preview.view_id,
                theme,
                ui_font: ui,
                editor: &self.editor,
                mode: None,
                has_input: false,
                busy: false,
                error: None,
                active_project: None,
                recent_projects: &[],
                recent_ssh_hosts: &[],
                ssh_config_hosts: &[],
                machines: &[],
                available_width: 880.0,
                mouse_states: &preview.hovers,
            })
        };
        crate::workspace::ambient_background::AmbientBackground::new(screen, theme).finish()
    }

    /// The content of a whole-window preview's screen.
    pub fn window_screen_content(
        &self,
        screen: crate::workspace::WindowPreviewScreen,
        ui: FamilyId,
        theme: &Theme,
    ) -> Box<dyn Element> {
        use crate::workspace::WindowPreviewScreen;
        match screen {
            WindowPreviewScreen::Home => crate::workspace::home_terminal_preview(ui, theme),
            WindowPreviewScreen::Automations => ChildView::new(&self.automations).finish(),
            WindowPreviewScreen::Settings => ChildView::new(&self.settings).finish(),
        }
    }

    pub fn render(
        &self,
        scene: DemoScene,
        preview: &Preview,
        _app: &AppContext,
    ) -> Box<dyn Element> {
        if matches!(
            scene,
            DemoScene::Machines
                | DemoScene::MachinesLight
                | DemoScene::MachineSystem
                | DemoScene::MachineSystemLight
                | DemoScene::MachineAgents
                | DemoScene::Accounts
                | DemoScene::Models
                | DemoScene::Mcp
                | DemoScene::Skills
                | DemoScene::Notifications
                | DemoScene::Appearance
                | DemoScene::Privacy
                | DemoScene::Settings(_)
                | DemoScene::SettingsAfter(..)
        ) {
            return ChildView::new(&self.settings).finish();
        }
        if let DemoScene::EditorFind { .. } = scene {
            let theme = Theme::dark();
            let bar = _app.read_view(&self.review, |view, _| {
                crate::workspace::project_sidebar::render_buffer_search_bar(
                    view, &theme, preview.ui, self.mono,
                )
            });
            return Align::new(ConstrainedBox::new(bar).with_width(565.0).finish()).finish();
        }
        if scene == DemoScene::Automations {
            return ChildView::new(&self.automations).finish();
        }
        let theme = Theme::dark();
        let ui = preview.ui;
        let content = if matches!(
            scene,
            DemoScene::Solo | DemoScene::SoloBusy | DemoScene::Coordinate
        ) {
            crate::workspace::render_demo_project_prompt(crate::workspace::ProjectPromptProps {
                workspace_view_id: preview.view_id,
                theme: &theme,
                ui_font: ui,
                mono_font: self.mono,
                editor: &self.prompt,
                project_root: &PathBuf::from("/demo/acme-app"),
                project_name: "Acme app".into(),
                agent: PromptAgent::Claude,
                team_on: scene == DemoScene::Coordinate,
                team_agents: vec![PromptAgent::Codex, PromptAgent::OpenCode],
                lead_model: Some("Sonnet".into()),
                prompt_effort: None,
                access: None,
                prompt_empty: false,
                busy: scene == DemoScene::SoloBusy,
                attachment_names: Vec::new(),
                attachment_images: Vec::new(),
                linked_items: Vec::new(),
                task: None,
                attachment_scroll: &preview.scroll,
                servers_scroll: &preview.servers_scroll,
                servers_collapsed: false,
                voice_ui: crate::voice::VoiceUiState::Idle,
                voice_spin: 0,
                notice: None,
                current_branch: Some("main".into()),
                worktree_name: "New worktree".into(),
                environment_open: false,
                local_servers: Vec::new(),
                repository_label: None,
                repository_url: None,
                commit_editor: &self.prompt,
                expanded_repository: None,
                pinned_repositories: &[],
                repo_status: &Default::default(),
                repo_busy: None,
                repos_show_all: false,
                member_bases: &Default::default(),
                changes: None,
                changes_base: None,
                ahead_behind: None,
                device_label: "This Mac".into(),
                machine: None,
                error: None,
                available_width: 900.0,
                mouse_states: &preview.hovers,
            })
        } else if matches!(
            scene,
            DemoScene::Editor
                | DemoScene::Diff
                | DemoScene::Review
                | DemoScene::SidebarSearch
                | DemoScene::SidebarGitFilter
        ) {
            let mut main = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(
                    ConstrainedBox::new(file_tree(ui, &theme))
                        .with_width(205.0)
                        .finish(),
                )
                .with_child(Expanded::new(1.0, ChildView::new(&self.editor).finish()).finish());
            if matches!(
                scene,
                DemoScene::Review | DemoScene::SidebarSearch | DemoScene::SidebarGitFilter
            ) {
                main = main.with_child(
                    ConstrainedBox::new(ChildView::new(&self.review).finish())
                        .with_width(365.0)
                        .finish(),
                );
            }
            main.finish()
        } else {
            terminal(ui, self.mono, &theme)
        };
        shell(ui, &theme, scene, preview.view_id, content)
    }
}
fn text(ui: FamilyId, s: &str, size: f32, color: warpui::color::ColorU) -> Box<dyn Element> {
    Text::new(s.to_owned(), ui, crate::theme::text_size(size))
        .with_color(color)
        .finish()
}
fn file_tree(ui: FamilyId, t: &Theme) -> Box<dyn Element> {
    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(14.0)
        .with_child(text(ui, "FILES     +  ↻", 12.0, t.sub_text()));
    for s in [
        "⌄  src",
        "    api",
        "    invitations.ts",
        "    accept-invite.ts",
        "    mail.ts",
        "⌄  tests",
        "    invitations.test.ts",
        "    acceptance.test.ts",
        "   package.json",
        "   README.md",
    ] {
        col = col.with_child(text(
            ui,
            s,
            13.0,
            if s.contains("invitations.ts") {
                t.accent
            } else {
                t.sub_text()
            },
        ));
    }
    Container::new(col.finish())
        .with_padding_left(18.0)
        .with_padding_top(18.0)
        .with_padding_right(10.0)
        .with_background_color(t.sidebar_background())
        .finish()
}
fn terminal(ui: FamilyId, mono: FamilyId, t: &Theme) -> Box<dyn Element> {
    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(18.0);
    for (cmd,out) in [
        ("git status --short"," M src/invitations.ts\n M tests/invitations.test.ts\n"),
        ("npm test -- invitations"," PASS  tests/invitations.test.ts\n  ✓ hashes invitation tokens\n  ✓ rejects expired invitations\n  ✓ accepts repeated requests safely\n\n Tests: 14 passed · 0 failed"),
        ("dragent agents running","Claude Code    lead     Waiting for you\nCodex          worker   Implementation finished\nOpenCode       review   Review approved"),
    ] {col=col.with_child(Container::new(Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_spacing(14.0)
        .with_child(text(mono,&format!("›  {cmd}                                                   ok"),13.0,t.accent))
        .with_child(text(mono,out,13.0,t.main_text())).finish()).with_background_color(t.surface_1()).with_padding_left(20.0).with_padding_right(20.0).with_padding_top(18.0).with_padding_bottom(18.0).finish());}
    col = col
        .with_child(Expanded::new(1.0, Flex::column().finish()).finish())
        .with_child(text(
            ui,
            "⌁  ~/projects/acme-app   ·   feat/team-invites",
            12.0,
            t.sub_text(),
        ))
        .with_child(text(mono, "›  Run a command", 15.0, t.disabled_text()));
    Container::new(col.finish())
        .with_padding_left(24.0)
        .with_padding_right(24.0)
        .with_padding_top(20.0)
        .with_padding_bottom(24.0)
        .finish()
}
fn shell(
    ui: FamilyId,
    t: &Theme,
    scene: DemoScene,
    view_id: EntityId,
    body: Box<dyn Element>,
) -> Box<dyn Element> {
    let title = match scene {
        DemoScene::Solo | DemoScene::SoloBusy | DemoScene::Coordinate => "New workspace",
        DemoScene::Editor => "invitations.ts",
        DemoScene::Diff => "Changes · invitations.ts",
        DemoScene::Review => "Review · secure team invitations",
        DemoScene::SidebarSearch => "Search",
        DemoScene::SidebarGitFilter => "Source control",
        _ => "Terminal",
    };
    let mut nav = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(20.0);
    for s in [
        "＋  New Workspace",
        "◷  Automations",
        "▱  Agent Coordination",
        "PROJECTS",
        "⌄  Acme app",
        "    feat/team-invites",
        "    fix/retry-errors",
        "⌄  Remote service",
        "    Development server",
    ] {
        nav = nav.with_child(text(ui, s, 13.0, t.sub_text()));
    }
    // The real footer (Star on GitHub, organisation, help, sign out).
    let states = std::cell::RefCell::new(std::collections::HashMap::new());
    let nav = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(
                Expanded::new(
                    1.0,
                    Container::new(nav.finish())
                        .with_padding_left(20.0)
                        .with_padding_right(18.0)
                        .with_padding_top(22.0)
                        .finish(),
                )
                .finish(),
            )
            .with_child(crate::workspace::render_demo_org_footer(
                t, ui, view_id, &states,
            ))
            .finish(),
    )
    .with_background_color(t.sidebar_background())
    .finish();
    let center=Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_main_axis_size(MainAxisSize::Max)
        .with_child(Container::new(text(ui,&format!("{title}                                               Acme app    ·    Demo data"),13.0,t.sub_text())).with_padding_left(20.0).with_padding_top(13.0).with_padding_bottom(13.0).with_background_color(t.surface_1()).finish())
        .with_child(Expanded::new(1.0,body).finish()).finish();
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(ConstrainedBox::new(nav).with_width(225.0).finish())
            .with_child(Expanded::new(1.0, center).finish())
            .finish(),
    )
    .with_background_color(t.content_background())
    .finish()
}

/// A terminal pane drawn by the real grid renderer: default-background cells
/// (which must match the pane) and one row a program painted itself.
fn terminal_grid(mono: FamilyId, theme: &Theme) -> Box<dyn Element> {
    use dragent_viewer::console::escape_parse::{ColoredLine, TextSpan};
    let span = |text: &str,
                color: Option<warpui::color::ColorU>,
                bg: Option<warpui::color::ColorU>| TextSpan {
        hyperlink: None,
        text: text.into(),
        color,
        bg,
        flags: 0,
        underline_color: None,
    };
    let line = |spans: Vec<TextSpan>| ColoredLine {
        wrapped: false,
        spans,
    };
    let lines = vec![
        line(vec![span(
            "~/acme-app  feat/team-invites",
            Some(theme.ansi_blue()),
            None,
        )]),
        line(vec![span("$ cargo test", None, None)]),
        line(vec![span(
            "   Compiling acme-app v0.4.1",
            Some(theme.ansi_green()),
            None,
        )]),
        line(vec![span("    Finished test profile in 6.2s", None, None)]),
        line(vec![span(
            " PROGRAM BG ",
            Some(theme.ansi(0)),
            Some(theme.ansi(3)),
        )]),
        line(vec![span(
            "test result: ok. 128 passed; 0 failed",
            Some(theme.ansi_green()),
            None,
        )]),
    ];
    let column = dragent_viewer::terminal::render::grid_renderer::build_alt_screen_column_colored(
        &lines,
        1,
        12,
        true,
        None,
        dragent_viewer::terminal::render::grid_renderer::GridLineParams {
            theme: *theme,
            mono_family: mono,
            padding_left: 12.0,
            font_size: crate::theme::type_scale::body(),
        },
    );
    warpui::elements::Container::new(column)
        .with_background_color(theme.pane_surface())
        .finish()
}

/// The accounts the Provider accounts previews show.
fn preview_accounts(
) -> std::collections::HashMap<String, crate::settings::agent_accounts::MachineSnapshot> {
    use dragent_host::development::{AccountIdentityView, AccountProfileView};
    let work = uuid::Uuid::from_u128(2);
    let personal = uuid::Uuid::from_u128(4);
    let research = uuid::Uuid::from_u128(6);
    let profile = |id, provider: &str, label: &str, instance_id: &str| AccountProfileView {
        id,
        provider: provider.into(),
        label: label.into(),
        instance_id: instance_id.into(),
        ..AccountProfileView::default()
    };
    let mut local = crate::settings::agent_accounts::MachineSnapshot {
        profiles: vec![
            AccountProfileView {
                accent: Some("purple".into()),
                ..profile(work, "claude", "Work", "claude_work")
            },
            AccountProfileView {
                enabled: false,
                ..profile(personal, "claude", "Personal", "claude_personal")
            },
            AccountProfileView {
                accent: Some("green".into()),
                ..profile(research, "codex", "Research", "codex_research")
            },
        ],
        defaults: [(
            "claude".to_string(),
            dragent_host::agent_accounts::Selection::Profile(work),
        )]
        .into_iter()
        .collect(),
        identities: vec![
            AccountIdentityView {
                target: Some(work),
                provider: "claude".into(),
                signed_in: true,
                email: Some("me@example.com".into()),
                plan: Some("Max".into()),
                credentials_changed_at: Some(1_700_000_000),
                ..AccountIdentityView::default()
            },
            AccountIdentityView {
                target: None,
                provider: "claude".into(),
                ..AccountIdentityView::default()
            },
            AccountIdentityView {
                target: Some(personal),
                provider: "claude".into(),
                signed_in: true,
                email: Some("home@example.com".into()),
                ..AccountIdentityView::default()
            },
            // Codex's default login is still being checked.
            AccountIdentityView {
                target: Some(research),
                provider: "codex".into(),
                ..AccountIdentityView::default()
            },
        ],
        installed: vec!["claude".into(), "codex".into()],
        ..Default::default()
    };
    local.system.insert(
        "codex".into(),
        dragent_host::agent_accounts::SystemAccount {
            accent: Some("blue".into()),
            ..Default::default()
        },
    );
    let remote_work = uuid::Uuid::from_u128(5);
    let remote = crate::settings::agent_accounts::MachineSnapshot {
        profiles: vec![profile(remote_work, "claude", "Server", "claude_server")],
        identities: vec![AccountIdentityView {
            target: Some(remote_work),
            provider: "claude".into(),
            ..AccountIdentityView::default()
        }],
        installed: vec!["claude".into()],
        ..Default::default()
    };
    [(String::new(), local), ("demo-server".to_string(), remote)]
        .into_iter()
        .collect()
}

/// Usage readings for the previews: the Work account's limits, and the
/// default login's "sign in" note.
fn preview_account_usage() -> Vec<dragent_host::agent_usage::AccountUsage> {
    use dragent_host::agent_usage::{AccountUsage, Usage, Window};
    let now = crate::settings::agent_accounts::now_secs();
    vec![
        AccountUsage {
            provider: "claude".into(),
            account: uuid::Uuid::from_u128(2).to_string(),
            label: "Work".into(),
            default: true,
            usage: Some(Usage {
                provider: "claude".into(),
                account: uuid::Uuid::from_u128(2).to_string(),
                windows: vec![
                    Window {
                        label: "5h".into(),
                        used_percent: 42.0,
                        resets_at: Some(now + 2 * 3600),
                    },
                    Window {
                        label: "Weekly".into(),
                        used_percent: 61.0,
                        resets_at: Some(now + 3 * 86400),
                    },
                ],
                plan: Some("Max".into()),
                updated_at: now,
                note: None,
                lines: Vec::new(),
            }),
        },
        AccountUsage {
            provider: "claude".into(),
            account: "system".into(),
            label: "Claude".into(),
            default: false,
            usage: Some(Usage {
                provider: "claude".into(),
                account: "system".into(),
                windows: Vec::new(),
                plan: None,
                updated_at: now,
                note: Some("Sign in with `claude` to see usage.".into()),
                lines: Vec::new(),
            }),
        },
    ]
}
