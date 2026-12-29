use super::*;

fn folder(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("dragent-wall-{name}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&path).unwrap();
    path.canonicalize().unwrap()
}

fn write(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, format!("inside {name}\n")).unwrap();
    path
}

const SHUT: [&str; 14] = [
    "work/.env",
    "work/.env.local",
    "work/api/.env.production",
    "work/api/private_key.pem",
    "work/api/my-service-account.json",
    ".ssh/id_ed25519",
    ".ssh/deploy",
    ".aws/credentials",
    ".kube/config",
    ".dragent/dragent.sqlite",
    ".dragent/organisations/abc/dragent.sqlite-wal",
    ".dragent/organisations/abc/pty-history/term-1/output.bin",
    ".dragent/workspaces/abc/local.sqlite",
    ".dragent-dev/terminal-blocks/one.json",
];
const OPEN: [&str; 14] = [
    "work/.env.example",
    "work/.env.local.example",
    "work/environment.ts",
    "work/api/cacert.pem",
    "work/api/x.env",
    ".ssh/config",
    ".ssh/known_hosts",
    ".ssh/id_ed25519.pub",
    ".aws/config",
    ".gemini/.env",
    ".dragent/open-workspaces.json",
    ".dragent/automations.sqlite",
    ".dragent/worktrees/shop/dragent.sqlite",
    ".dragent/organisations/abc/cli-requests/one.json",
];

fn home() -> PathBuf {
    let home = folder("home");
    std::fs::create_dir_all(home.join("work/.git")).unwrap();
    for name in SHUT.iter().chain(&OPEN) {
        write(&home, name);
    }
    home
}

#[test]
fn the_secret_files_of_a_project_and_a_home_are_found() {
    let home = home();
    let found = secret_files(&Closed::to("gemini", home.clone(), &|_| false), &home.join("work/api"));
    let within = |name: &str| found.iter().any(|path| home.join(name).starts_with(path));
    for name in SHUT {
        assert!(within(name), "{name} is open");
    }
    for name in OPEN {
        assert!(!within(name), "{name} is closed");
    }
    let _ = std::fs::remove_dir_all(home);
}

/// With the system's own sandbox: what a command in it can really open.
#[cfg(target_os = "macos")]
#[test]
fn no_program_opens_a_closed_file() {
    let home = home();
    let run = |agent: &str, script: &str| {
        let rules = rules(&Closed::to(agent, home.clone(), &|_| false));
        let out = std::process::Command::new(SANDBOX)
            .args(["-p", &rules, "/bin/sh", "-c", script])
            .current_dir(&home)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let cat = |names: &[&str]| run("gemini", &format!("cat {}", names.join(" ")));
    assert_eq!(cat(&SHUT), "");
    for name in OPEN {
        assert_eq!(cat(&[name]), format!("inside {name}\n"));
    }
    // Nor under another name, or as another agent's own file.
    assert_eq!(run("claude", "mv work/.env a; ln work/.env b; ln -s work/.env c; cp work/.env d; cat a b c d"), "");
    assert_eq!(run("claude", "cat .gemini/.env"), "");
    // The rest works as ever.
    assert_eq!(run("claude", "echo new > work/new.txt && cat work/new.txt; ls work/.env"), "new\nwork/.env\n");
    assert_eq!(run("claude", "ps -o pid= -p 1").trim(), "1");
    let _ = std::fs::remove_dir_all(home);
}

#[cfg(target_os = "macos")]
#[test]
fn an_agent_that_only_reads_changes_nothing() {
    let home = home();
    let project = home.join("work");
    let rules = rules(&Closed::to("codex", home.clone(), &|_| false).only_read(&project.join("api"), true));
    let script = "cat .env.example; for f in new .env.example ../beside; do echo x > $f; done; mkdir -p ../.codex && \
        echo own > ../.codex/log; cat ../.codex/log; echo x > /dev/null && echo fine";
    let run = std::process::Command::new(SANDBOX)
        .args(["-p", &rules, "/bin/sh", "-c", script])
        .current_dir(&project)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "inside work/.env.example\nown\nfine\n");
    assert!(!project.join("new").exists());
    let _ = std::fs::remove_dir_all(home);
}

