//! Files that hold secrets, closed to an agent and to all it runs: `.env`
//! files, SSH keys, cloud logins. The operating system refuses to open them,
//! so it holds for every agent and every program alike. Secrets in the
//! environment stay out too, except what the agent signs in with.

use std::path::{Path, PathBuf};

use crate::chat::Access;

/// Names of a project's settings files with nothing secret in them.
const EXAMPLES: [&str; 5] = ["example", "sample", "template", "dist", "defaults"];

/// In the home folder: secret folders and files, and in those what may be
/// read all the same.
const SSH: &str = ".ssh";
const SSH_OPEN: [&str; 4] = ["config", "known_hosts", "known_hosts.old", "authorized_keys"];
const AWS: [&str; 4] = [".aws/credentials", ".aws/sso/cache", ".aws/cli/cache", ".aws/login/cache"];
const GCLOUD: [&str; 5] = [
    ".config/gcloud/credentials.db",
    ".config/gcloud/access_tokens.db",
    ".config/gcloud/application_default_credentials.json",
    ".config/gcloud/legacy_credentials",
    ".boto",
];
const OTHERS: [&str; 19] = [
    ".azure",
    ".kube",
    ".docker/config.json",
    ".netrc",
    ".git-credentials",
    ".config/git/credentials",
    ".pypirc",
    ".gem/credentials",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".gnupg/private-keys-v1.d",
    ".terraform.d/credentials.tfrc.json",
    ".vault-token",
    ".password-store",
    ".config/op",
    ".config/doctl",
    ".zsh_history",
    ".bash_history",
    ".pgpass",
];

/// More logins in the home folder, closed when Settings says so.
const LOGINS: [&str; 10] = [
    GITHUB,
    ".config/glab-cli",
    ".npmrc",
    ".yarnrc.yml",
    ".bunfig.toml",
    ".composer/auth.json",
    ".config/composer/auth.json",
    ".m2/settings.xml",
    ".gradle/gradle.properties",
    "Library/Keychains",
];
const GITHUB: &str = ".config/gh";

/// Agents that keep their own sign-in in a file: they work without the Mac's
/// Keychain. The others would be signed out.
const WITHOUT_KEYCHAIN: [&str; 6] = ["codex", "opencode", "qwen", "grok", "pi", "omp"];

/// Agents that keep their own sign-in in a `.env` file, and where.
const OWN_ENV: [(&str, &str); 4] =
    [("hermes", ".hermes"), ("gemini", ".gemini"), ("qwen", ".qwen"), ("cline", ".cline")];

/// Computers like this one can close files to an agent; [`possible`] tells
/// about this very one.
pub const HERE: bool = cfg!(any(target_os = "macos", target_os = "linux"));

/// Settings that say which provider an agent's model comes from.
const SETTINGS: [(&str, &str); 8] = [
    ("claude", ".claude/settings.json"),
    ("opencode", ".config/opencode/opencode.json"),
    ("opencode", ".config/opencode/opencode.jsonc"),
    ("kilo", ".config/kilo/opencode.json"),
    ("goose", ".config/goose/config.yaml"),
    ("hermes", ".hermes/config.yaml"),
    ("pi", ".pi/agent/settings.json"),
    ("omp", ".omp/agent/config.yml"),
];

/// Whether this computer can close files to an agent.
pub(crate) fn possible() -> bool {
    static POSSIBLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *POSSIBLE.get_or_init(can)
}

#[cfg(target_os = "macos")]
fn can() -> bool {
    Path::new(SANDBOX).is_file()
}

