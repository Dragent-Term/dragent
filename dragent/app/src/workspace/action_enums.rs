use std::any::Any;
use std::path::PathBuf;

use dragent_workspace_model::{
    AcceptanceCriterionId, ArtifactId, AttentionItemId, BuiltInLayout, DecisionId,
    ExecutionAttemptId, ExecutionReviewResolution, PlanTaskId, RequirementId, WorkContractId,
    WorkItemId,
};
use warpui::color::ColorU;
use warpui::elements::DropTargetData;

use super::sidebar::SidebarViewMode;

/// What "Anyone with the link" grants in the share sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkAccess {
    /// Only people explicitly invited can join (the link alone grants nothing).
    None,
    /// Anyone with the link can watch.
    View,
    /// Anyone with the link can edit (still must sign in).
    Edit,
}

/// Agent chosen in the project prompt. The full CLI catalog stays visible even
/// when a binary is missing; installation status controls selection in the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PromptAgent {
    Dragent,
    Claude,
    Codex,
    Gemini,
    OpenCode,
    Amp,
    Copilot,
    Antigravity,
    Auggie,
    Autohand,
    Charm,
    Cline,
    CodeBuddy,
    Codebuff,
    CommandCode,
    Continue,
    Cursor,
    Devin,
    Droid,
    Freebuff,
    Goose,
    Grok,
    Hermes,
    Jules,
    Junie,
    Kilocode,
    Kimi,
    Kiro,
    Letta,
    MiMoCode,
    Mistral,
    Muse,
    OhMyPi,
    Pi,
    PrimeAgent,
    Qoder,
    Qwen,
    Rovo,
    Zero,
}

