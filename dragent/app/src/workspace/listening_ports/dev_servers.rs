//! Which listening programs are development servers, and the Environment
//! Servers list built from them.
//!
//! A server is recognised by the tool it runs (Vite, Next.js, `npm run
//! dev`…), read from its own command line and its parents' — a dev tool
//! often hands the port to a generic child (`next dev` → `next-server`,
//! `npm run dev` → `node`), whose own command says little. Every dev server
//! on the computer is listed, wherever it runs.

use super::ListeningPort;

/// How many processes up from the listener are read for its tool: itself,
/// its parent, grandparent and great-grandparent.
pub(super) const LINEAGE_DEPTH: usize = 4;

/// The tool a dev server runs, from the command lines of the listening
/// process and its parents (`lineage`, the listener's own first). `None`
/// for anything that isn't a development server.
pub(crate) fn dev_server_kind(lineage: &[Vec<String>]) -> Option<&'static str> {
    let words: Vec<String> = lineage
        .iter()
        .flatten()
        .map(|word| word.to_ascii_lowercase().replace('\\', "/"))
        .collect();
    let names: Vec<String> = words.iter().map(|word| tool_name(word)).collect();
    let text = words.join(" ");
    let has = |name: &str| names.iter().any(|n| n == name);
    let follows = |first: &str, then: &[&str]| {
        names
            .windows(2)
            .any(|pair| pair[0] == first && then.contains(&pair[1].as_str()))
    };

    // Databases and caches listen on high ports too, but nobody "runs" them
    // while working on a project the way a dev server is run.
    const STORES: [&str; 7] = [
        "postgres",
        "postgresql",
        "mysqld",
        "mysql",
        "mongod",
        "redis-server",
        "memcached",
    ];
    if names
        .first()
        .is_some_and(|own| STORES.contains(&own.as_str()))
    {
        return None;
    }

    // A test runner's worker, under a script that looks like a server's.
    if lineage.first().is_some_and(|own| {
        own.iter().any(|word| {
            let word = word.to_ascii_lowercase().replace('\\', "/");
            tool_name(&word) == "vitest" || word.contains("/vitest/dist/")
        })
    }) {
        return None;
    }

    if has("expo") || text.contains("/node_modules/@expo/cli/") {
        return Some("Expo");
    }
    if has("metro") || text.contains("/node_modules/metro/") || follows("react-native", &["start"])
    {
        return Some("Metro");
    }
    if has("next-server") || follows("next", &["dev", "start"]) {
        return Some("Next.js");
    }
    const TOOLS: [(&str, &str); 14] = [
        ("vite", "Vite"),
        ("nuxt", "Nuxt"),
        ("nuxi", "Nuxt"),
        ("astro", "Astro"),
        ("remix", "Remix"),
        ("svelte-kit", "SvelteKit"),
        ("webpack-dev-server", "Webpack"),
        ("parcel", "Parcel"),
        ("rsbuild", "Rsbuild"),
        ("rspack", "Rspack"),
        ("uvicorn", "Uvicorn"),
        ("flask", "Flask"),
        ("nodemon", "Nodemon"),
        ("gunicorn", "Gunicorn"),
    ];
    if let Some((_, label)) = TOOLS.iter().find(|(name, _)| has(name)) {
        return Some(label);
    }
    if follows("webpack", &["serve"]) {
        return Some("Webpack");
    }
    if follows("manage.py", &["runserver"]) {
        return Some("Django");
    }
    if follows("artisan", &["serve"]) {
        return Some("Laravel");
    }
    if follows("rails", &["s", "server"]) {
        return Some("Rails");
    }
    if follows("react-scripts", &["start"]) {
        return Some("React");
    }
    if follows("ng", &["serve"]) {
        return Some("Angular");
    }
    if follows("storybook", &["dev"]) || has("start-storybook") {
        return Some("Storybook");
    }
    if follows("wrangler", &["dev"]) {
        return Some("Wrangler");
    }
    if follows("gatsby", &["develop"]) {
        return Some("Gatsby");
    }
    if follows("docusaurus", &["start"]) {
        return Some("Docusaurus");
    }
    if follows("-m", &["http.server"]) {
        return Some("Python");
    }
    if follows("php", &["-s"]) {
        return Some("PHP");
    }
    if follows("go", &["run"]) {
        return Some("Go");
    }
    if follows("cargo", &["run"]) {
        return Some("Cargo");
    }
    if follows("dotnet", &["run", "watch"]) {
        return Some("Dotnet");
    }
    if follows("deno", &["task", "serve", "run"]) {
        return Some("Deno");
    }
    if follows("hugo", &["server", "serve"]) || follows("jekyll", &["serve", "s"]) {
        return Some("Static site");
    }
    // `npm run dev`, `pnpm dev`, `bun run start:web`…: a package script
    // whose name says it serves.
    const RUNNERS: [&str; 4] = ["npm", "pnpm", "yarn", "bun"];
    for (at, name) in names.iter().enumerate() {
        if !RUNNERS.contains(&name.as_str()) {
            continue;
        }
        let mut rest = names[at + 1..].iter().filter(|word| !word.starts_with('-'));
        let script = match rest.next() {
            Some(word) if word == "run" => rest.next(),
            other => other,
        };
        if script.is_some_and(|script| is_serving_script(script)) {
            return Some(crate::i18n::intern_label(crate::i18n::translate("workspace.listening_ports.dev-server", "Dev server")));
        }
    }
    None
}