/// Some Linux systems have the program but don't let people use it.
#[cfg(target_os = "linux")]
fn can() -> bool {
    std::process::Command::new(BWRAP)
        .args(["--dev-bind", "/", "/", "true"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn can() -> bool {
    false
}

#[cfg(target_os = "macos")]
const SANDBOX: &str = "/usr/bin/sandbox-exec";
#[cfg(target_os = "linux")]
const BWRAP: &str = "bwrap";

/// What is closed to `agent`, working in a folder with `env`.
struct Closed {
    home: PathBuf,
    /// Under `home`.
    paths: Vec<&'static str>,
    /// Dragent's own folders, which hold what was typed and shown in
    /// terminals.
    records: Vec<PathBuf>,
    /// Under `home`: its `.env` files are the agent's own.
    own: Option<&'static str>,
    /// The Mac's Keychain too.
    keychain: bool,
    /// The project, when nothing in it (or elsewhere) may be changed.
    only_read: Option<PathBuf>,
}

impl Closed {
    fn to(agent: &str, home: PathBuf, env: &dyn Fn(&str) -> bool) -> Self {
        let mut paths: Vec<&str> = OTHERS.to_vec();
        // Some reach their model with the person's cloud login.
        let settings: String = SETTINGS
            .iter()
            .filter(|(id, _)| *id == agent)
            .filter_map(|(_, path)| std::fs::read_to_string(home.join(path)).ok())
            .flat_map(|text| text.lines().filter(|line| !is_remark(line)).map(str::to_lowercase).collect::<Vec<_>>())
            .collect();
        let by = |cloud: &str| {
            let switch = format!("CLAUDE_CODE_USE_{}", cloud.to_uppercase());
            settings.contains(cloud) || (agent == "claude" && env(&switch))
        };
        if agent != "kiro-cli" && !by("bedrock") {
            paths.extend(AWS);
        }
        let vertex = matches!(agent, "gemini" | "agy" | "qwen") && env("GOOGLE_GENAI_USE_VERTEXAI");
        if !vertex && !by("vertex") {
            paths.extend(GCLOUD);
        }
        let own = OWN_ENV.iter().find(|(id, _)| *id == agent).map(|(_, folder)| *folder);
        let mut records: Vec<PathBuf> = [dragent_paths::home(), home.join(".dragent"), home.join(".dragent-dev")]
            .into_iter()
            .map(|path| path.canonicalize().unwrap_or(path))
            .collect();
        records.sort();
        records.dedup();
        Self { home, paths, records, own, keychain: false, only_read: None }
    }

    fn logins(mut self, agent: &str, logins: bool) -> Self {
        if !logins {
            return self;
        }
        // Codex can be told to keep its sign-in there.
        let told = || {
            let settings = std::fs::read_to_string(self.home.join(".codex/config.toml")).unwrap_or_default();
            settings.lines().any(|line| {
                line.trim_start().starts_with("cli_auth_credentials_store") && !line.contains("\"file\"")
            })
        };
        self.keychain = WITHOUT_KEYCHAIN.contains(&agent) && !(agent == "codex" && told());
        let (keychain, uses_github) = (self.keychain, agent == "copilot");
        self.paths.extend(LOGINS.into_iter().filter(|path| match *path {
            "Library/Keychains" => keychain,
            GITHUB => !uses_github,
            _ => true,
        }));
        self
    }

    fn only_read(mut self, folder: &Path, only_read: bool) -> Self {
        self.only_read = only_read.then(|| {
            let top = top_of(folder);
            top.canonicalize().unwrap_or(top)
        });
        self
    }

    /// What an agent that may only read still writes: its own records, and
    /// passing files.
    fn scratch(&self) -> Vec<PathBuf> {
        let codex = std::env::var_os("CODEX_HOME").map_or_else(|| self.home.join(".codex"), PathBuf::from);
        [codex, dragent_paths::home(), std::env::temp_dir(), "/tmp".into(), "/dev".into()]
            .into_iter()
            .map(|path| path.canonicalize().unwrap_or(path))
            .collect()
    }
}

fn is_remark(line: &str) -> bool {
    line.trim_start().starts_with(['#', '/'])
}

/// The top of the project `folder` is in.
fn top_of(folder: &Path) -> PathBuf {
    folder.ancestors().find(|above| above.join(".git").exists()).unwrap_or(folder).to_path_buf()
}

/// The access an agent is held to by the wall alone. Only Codex needs it:
/// inside a wall it can't put up the sandbox it otherwise reads behind.
pub(super) fn holds_to_reading(agent: &str, access: Access) -> bool {
    agent == "codex" && access == Access::Plan && possible()
}

/// The command that runs `program args…` with the secret files closed.
#[cfg(target_os = "macos")]
pub(super) fn around(
    program: PathBuf,
    args: Vec<String>,
    agent: &str,
    folder: &Path,
    only_read: bool,
    logins: bool,
    env: &dyn Fn(&str) -> bool,
) -> Option<(PathBuf, Vec<String>)> {
    if !possible() {
        return None;
    }
    // Rules are about real paths.
    let home = dirs::home_dir()?;
    let home = home.canonicalize().unwrap_or(home);
    let mut all = vec!["-p".to_string(), rules(&Closed::to(agent, home, env).logins(agent, logins).only_read(folder, only_read)), program.to_string_lossy().into_owned()];
    all.extend(args);
    Some((SANDBOX.into(), all))
}

/// Programs that check servers by the Mac's own certificates ask the Keychain
/// for them. Where that is closed they are given the same list as a file.
#[cfg(target_os = "macos")]
pub(super) fn certificates(agent: &str, logins: bool, set: &dyn Fn(&str) -> bool) -> Option<(String, String)> {
    const LIST: &str = "/etc/ssl/cert.pem";
    const NAMES: [&str; 3] = ["SSL_CERT_FILE", "SSL_CERT_DIR", "CODEX_CA_CERTIFICATE"];
    let closed = Closed::to(agent, dirs::home_dir()?, set).logins(agent, logins).keychain;
    let told = NAMES.iter().any(|name| set(name));
    (closed && !told && Path::new(LIST).is_file()).then(|| (NAMES[0].to_string(), LIST.to_string()))
}

#[cfg(not(target_os = "macos"))]
pub(super) fn certificates(_: &str, _: bool, _: &dyn Fn(&str) -> bool) -> Option<(String, String)> {
    None
}

/// The last rule that fits decides.
#[cfg(target_os = "macos")]
fn rules(closed: &Closed) -> String {
    let quoted = |path: &Path| format!("\"{}\"", path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""));
    // A moved or linked file would be open under its new name.
    const SHUT: &str = "deny file-read-data file-write* file-link";
    let open = match closed.only_read {
        Some(_) => "allow file-read-data",
        None => "allow file-read-data file-write* file-link",
    };
    let mut rules = vec![
        "(version 1)".to_string(),
        "(allow default)".to_string(),
        // It runs as the system does, which is refused in here; agents use it
        // to look after what they started.
        "(allow process-exec (literal \"/bin/ps\") (with no-sandbox))".to_string(),
    ];
    if closed.keychain {
        const KEEPERS: [&str; 2] = ["com.apple.SecurityServer", "com.apple.securityd.xpc"];
        for keeper in KEEPERS {
            rules.push(format!("(deny mach-lookup (global-name \"{keeper}\"))"));
        }
    }
    if let Some(project) = &closed.only_read {
        rules.push("(deny file-write*)".into());
        for path in closed.scratch() {
            rules.push(format!("(allow file-write* (subpath {}))", quoted(&path)));
        }
        rules.push(format!("(deny file-write* (subpath {}))", quoted(project)));
    }
    for name in [
        r"\.env(\.[^/]*)?",
        r"\.envrc",
        r"id_(rsa|dsa|ecdsa|ed25519)(_sk)?",
        r"[^/]*\.(p12|pfx|p8|ppk)",
        r"[^/]*(key|private)[^/]*\.pem",
        r"[^/]*service[-_]?account[^/]*\.json",
    ] {
        rules.push(format!("({SHUT} (regex #\"/{name}$\"))"));
    }
    for word in EXAMPLES {
        rules.push(format!("({open} (regex #\"/\\.env\\.([^/]*\\.)?{word}$\"))"));
    }
    if let Some(own) = closed.own {
        rules.push(format!("({open} (literal {}))", quoted(&closed.home.join(own).join(".env"))));
    }
    for path in &closed.paths {
        rules.push(format!("({SHUT} (subpath {}))", quoted(&closed.home.join(path))));
    }
    for records in &closed.records {
        for (folder, name) in [
            ("", r"/dragent\.sqlite[^/]*$"),
            ("", "/pty-history/"),
            ("", r"/history\.jsonl$"),
            ("workspaces", r"\.sqlite[^/]*$"),
            ("terminal-blocks", "/"),
        ] {
            // The person's own checkouts live there too.
            rules.push(format!(
                "({SHUT} (require-all (subpath {}) (require-not (subpath {})) (regex #\"{name}\")))",
                quoted(&records.join(folder)),
                quoted(&records.join("worktrees")),
            ));
        }
    }
    let ssh = closed.home.join(SSH);
    rules.push(format!("({SHUT} (subpath {}))", quoted(&ssh)));
    rules.push(format!("(allow file-read-data (literal {}))", quoted(&ssh)));
    for name in SSH_OPEN {
        rules.push(format!("({open} (literal {}))", quoted(&ssh.join(name))));
    }
    rules.push(format!(
        "(allow file-read-data (require-all (subpath {}) (regex #\"\\.pub$\")))",
        quoted(&ssh)
    ));
    rules.join("\n")
}

/// The command that runs `program args…` with the secret files closed.
#[cfg(target_os = "linux")]
pub(super) fn around(
    program: PathBuf,
    args: Vec<String>,
    agent: &str,
    folder: &Path,
    only_read: bool,
    logins: bool,
    env: &dyn Fn(&str) -> bool,
) -> Option<(PathBuf, Vec<String>)> {
    if !possible() {
        return None;
    }
    let (no_file, no_folder) = lids()?;
    let closed = Closed::to(agent, dirs::home_dir()?, env).logins(agent, logins).only_read(folder, only_read);
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let mut all: Vec<String> = vec!["--die-with-parent".into()];
    match &closed.only_read {
        None => all.extend(["--dev-bind", "/", "/"].map(String::from)),
        Some(project) => {
            all.extend(["--ro-bind", "/", "/"].map(String::from));
            for path in closed.scratch().iter().filter(|path| path.exists()) {
                all.extend(["--dev-bind".into(), text(path), text(path)]);
            }
            all.extend(["--ro-bind".into(), text(project), text(project)]);
        }
    }
    for path in secret_files(&closed, folder) {
        let lid = if path.is_dir() { &no_folder } else { &no_file };
        all.extend(["--ro-bind".into(), lid.to_string_lossy().into_owned(), path.to_string_lossy().into_owned()]);
    }
    all.extend(["--".into(), program.to_string_lossy().into_owned()]);
    all.extend(args);
    Some((BWRAP.into(), all))
}

/// Nobody may open these; they are put over what is closed.
#[cfg(target_os = "linux")]
fn lids() -> Option<(PathBuf, PathBuf)> {
    use std::os::unix::fs::PermissionsExt;
    let home = dragent_paths::home().join("closed");
    let (file, folder) = (home.join("file"), home.join("folder"));
    std::fs::create_dir_all(&folder).ok()?;
    if !file.exists() {
        std::fs::write(&file, "").ok()?;
    }
    for path in [&file, &folder] {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).ok()?;
    }
    Some((file, folder))
}

/// The secret files there are now, in the home folder and in the project
/// `folder` is in.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn secret_files(closed: &Closed, folder: &Path) -> Vec<PathBuf> {
    const MOST_ENTRIES: usize = 50_000;
    let mut found: Vec<PathBuf> =
        closed.paths.iter().map(|path| closed.home.join(path)).filter(|path| path.exists()).collect();
    for entry in std::fs::read_dir(closed.home.join(SSH)).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !SSH_OPEN.contains(&name.as_ref()) && !name.ends_with(".pub") {
            found.push(entry.path());
        }
    }
    closed.records.iter().for_each(|home| found.extend(records_in(home)));
    let top = top_of(folder);
    let mut folders = std::collections::VecDeque::from([top.clone()]);
    // Settings above the project count for it too.
    for above in top.ancestors().skip(1) {
        found.extend([".env", ".envrc"].map(|name| above.join(name)).into_iter().filter(|path| path.is_file()));
    }
    let mut looked = 0;
    while let Some(folder) = folders.pop_front() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            looked += 1;
            if looked > MOST_ENTRIES {
                log::warn!("[chat] {} is too large to close every secret file in it", top.display());
                return found;
            }
            let Ok(kind) = entry.file_type() else { continue };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir() {
                if !matches!(name.as_ref(), ".git" | "node_modules" | "target" | ".venv" | "venv") {
                    folders.push_back(entry.path());
                }
            } else if kind.is_file() && is_secret(&name) {
                found.push(entry.path());
            }
        }
    }
    if let Some(own) = closed.own {
        let own = closed.home.join(own).join(".env");
        found.retain(|path| *path != own);
    }
    found
}