impl PromptAgent {
    pub const ALL: [PromptAgent; 39] = [
        PromptAgent::Dragent,
        PromptAgent::Claude,
        PromptAgent::Codex,
        PromptAgent::Gemini,
        PromptAgent::OpenCode,
        PromptAgent::Amp,
        PromptAgent::Copilot,
        PromptAgent::Antigravity,
        PromptAgent::Auggie,
        PromptAgent::Autohand,
        PromptAgent::Charm,
        PromptAgent::Cline,
        PromptAgent::CodeBuddy,
        PromptAgent::Codebuff,
        PromptAgent::CommandCode,
        PromptAgent::Continue,
        PromptAgent::Cursor,
        PromptAgent::Devin,
        PromptAgent::Droid,
        PromptAgent::Freebuff,
        PromptAgent::Goose,
        PromptAgent::Grok,
        PromptAgent::Hermes,
        PromptAgent::Jules,
        PromptAgent::Junie,
        PromptAgent::Kilocode,
        PromptAgent::Kimi,
        PromptAgent::Kiro,
        PromptAgent::Letta,
        PromptAgent::MiMoCode,
        PromptAgent::Mistral,
        PromptAgent::Muse,
        PromptAgent::OhMyPi,
        PromptAgent::Pi,
        PromptAgent::PrimeAgent,
        PromptAgent::Qoder,
        PromptAgent::Qwen,
        PromptAgent::Rovo,
        PromptAgent::Zero,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PromptAgent::Dragent => "Dragent",
            PromptAgent::Claude => "Claude Code",
            PromptAgent::Codex => "Codex",
            PromptAgent::Gemini => "Gemini CLI",
            PromptAgent::OpenCode => "OpenCode",
            PromptAgent::Amp => "Amp",
            PromptAgent::Copilot => "GitHub Copilot",
            PromptAgent::Antigravity => "Antigravity",
            PromptAgent::Auggie => "Auggie",
            PromptAgent::Autohand => "Autohand Code",
            PromptAgent::Charm => "Charm",
            PromptAgent::Cline => "Cline",
            PromptAgent::CodeBuddy => "CodeBuddy Code",
            PromptAgent::Codebuff => "Codebuff",
            PromptAgent::CommandCode => "Command Code",
            PromptAgent::Continue => "Continue",
            PromptAgent::Cursor => "Cursor",
            PromptAgent::Devin => "Devin",
            PromptAgent::Droid => "Droid",
            PromptAgent::Freebuff => "Freebuff",
            PromptAgent::Goose => "Goose",
            PromptAgent::Grok => "Grok",
            PromptAgent::Hermes => "Hermes Agent",
            PromptAgent::Jules => "Jules",
            PromptAgent::Junie => "Junie",
            PromptAgent::Kilocode => "Kilocode",
            PromptAgent::Kimi => "Kimi",
            PromptAgent::Kiro => "Kiro (AWS)",
            PromptAgent::Letta => "Letta",
            PromptAgent::MiMoCode => "MiMo Code",
            PromptAgent::Mistral => "Mistral Vibe",
            PromptAgent::Muse => "Muse Code",
            PromptAgent::OhMyPi => "Oh My Pi",
            PromptAgent::Pi => "Pi",
            PromptAgent::PrimeAgent => "Prime Agent",
            PromptAgent::Qoder => "Qoder CLI",
            PromptAgent::Qwen => "Qwen Code",
            PromptAgent::Rovo => "Rovo Dev",
            PromptAgent::Zero => "Zero",
        }
    }

    pub fn image_path(self, is_dark: bool) -> Option<&'static str> {
        match self {
            PromptAgent::Dragent => Some("icons/dragent-mark.png"),
            PromptAgent::Claude => Some("agent-images/agents/claude.svg"),
            PromptAgent::Codex => Some(if is_dark {
                "agent-images/agents/codex-white.svg"
            } else {
                "agent-images/agents/codex.svg"
            }),
            PromptAgent::Gemini => Some("agent-images/agents/gemini.svg"),
            PromptAgent::OpenCode => Some(if is_dark {
                "agent-images/agents/opencode-white.svg"
            } else {
                "agent-images/agents/opencode.svg"
            }),
            PromptAgent::Amp => Some("agent-images/agents/amp.svg"),
            PromptAgent::Copilot => Some(if is_dark {
                "agent-images/agents/copilot-white.svg"
            } else {
                "agent-images/agents/copilot.svg"
            }),
            PromptAgent::Antigravity => Some("agent-images/agents/antigravity.svg"),
            PromptAgent::Auggie => Some(if is_dark {
                "agent-images/Auggie-white.svg"
            } else {
                "agent-images/Auggie.svg"
            }),
            PromptAgent::Autohand => Some(if is_dark {
                "agent-images/autohand-white.svg"
            } else {
                "agent-images/autohand.svg"
            }),
            PromptAgent::Charm => Some("agent-images/charm.png"),
            PromptAgent::Cline => Some("agent-images/cline.png"),
            PromptAgent::CodeBuddy => Some("agent-images/codebuddy.svg"),
            PromptAgent::Codebuff => Some("agent-images/codebuff.png"),
            PromptAgent::CommandCode => Some("agent-images/commandcode.svg"),
            PromptAgent::Continue => Some("agent-images/continue.png"),
            PromptAgent::Cursor => Some(if is_dark {
                "agent-images/cursor-white.svg"
            } else {
                "agent-images/cursor.svg"
            }),
            PromptAgent::Devin => Some(if is_dark {
                "agent-images/agents/devin-white.svg"
            } else {
                "agent-images/agents/devin.svg"
            }),
            PromptAgent::Droid => Some(if is_dark {
                "agent-images/agents/droid-white.svg"
            } else {
                "agent-images/agents/droid.svg"
            }),
            PromptAgent::Freebuff => Some("agent-images/codebuff.png"),
            PromptAgent::Goose => Some("agent-images/goose.png"),
            PromptAgent::Grok => Some(if is_dark {
                "agent-images/agents/grok-white.svg"
            } else {
                "agent-images/agents/grok.svg"
            }),
            PromptAgent::Hermes => Some("agent-images/agents/hermes.png"),
            PromptAgent::Jules => Some("agent-images/jules.svg"),
            PromptAgent::Junie => Some("agent-images/junie-color.png"),
            PromptAgent::Kilocode => Some("agent-images/kilocode.png"),
            PromptAgent::Kimi => Some(if is_dark {
                "agent-images/agents/kimi-white.svg"
            } else {
                "agent-images/agents/kimi.svg"
            }),
            PromptAgent::Kiro => Some("agent-images/agents/kiro.svg"),
            PromptAgent::Letta => Some(if is_dark {
                "agent-images/letta-white.svg"
            } else {
                "agent-images/letta.svg"
            }),
            PromptAgent::MiMoCode => Some(if is_dark {
                "agent-images/mimocode-white.svg"
            } else {
                "agent-images/mimocode.svg"
            }),
            PromptAgent::Mistral => Some("agent-images/agents/vibe.svg"),
            PromptAgent::Muse => Some("agent-images/agents/muse.png"),
            PromptAgent::OhMyPi | PromptAgent::Pi => Some(if is_dark {
                "agent-images/agents/pi-white.svg"
            } else {
                "agent-images/agents/pi.svg"
            }),
            PromptAgent::PrimeAgent => Some(if is_dark {
                "agent-images/prime-agent-white.svg"
            } else {
                "agent-images/prime-agent.svg"
            }),
            PromptAgent::Qoder => Some("agent-images/qoder.svg"),
            PromptAgent::Qwen => Some("agent-images/qwen.svg"),
            PromptAgent::Rovo => Some("agent-images/atlassian.png"),
            PromptAgent::Zero => Some("agent-images/zero.svg"),
        }
    }

    pub fn cli(self) -> Option<&'static str> {
        match self {
            PromptAgent::Dragent => None,
            PromptAgent::Claude => Some("claude"),
            PromptAgent::Codex => Some("codex"),
            PromptAgent::Gemini => Some("gemini"),
            PromptAgent::OpenCode => Some("opencode"),
            PromptAgent::Amp => Some("amp"),
            PromptAgent::Copilot => Some("copilot"),
            PromptAgent::Antigravity => Some("agy"),
            PromptAgent::Auggie => Some("auggie"),
            PromptAgent::Autohand => Some("autohand"),
            PromptAgent::Charm => Some("crush"),
            PromptAgent::Cline => Some("cline"),
            PromptAgent::CodeBuddy => Some("codebuddy"),
            PromptAgent::Codebuff => Some("codebuff"),
            PromptAgent::CommandCode => Some("command-code"),
            PromptAgent::Continue => Some("cn"),
            PromptAgent::Cursor => Some("cursor-agent"),
            PromptAgent::Devin => Some("devin"),
            PromptAgent::Droid => Some("droid"),
            PromptAgent::Freebuff => Some("freebuff"),
            PromptAgent::Goose => Some("goose"),
            PromptAgent::Grok => Some("grok"),
            PromptAgent::Hermes => Some("hermes"),
            PromptAgent::Jules => Some("jules"),
            PromptAgent::Junie => Some("junie"),
            PromptAgent::Kilocode => Some("kilo"),
            PromptAgent::Kimi => Some("kimi"),
            PromptAgent::Kiro => Some("kiro-cli"),
            PromptAgent::Letta => Some("letta"),
            PromptAgent::MiMoCode => Some("mimo"),
            PromptAgent::Mistral => Some("vibe"),
            PromptAgent::Muse => Some("muse"),
            PromptAgent::OhMyPi => Some("omp"),
            PromptAgent::Pi => Some("pi"),
            PromptAgent::PrimeAgent => Some("prime-agent"),
            PromptAgent::Qoder => Some("qodercli"),
            PromptAgent::Qwen => Some("qwen"),
            PromptAgent::Rovo => Some("rovodev"),
            PromptAgent::Zero => Some("zero"),
        }
    }

    pub fn command_key(self) -> &'static str {
        self.cli().unwrap_or("dragent")
    }

    pub fn install_command(self) -> Option<&'static str> {
        if cfg!(target_os = "windows") {
            self.windows_install_command()
        } else {
            self.unix_install_command()
        }
    }

    /// Official native installers run through Windows PowerShell explicitly,
    /// so they work whichever shell the installer terminal opens. The
    /// progress bar is off: Windows PowerShell's `Invoke-WebRequest` slows
    /// to a crawl redrawing it, and the installers download 50-100 MB.
    /// `Set-Variable` avoids a `$` the outer shell would expand.
    fn windows_install_command(self) -> Option<&'static str> {
        match self {
            PromptAgent::Claude => Some(
                r#"powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-Variable ProgressPreference SilentlyContinue; irm https://claude.ai/install.ps1 | iex""#,
            ),
            PromptAgent::Antigravity => Some(
                r#"powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-Variable ProgressPreference SilentlyContinue; irm https://antigravity.google/cli/install.ps1 | iex""#,
            ),
            PromptAgent::Cursor => Some(
                r#"powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-Variable ProgressPreference SilentlyContinue; irm 'https://cursor.com/install?win32=true' | iex""#,
            ),
            PromptAgent::Devin => Some(
                r#"powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-Variable ProgressPreference SilentlyContinue; irm https://static.devin.ai/cli/setup.ps1 | iex""#,
            ),
            PromptAgent::Droid => Some(
                r#"powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-Variable ProgressPreference SilentlyContinue; irm https://app.factory.ai/cli/windows | iex""#,
            ),
            PromptAgent::Goose => Some(
                r#"powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-Variable ProgressPreference SilentlyContinue; Invoke-WebRequest -Uri https://raw.githubusercontent.com/aaif-goose/goose/main/download_cli.ps1 -OutFile download_cli.ps1; .\download_cli.ps1; Remove-Item download_cli.ps1""#,
            ),
            PromptAgent::Grok => Some(
                r#"powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-Variable ProgressPreference SilentlyContinue; irm https://x.ai/cli/install.ps1 | iex""#,
            ),
            PromptAgent::Hermes => Some(
                r#"powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-Variable ProgressPreference SilentlyContinue; irm https://hermes-agent.nousresearch.com/install.ps1 | iex""#,
            ),
            PromptAgent::Junie => Some(
                r#"powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-Variable ProgressPreference SilentlyContinue; irm https://junie.jetbrains.com/install.ps1 | iex""#,
            ),
            PromptAgent::Kimi => Some(
                r#"powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-Variable ProgressPreference SilentlyContinue; irm https://code.kimi.com/kimi-code/install.ps1 | iex""#,
            ),
            PromptAgent::Kiro => Some(
                r#"powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-Variable ProgressPreference SilentlyContinue; irm https://cli.kiro.dev/install.ps1 | iex""#,
            ),
            PromptAgent::Codex => Some(
                r#"powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-Variable ProgressPreference SilentlyContinue; [Environment]::SetEnvironmentVariable('CODEX_NON_INTERACTIVE','1'); irm https://chatgpt.com/codex/install.ps1 | iex""#,
            ),
            PromptAgent::Gemini => Some("npm install -g @google/gemini-cli"),
            PromptAgent::OpenCode => Some("npm install -g opencode-ai"),
            PromptAgent::Amp => Some("npm install -g @ampcode/cli"),
            PromptAgent::Copilot => Some("npm install -g @github/copilot"),
            PromptAgent::Auggie => Some("npm install -g @augmentcode/auggie"),
            PromptAgent::Autohand => Some("npm install -g autohand-cli"),
            PromptAgent::Charm => Some("npm install -g @charmland/crush"),
            PromptAgent::Cline => Some("npm install -g cline"),
            PromptAgent::CodeBuddy => Some("npm install -g @tencent-ai/codebuddy-code"),
            PromptAgent::Codebuff => Some("npm install -g codebuff"),
            PromptAgent::CommandCode => Some("npm install -g command-code"),
            PromptAgent::Continue => Some("npm install -g @continuedev/cli"),
            PromptAgent::Freebuff => Some("npm install -g freebuff"),
            PromptAgent::Jules => Some("npm install -g @google/jules"),
            PromptAgent::Kilocode => Some("npm install -g @kilocode/cli"),
            PromptAgent::Letta => Some("npm install -g @letta-ai/letta-code"),
            PromptAgent::MiMoCode => Some("npm install -g @mimo-ai/cli"),
            PromptAgent::Pi => Some("npm install -g @earendil-works/pi-coding-agent"),
            PromptAgent::Qoder => Some("npm install -g @qoder-ai/qodercli"),
            PromptAgent::Qwen => Some("npm install -g @qwen-code/qwen-code"),
            PromptAgent::Zero => Some("npm install -g @gitlawb/zero"),
            _ => None,
        }
    }

    /// The installer for macOS and Linux, including remote machines, whatever
    /// this computer runs.
    pub fn unix_install_command(self) -> Option<&'static str> {
        match self {
            PromptAgent::Claude => Some("curl -fsSL https://claude.ai/install.sh | bash"),
            PromptAgent::Codex => Some("curl -fsSL https://chatgpt.com/codex/install.sh | CODEX_NON_INTERACTIVE=1 sh"),
            PromptAgent::Gemini => Some("npm install -g @google/gemini-cli"),
            PromptAgent::OpenCode => Some("npm install -g opencode-ai"),
            PromptAgent::Amp => Some("npm install -g @ampcode/cli"),
            PromptAgent::Copilot => Some("npm install -g @github/copilot"),
            PromptAgent::Antigravity => Some("curl -fsSL https://antigravity.google/cli/install.sh | bash"),
            PromptAgent::Auggie => Some("npm install -g @augmentcode/auggie"),
            PromptAgent::Autohand => Some("npm install -g autohand-cli"),
            PromptAgent::Charm => Some("npm install -g @charmland/crush"),
            PromptAgent::Cline => Some("npm install -g cline"),
            PromptAgent::CodeBuddy => Some("npm install -g @tencent-ai/codebuddy-code"),
            PromptAgent::Codebuff => Some("npm install -g codebuff"),
            PromptAgent::CommandCode => Some("npm install -g command-code"),
            PromptAgent::Continue => Some("npm install -g @continuedev/cli"),
            PromptAgent::Cursor => Some("curl https://cursor.com/install -fsS | bash"),
            PromptAgent::Devin => Some("curl -fsSL https://cli.devin.ai/install.sh | bash"),
            PromptAgent::Droid => Some("curl -fsSL https://app.factory.ai/cli | sh"),
            PromptAgent::Freebuff => Some("npm install -g freebuff"),
            PromptAgent::Goose => Some("curl -fsSL https://github.com/aaif-goose/goose/releases/download/stable/download_cli.sh | bash"),
            PromptAgent::Grok => Some("curl -fsSL https://x.ai/cli/install.sh | bash"),
            PromptAgent::Hermes => Some("curl -fsSL https://hermes-agent.nousresearch.com/install.sh | bash"),
            PromptAgent::Jules => Some("npm install -g @google/jules"),
            PromptAgent::Junie => Some("curl -fsSL https://junie.jetbrains.com/install.sh | bash"),
            PromptAgent::Kilocode => Some("npm install -g @kilocode/cli"),
            PromptAgent::Kimi => Some("curl -LsSf https://code.kimi.com/install.sh | bash"),
            PromptAgent::Kiro => Some("curl -fsSL https://cli.kiro.dev/install | bash"),
            PromptAgent::Letta => Some("npm install -g @letta-ai/letta-code"),
            PromptAgent::MiMoCode => Some("npm install -g @mimo-ai/cli"),
            PromptAgent::Mistral => Some("curl -LsSf https://mistral.ai/vibe/install.sh | bash"),
            PromptAgent::Muse => Some("curl -fsSL https://dev.meta.ai/install.sh | bash"),
            PromptAgent::OhMyPi => Some("curl -fsSL https://omp.sh/install | sh"),
            PromptAgent::Pi => Some("npm install -g @earendil-works/pi-coding-agent"),
            PromptAgent::PrimeAgent => Some("curl -fsSL https://app.primeintellect.ai/prime-agent/install.sh | sh"),
            PromptAgent::Qoder => Some("npm install -g @qoder-ai/qodercli"),
            PromptAgent::Qwen => Some("npm install -g @qwen-code/qwen-code"),
            PromptAgent::Rovo => Some("acli rovodev auth login"),
            PromptAgent::Zero => Some("npm install -g @gitlawb/zero"),
            _ => None,
        }
    }

    /// Its maker's own installer for macOS and Linux, for an agent that is
    /// usually installed with npm: used on a computer without npm.
    pub fn installer_without_npm(self) -> Option<&'static str> {
        match self {
            PromptAgent::OpenCode => Some("curl -fsSL https://opencode.ai/install | bash"),
            PromptAgent::Amp => Some("curl -fsSL https://ampcode.com/install.sh | bash"),
            PromptAgent::Copilot => Some("curl -fsSL https://gh.io/copilot-install | bash"),
            _ => None,
        }
    }

    pub fn from_saved(value: &str) -> Self {
        match value {
            "Dragent" => PromptAgent::Dragent,
            "Claude" => PromptAgent::Claude,
            "Codex" => PromptAgent::Codex,
            "Gemini" => PromptAgent::Gemini,
            "OpenCode" => PromptAgent::OpenCode,
            "Amp" => PromptAgent::Amp,
            "Copilot" => PromptAgent::Copilot,
            "Antigravity" => PromptAgent::Antigravity,
            "Auggie" => PromptAgent::Auggie,
            "Autohand" => PromptAgent::Autohand,
            "Charm" => PromptAgent::Charm,
            "Cline" => PromptAgent::Cline,
            "CodeBuddy" => PromptAgent::CodeBuddy,
            "Codebuff" => PromptAgent::Codebuff,
            "CommandCode" => PromptAgent::CommandCode,
            "Continue" => PromptAgent::Continue,
            "Cursor" => PromptAgent::Cursor,
            "Devin" => PromptAgent::Devin,
            "Droid" => PromptAgent::Droid,
            "Freebuff" => PromptAgent::Freebuff,
            "Goose" => PromptAgent::Goose,
            "Grok" => PromptAgent::Grok,
            "Hermes" => PromptAgent::Hermes,
            "Jules" => PromptAgent::Jules,
            "Junie" => PromptAgent::Junie,
            "Kilocode" => PromptAgent::Kilocode,
            "Kimi" => PromptAgent::Kimi,
            "Kiro" => PromptAgent::Kiro,
            "Letta" => PromptAgent::Letta,
            "MiMoCode" => PromptAgent::MiMoCode,
            "Mistral" => PromptAgent::Mistral,
            "Muse" => PromptAgent::Muse,
            "OhMyPi" => PromptAgent::OhMyPi,
            "Pi" => PromptAgent::Pi,
            "PrimeAgent" => PromptAgent::PrimeAgent,
            "Qoder" => PromptAgent::Qoder,
            "Qwen" => PromptAgent::Qwen,
            "Rovo" => PromptAgent::Rovo,
            "Zero" => PromptAgent::Zero,
            "None" => PromptAgent::Dragent,
            _ => PromptAgent::Claude,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptMenu {
    Add,
    /// Access level for the launched agent (full access unless picked).
    Access,
    /// Coordinate agents: who leads, which agents it may use, and models.
    Team,
    LeadModel,
    Links(super::project_links::LinkKind),
    Agent,
    Device,
    Project,
    Worktree,
    Branch,
    /// Creation screen: where to open the project (Finder, Terminal, editor).
    CreationOpenIn,
    /// Creation screen: commit message and commit / push / PR actions.
    CreationGitActions,
    /// Creation screen: the project's other repositories, to show their rows.
    CreationOtherRepositories,
    /// Creation screen: the unfolded repository section's git actions.
    CreationRepositoryGit,
    /// Creation screen: the branch one repository's worktree starts from.
    CreationMemberBase,
    /// Running workspace: commit / push / pull requests across its
    /// repositories, and which of them take part.
    WorkspaceRepositoriesBatch,
}

/// The creation overlay's repository sections.
#[derive(Debug, Clone)]
pub enum CreationRepoAction {
    /// Open the unfolded section's git action menu.
    OpenMenu { key: String },
    /// Run one git operation on one repository.
    Run {
        root: PathBuf,
        op: super::creation_repos::RepoGitOp,
    },
    /// Drop a picked repository's section again.
    Unpin { key: String },
    /// "Show N more" / "Show fewer".
    ToggleShowAll,
    /// Open the base-branch menu of one repository (creation screen).
    ChooseBase { key: String },
    /// Start one repository's worktree from `base` (`None`: the project's
    /// default for it).
    SetBase { key: String, base: Option<String> },
    /// Show one repository in the Changes column (`None`: the default).
    SelectChanges { root: Option<PathBuf> },
    /// Open the batch actions menu of the running workspace.
    OpenBatch,
    /// Include or leave out one repository from batch actions.
    ToggleBatchExclude { key: String },
    /// Run one batch action across the included repositories.
    RunBatch { op: super::workspace_repos::BatchOp },
    /// Read the running workspace's repositories again.
    RefreshWorkspace,
    /// Pick a folder to add as a repository of the running workspace.
    AddWorkspaceRepository,
    /// Add an existing project member to the running workspace.
    AddWorkspaceMember { path: String },
    /// Remove a member from the running workspace.
    RemoveWorkspaceMember { path: String },
    /// Move a member up (-1) or down (1) in the running workspace.
    MoveWorkspaceMember { path: String, delta: isize },
}

/// The Publish repository dialog.
#[derive(Debug, Clone)]
pub enum PublishAction {
    Open { root: PathBuf },
    Close,
    Step(usize),
    Provider(super::creation_repos::PublishProvider),
    Private(bool),
    ToggleAdvanced,
    Https(bool),
    Submit,
    OpenResult,
}

pub struct PromptWorktree {
    pub path: PathBuf,
    pub branch: String,
}

/// Navigation request kinds shared by the editor context menu and workspace
/// LSP coordinator. These map to distinct LSP requests, not text searches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LanguageNavigationKind {
    Definition,
    TypeDefinition,
    Implementation,
    References,
}

/// The operation that should continue after a native folder selection (and,
/// when necessary, the workspace trust gate).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectFolderIntent {
    OpenFolder,
    NewWork,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeRecordEditTarget {
    WorkBriefOutcome,
    WorkBriefSummary,
    NewRequirement,
    Requirement(RequirementId),
    NewDecision,
    Decision(DecisionId),
    /// Resolve an open decision inline with resolution text (sets status to
    /// Resolved via UpsertDecision). Distinct from Decision, which rewords
    /// the question and never resolves it.
    DecisionResolution(DecisionId),
    NewAcceptanceCriterion,
    AcceptanceCriterion(AcceptanceCriterionId),
    NewArtifact,
    Artifact(ArtifactId),
    NewPlanTask,
    PlanTask(PlanTaskId),
    RoleMission(WorkContractId),
    RoleCapabilities(WorkContractId),
    RoleTools(WorkContractId),
    RoleWriteScope(WorkContractId),
    RolePermissions(WorkContractId),
    RoleExpectedOutputs(WorkContractId),
    RoleInputArtifacts(WorkContractId),
    RoleSuccessCriteria(WorkContractId),
    RoleEscalationRules(WorkContractId),
    RoleExecutionLocation(WorkContractId),
    RoleModelRoute(WorkContractId),
    RoleBudget(WorkContractId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapePlanTaskMove {
    Up,
    Down,
}

/// Presentation route within one stable work-item editor surface. This is
/// deliberately independent from canonical lifecycle state and app layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkItemView {
    Conversation,
    Plan,
    Coordinate,
    Changes,
    Knowledge,
    Review,
    Agent,
}

impl WorkItemView {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Conversation => "Conversation",
            Self::Plan => "Plan",
            Self::Coordinate => "Coordinate",
            Self::Changes => "Changes",
            Self::Knowledge => "Knowledge",
            Self::Review => "Review",
            Self::Agent => "Agent",
        }
    }

    /// The drawn label for this view, in the current language.
    pub fn ui_label(self) -> String {
        match self.label() {
            "Conversation" => crate::i18n::translate("workspace.action_enums.view-conversation", "Conversation"),
            "Plan" => crate::i18n::translate("workspace.action_enums.view-plan", "Plan"),
            "Coordinate" => crate::i18n::translate("workspace.project_prompt.coordinate", "Coordinate"),
            "Changes" => crate::i18n::translate("workspace.project_sidebar.sidebar_open_tabs.changes", "Changes"),
            "Knowledge" => crate::i18n::translate("workspace.action_enums.view-knowledge", "Knowledge"),
            "Review" => crate::i18n::translate("workspace.project_sidebar.sidebar_open_tabs.review-tab", "Review"),
            "Agent" => crate::i18n::translate("workspace.panel_tabs.purpose-agent", "Agent"),
            other => other.to_string(),
        }
    }

    pub const fn persistence_key(self) -> &'static str {
        match self {
            Self::Conversation => "conversation",
            Self::Plan => "plan",
            Self::Coordinate => "coordinate",
            Self::Changes => "changes",
            Self::Knowledge => "knowledge",
            Self::Review => "review",
            Self::Agent => "agent",
        }
    }

    pub fn from_persistence_key(key: Option<&str>) -> Self {
        match key {
            Some("plan") => Self::Plan,
            Some("coordinate") => Self::Coordinate,
            Some("changes") => Self::Changes,
            Some("knowledge") => Self::Knowledge,
            Some("review") => Self::Review,
            Some("agent") => Self::Agent,
            _ => Self::Conversation,
        }
    }
}