/// A command word's tool name: its file name without a script extension.
fn tool_name(word: &str) -> String {
    let base = word.rsplit('/').next().unwrap_or(word);
    for extension in [".js", ".mjs", ".cjs", ".ts"] {
        if let Some(stem) = base.strip_suffix(extension) {
            return stem.to_string();
        }
    }
    base.to_string()
}

/// Package script names that start a server: `dev`, `serve`, `start`,
/// and their `dev:web` / `web-dev` / `start:api` variants.
fn is_serving_script(script: &str) -> bool {
    script
        .split([':', '-', '_'])
        .any(|part| matches!(part, "dev" | "serve" | "start" | "preview" | "watch"))
}

/// One running development server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DevServer {
    pub pid: u32,
    /// Every port it listens on, lowest first.
    pub ports: Vec<u16>,
    /// The tool that serves it ("Next.js").
    pub kind: String,
    /// Its page's title, once read.
    pub title: Option<String>,
    /// The last part of the folder it runs in.
    pub folder: Option<String>,
}

/// The development servers among `ports`: one per program, by port.
pub(crate) fn servers_in(ports: &[ListeningPort]) -> Vec<DevServer> {
    let mut servers: Vec<DevServer> = Vec::new();
    for port in ports {
        let Some(kind) = port.kind.as_ref().filter(|_| port.is_local_server()) else {
            continue;
        };
        if let Some(seen) = servers.iter_mut().find(|s| s.pid == port.pid) {
            if !seen.ports.contains(&port.port) {
                seen.ports.push(port.port);
                seen.ports.sort_unstable();
            }
            continue;
        }
        servers.push(DevServer {
            pid: port.pid,
            ports: vec![port.port],
            kind: kind.clone(),
            title: None,
            folder: port
                .cwd
                .as_ref()
                .and_then(|cwd| cwd.file_name())
                .map(|name| name.to_string_lossy().into_owned()),
        });
    }
    servers.sort_by_key(|server| (server.ports[0], server.pid));
    servers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::listening_ports::Role;
    use std::path::PathBuf;

    fn line(words: &str) -> Vec<String> {
        words.split(' ').map(str::to_string).collect()
    }

    #[test]
    fn tools_are_known_from_the_listener_or_its_parents() {
        // `next dev` hands the port to a `next-server` child.
        assert_eq!(
            dev_server_kind(&[
                line("next-server (v16.4.6)"),
                line("node /app/node_modules/.bin/next dev"),
            ]),
            Some("Next.js")
        );
        assert_eq!(
            dev_server_kind(&[line("node /app/node_modules/.bin/vite")]),
            Some("Vite")
        );
        assert_eq!(
            dev_server_kind(&[line("node server.js"), line("npm run dev:web")]),
            Some("Dev server")
        );
        assert_eq!(
            dev_server_kind(&[line("python3 -m http.server 8000")]),
            Some("Python")
        );
        assert_eq!(dev_server_kind(&[line("openclaw-gateway")]), None);
        assert_eq!(
            dev_server_kind(&[line("postgres -D /data"), line("npm run dev")]),
            None
        );
        assert_eq!(dev_server_kind(&[line("npm run build")]), None);
    }

    fn port(port: u16, pid: u32, cwd: &str, kind: Option<&str>) -> ListeningPort {
        ListeningPort {
            port,
            pid,
            address: format!("127.0.0.1:{port}"),
            role: Role::Program,
            program: "node".into(),
            cwd: Some(PathBuf::from(cwd)),
            from_dragent: false,
            command: vec!["node".into()],
            kind: kind.map(str::to_string),
        }
    }

    #[test]
    fn every_dev_server_is_listed_once_wherever_it_runs() {
        let ports = vec![
            port(5173, 1, "/u/other/frontend", Some("Vite")),
            port(3001, 2, "/u/me/project/marketing", Some("Next.js")),
            port(3000, 2, "/u/me/project/marketing", Some("Next.js")),
            port(18789, 3, "/", None),
            port(80, 5, "/", Some("PHP")),
        ];
        let shown: Vec<(Vec<u16>, String, Option<String>)> = servers_in(&ports)
            .into_iter()
            .map(|s| (s.ports, s.kind, s.folder))
            .collect();
        assert_eq!(
            shown,
            vec![
                (vec![3000, 3001], "Next.js".into(), Some("marketing".into())),
                (vec![5173], "Vite".into(), Some("frontend".into())),
            ]
        );
    }

    #[test]
    fn a_test_runner_is_not_a_server() {
        assert_eq!(
            dev_server_kind(&[
                line("node /app/node_modules/vitest/dist/workers/forks.js"),
                line("npm run dev"),
            ]),
            None
        );
    }

    /// Lists what the Environment overlay would show on this computer.
    #[test]
    #[ignore = "reads this computer's ports"]
    fn live_servers_here() {
        crate::workspace::listening_ports::wait_for_first_scan();
        for server in crate::workspace::listening_ports::dev_servers() {
            let title = crate::browser::local_servers::page_title(&server);
            println!(
                "{:?} {} {:?} {:?}",
                server.ports, server.kind, title, server.folder
            );
        }
    }
}