/// What Dragent keeps in `home` of the person's terminals.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn records_in(home: &Path) -> Vec<PathBuf> {
    let inside = |folder: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect()
    };
    let is_database = |path: &PathBuf| path.file_name().is_some_and(|name| name.to_string_lossy().contains(".sqlite"));
    let mut found = vec![home.join("terminal-blocks"), home.join("history.jsonl")];
    for folder in inside(&home.join("organisations")).into_iter().chain([home.to_path_buf()]) {
        found.push(folder.join("pty-history"));
        found.extend(["", "-wal", "-shm"].map(|end| folder.join(format!("dragent.sqlite{end}"))));
    }
    for folder in inside(&home.join("workspaces")) {
        found.extend(inside(&folder).into_iter().filter(is_database));
    }
    found.retain(|path| path.exists());
    found
}

/// A file called `name` holds secrets, wherever it is.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn is_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let ends = |ends: &[&str]| ends.iter().any(|end| name.ends_with(end));
    if name == ".env" || name.starts_with(".env.") {
        return !EXAMPLES.iter().any(|word| name.ends_with(&format!(".{word}")));
    }
    let key = name.strip_prefix("id_").map(|kind| kind.trim_end_matches("_sk"));
    name == ".envrc"
        || key.is_some_and(|kind| matches!(kind, "rsa" | "dsa" | "ecdsa" | "ed25519"))
        || ends(&[".p12", ".pfx", ".p8", ".ppk"])
        || (ends(&[".pem"]) && (name.contains("key") || name.contains("private")))
        || (ends(&[".json"])
            && ["service-account", "service_account", "serviceaccount"].iter().any(|word| name.contains(word)))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn around(
    _program: PathBuf,
    _args: Vec<String>,
    _agent: &str,
    _folder: &Path,
    _only_read: bool,
    _logins: bool,
    _env: &dyn Fn(&str) -> bool,
) -> Option<(PathBuf, Vec<String>)> {
    None
}