/// Which share-sheet dropdown is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareDropdown {
    /// The role selector next to the email-invite field.
    InviteRole,
    /// The "Anyone with the link" access selector.
    LinkAccess,
    /// A specific participant's access selector (keyed by participant id).
    Participant(String),
}

/// Which edge of a pane a tab was dropped on, used to pick split axis/position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropSide {
    Left,
    Right,
    Top,
    Bottom,
}

/// Payload carried by each pane-edge drop zone. `Draggable::on_drop` downcasts the
/// hovered `DropTarget`'s data to this to learn which pane + edge received the tab.
#[derive(Debug, Clone, Copy)]
pub struct PaneDropZone {
    pub target_tab_id: usize,
    pub side: DropSide,
}

impl DropTargetData for PaneDropZone {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorkspaceAgentTabId {
    pub work_item_id: WorkItemId,
    pub task_id: PlanTaskId,
    pub attempt_id: Option<ExecutionAttemptId>,
}

#[cfg(test)]
mod work_item_view_tests {
    use super::WorkItemView;

    #[test]
    fn work_item_view_persistence_keys_round_trip() {
        for view in [
            WorkItemView::Conversation,
            WorkItemView::Plan,
            WorkItemView::Coordinate,
            WorkItemView::Changes,
            WorkItemView::Knowledge,
            WorkItemView::Review,
            WorkItemView::Agent,
        ] {
            assert_eq!(
                WorkItemView::from_persistence_key(Some(view.persistence_key())),
                view
            );
        }
        assert_eq!(
            WorkItemView::from_persistence_key(Some("unknown-future-view")),
            WorkItemView::Conversation
        );
    }
}