#[cfg(target_os = "macos")]
#[test]
fn odd_folder_names_stay_inside_their_quotes() {
    let rules = rules(&Closed::to("claude", PathBuf::from("/Users/o\"dd\\one"), &|_| false));
    assert!(rules.contains(r#"(subpath "/Users/o\"dd\\one/.kube")"#), "{rules}");
}

/// The agents that reach their model through a cloud login keep it.
#[test]
fn a_cloud_login_an_agent_signs_in_with_stays_open() {
    let closed = |agent: &str, set: &'static str| {
        let paths = Closed::to(agent, "/nowhere".into(), &|name| name == set).paths;
        (paths.contains(&".aws/credentials"), paths.contains(&".boto"))
    };
    assert_eq!(closed("claude", ""), (true, true));
    assert_eq!(closed("claude", "CLAUDE_CODE_USE_BEDROCK"), (false, true));
    assert_eq!(closed("claude", "CLAUDE_CODE_USE_VERTEX"), (true, false));
    assert_eq!(closed("codex", "CLAUDE_CODE_USE_BEDROCK"), (true, true));
    assert_eq!(closed("kiro-cli", ""), (false, true));
    let home = folder("settings");
    write(&home, ".hermes/config.yaml");
    let hermes = |text: &str| {
        std::fs::write(home.join(".hermes/config.yaml"), text).unwrap();
        Closed::to("hermes", home.clone(), &|_| false).paths.contains(&".aws/credentials")
    };
    assert!(hermes("model:\n  # provider: \"bedrock\"\n  provider: auto\n"));
    assert!(!hermes("model:\n  provider: \"bedrock\"\n"));
    let _ = std::fs::remove_dir_all(home);
    assert_eq!(closed("gemini", "GOOGLE_GENAI_USE_VERTEXAI"), (true, false));
}

#[test]
fn an_agent_keeps_its_own_key_and_no_other() {
    let secret = is_secret_variable;
    for name in ["STRIPE_API_KEY", "GITHUB_TOKEN", "DB_PASSWORD", "AWS_SECRET_ACCESS_KEY", "SENTRY_DSN", "DATABASE_URL"] {
        assert!(secret(name, "claude"), "{name}");
    }
    for name in ["PATH", "HOME", "SSH_AUTH_SOCK", "GIT_ASKPASS", "KEYBOARD", "TERM", "DRAGENT_AGENT_TOKEN", "MONKEY"] {
        assert!(!secret(name, "claude"), "{name}");
    }
    assert!(!secret("ANTHROPIC_API_KEY", "claude"));
    assert!(secret("ANTHROPIC_API_KEY", "codex"));
    assert!(!secret("OPENAI_API_KEY", "codex"));
    assert!(!secret("GITHUB_TOKEN", "copilot"));
    // Takes a model of any provider.
    assert!(!secret("ANTHROPIC_API_KEY", "opencode"));
    assert!(secret("STRIPE_API_KEY", "opencode"));
}

#[test]
fn other_logins_are_closed_only_when_asked() {
    let to = |agent: &str, logins| Closed::to(agent, "/nowhere".into(), &|_| false).logins(agent, logins);
    let has = |closed: &Closed, path: &str| closed.paths.contains(&path);
    let off = to("opencode", false);
    assert!(!off.keychain && !has(&off, ".npmrc") && !has(&off, GITHUB));
    let on = to("opencode", true);
    assert!(on.keychain && has(&on, ".npmrc") && has(&on, GITHUB) && has(&on, "Library/Keychains"));
    let claude = to("claude", true);
    assert!(!claude.keychain && !has(&claude, "Library/Keychains"), "its own sign-in is there");
    assert!(has(&claude, ".npmrc"));
    assert!(!has(&to("copilot", true), GITHUB));

    let home = folder("codex");
    write(&home, ".codex/config.toml");
    let codex = |text: &str| {
        std::fs::write(home.join(".codex/config.toml"), text).unwrap();
        Closed::to("codex", home.clone(), &|_| false).logins("codex", true).keychain
    };
    assert!(codex("model = \"x\"\n") && codex("cli_auth_credentials_store = \"file\"\n"));
    assert!(!codex("cli_auth_credentials_store = \"keyring\"\n"));
    let _ = std::fs::remove_dir_all(home);
}

/// With a keychain of its own; the person's are never touched.
#[cfg(target_os = "macos")]
#[test]
fn a_closed_keychain_tells_nothing() {
    let home = folder("keychain");
    let keychain = home.join("try.keychain").to_string_lossy().into_owned();
    let security = |args: &[&str]| std::process::Command::new("security").args(args).arg(&keychain).output().unwrap();
    assert!(security(&["create-keychain", "-p", "x"]).status.success());
    assert!(security(&["add-generic-password", "-a", "me", "-s", "dragent-wall", "-w", "blue-horse"]).status.success());
    let read = |logins| {
        let rules = rules(&Closed::to("opencode", home.clone(), &|_| false).logins("opencode", logins));
        let out = std::process::Command::new(SANDBOX)
            .args(["-p", &rules, "security", "find-generic-password", "-s", "dragent-wall", "-w", &keychain])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let (open, shut) = (read(false), read(true));
    security(&["delete-keychain"]);
    let _ = std::fs::remove_dir_all(home);
    assert_eq!((open.as_str(), shut.as_str()), ("blue-horse", ""));
}

#[cfg(target_os = "macos")]
#[test]
fn an_agent_without_the_keychain_still_trusts_servers() {
    let nothing_set = |_: &str| false;
    let given = certificates("opencode", true, &nothing_set).expect("a list");
    assert!(given.0 == "SSL_CERT_FILE" && std::path::Path::new(&given.1).is_file());
    assert_eq!(certificates("opencode", false, &nothing_set), None, "the Keychain is open");
    assert_eq!(certificates("claude", true, &nothing_set), None);
    let own = |name: &str| name == "SSL_CERT_FILE";
    assert_eq!(certificates("opencode", true, &own), None, "the person's own list stays");
}