// ── The environment ───────────────────────────────────────────────────────

/// Beginnings of the variables an agent signs in with.
fn own_variables(agent: &str) -> &'static [&'static str] {
    match agent {
        "claude" => &["ANTHROPIC_", "CLAUDE_"],
        "codex" => &["OPENAI_", "CODEX_", "AZURE_OPENAI_"],
        "gemini" => &["GEMINI_", "GOOGLE_"],
        "agy" => &["AGY_", "ANTIGRAVITY_", "GEMINI_", "GOOGLE_"],
        "qwen" => &["QWEN_", "DASHSCOPE_", "BAILIAN_", "OPENAI_"],
        "cursor-agent" => &["CURSOR_"],
        "copilot" => &["COPILOT_", "GH_", "GITHUB_"],
        "grok" => &["GROK_", "XAI_"],
        "kimi" => &["KIMI_", "MOONSHOT_"],
        "kiro-cli" => &["KIRO_", "AWS_"],
        "auggie" => &["AUGMENT_"],
        "droid" => &["FACTORY_"],
        "devin" => &["DEVIN_", "WINDSURF_"],
        "codebuddy" => &["CODEBUDDY_"],
        "qodercli" => &["QODER_"],
        "vibe" => &["VIBE_", "MISTRAL_"],
        "junie" => &["JUNIE_", "JETBRAINS_"],
        "autohand" => &["AUTOHAND_"],
        "amp" => &["AMP_"],
        // These work with a model of any provider, by its key.
        _ => &[
            "ANTHROPIC_", "OPENAI_", "AZURE_OPENAI_", "GEMINI_", "GOOGLE_API", "GOOGLE_GENERATIVE_AI_", "OPENROUTER_",
            "GROQ_", "XAI_", "MISTRAL_", "DEEPSEEK_", "CEREBRAS_", "TOGETHER_", "FIREWORKS_", "MOONSHOT_", "KIMI_",
            "ZHIPU", "ZAI_", "MINIMAX_", "DASHSCOPE_", "PERPLEXITY_", "HF_", "HUGGINGFACE_", "NVIDIA_", "OPENCODE_",
            "KILO", "GOOSE_", "MUSE_", "META_", "OMP_", "PI_", "HERMES_", "NOUS_", "MIMO", "XIAOMI_", "OLLAMA_",
            "CLINE_",
        ],
    }
}

/// `name` is a variable with a secret that is none of `agent`'s business.
pub(super) fn is_secret_variable(name: &str, agent: &str) -> bool {
    let name = name.to_ascii_uppercase();
    // How to reach a helper program or Dragent, not a secret itself.
    if name.starts_with("DRAGENT_") || name.ends_with("_ASKPASS") || name.ends_with("_AUTH_SOCK") {
        return false;
    }
    if own_variables(agent).iter().any(|own| name.starts_with(own)) {
        return false;
    }
    let words: Vec<&str> = name.split('_').collect();
    let last = words.last().copied().unwrap_or_default();
    words.iter().any(|word| {
        matches!(*word, "PASSWORD" | "PASSWD" | "PASSPHRASE" | "SECRET" | "SECRETS" | "APIKEY" | "CREDENTIALS" | "DSN")
    }) || matches!(last, "TOKEN" | "PASS" | "PAT" | "PW" | "PGPASSWORD")
        || (last == "KEY" && words.len() > 1)
        || matches!(name.as_str(), "DATABASE_URL" | "REDIS_URL" | "MONGODB_URI" | "MONGO_URL" | "POSTGRES_URL" | "PGPASSWORD")
}

#[cfg(all(test, unix))]
#[path = "wall_tests.rs"]
mod tests;
