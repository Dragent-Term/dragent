//! Agents that draw in the middle of the terminal's text unless a setting of
//! their own tells them to take the whole screen: which setting that is, and
//! turning it on and off in their settings file. Agents that always take the
//! whole screen, or can't, have none.

use serde_json::Value;

use crate::development::{DevelopmentRequest, DevelopmentResponse, FsRequest};
use crate::jsonc;

/// Runs a request on the machine whose agents these are.
pub type Run<'a> = &'a dyn Fn(DevelopmentRequest) -> Result<DevelopmentResponse, String>;

enum Way {
    /// A JSON value: where it is, what turns the full screen on, and what
    /// turns it off (`None` for taking it out).
    Json { path: &'static [&'static str], on: fn() -> Value, off: Option<fn() -> Value> },
    /// `section:` with `key: on` under it, in YAML.
    Yaml { section: &'static str, key: &'static str, on: &'static str },
}

struct Setting {
    /// The command it is started with.
    agent: &'static str,
    /// From the home folder.
    file: &'static str,
    way: Way,
}

const SETTINGS: [Setting; 6] = [
    Setting {
        agent: "claude",
        file: ".claude/settings.json",
        // Left out, what it does depends on when it was first used.
        way: Way::Json { path: &["tui"], on: || "fullscreen".into(), off: Some(|| "default".into()) },
    },
    Setting {
        agent: "gemini",
        file: ".gemini/settings.json",
        way: Way::Json { path: &["ui", "useAlternateBuffer"], on: || true.into(), off: None },
    },
    Setting {
        agent: "qodercli",
        file: ".qoder/settings.json",
        way: Way::Json { path: &["ui", "useAlternateBuffer"], on: || true.into(), off: None },
    },
    Setting {
        agent: "agy",
        file: ".gemini/antigravity-cli/settings.json",
        way: Way::Json { path: &["altScreenMode"], on: || "always".into(), off: None },
    },
    Setting {
        agent: "kiro-cli",
        file: ".kiro/settings/cli.json",
        way: Way::Json { path: &["chat.startFullscreen"], on: || true.into(), off: None },
    },
    Setting {
        agent: "hermes",
        file: ".hermes/config.yaml",
        way: Way::Yaml { section: "display", key: "interface", on: "tui" },
    },
];

/// People who first used Claude Code from this day on have it full screen
/// without a setting.
const CLAUDE_FULL_SINCE: &str = "2026-05-06";

/// Why it couldn't be turned on or off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The agent's settings file (from the home folder) isn't written in a
    /// way that can be changed without risk.
    Unclear(String),
    Other(String),
}

/// The agents with such a setting, by the command they are started with.
pub fn agents() -> impl Iterator<Item = &'static str> {
    SETTINGS.iter().map(|setting| setting.agent)
}

fn setting(agent: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|setting| setting.agent == agent)
}

fn home(run: Run) -> Result<String, String> {
    match run(DevelopmentRequest::Environment)? {
        DevelopmentResponse::Environment { home, .. } => Ok(home),
        _ => Err("The machine returned an invalid environment.".into()),
    }
}

/// A file's text; empty when there is none.
fn read(run: Run, path: &str) -> Result<String, String> {
    let there = run(DevelopmentRequest::Fs(FsRequest::Stat { path: path.into() }))?;
    if !matches!(there, DevelopmentResponse::Stat(stat) if stat.exists) {
        return Ok(String::new());
    }
    match run(DevelopmentRequest::Fs(FsRequest::Read { path: path.into() }))? {
        DevelopmentResponse::File { data, .. } => String::from_utf8(data).map_err(|error| error.to_string()),
        _ => Err("The machine returned an invalid file.".into()),
    }
}

/// Whether `agent` takes the whole screen on the machine `run` reaches.
/// `None` for one without such a setting, or when its settings can't be read.
pub fn is_on(run: Run, agent: &str) -> Option<bool> {
    states(run, &[agent]).first().map(|(_, on)| *on)
}

/// Those of `among` with such a setting, and whether it is on.
pub fn states(run: Run, among: &[&str]) -> Vec<(&'static str, bool)> {
    let wanted: Vec<_> = SETTINGS.iter().filter(|setting| among.contains(&setting.agent)).collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let Ok(home) = home(run) else { return Vec::new() };
    wanted
        .into_iter()
        .filter_map(|setting| {
            let text = read(run, &format!("{home}/{}", setting.file)).ok()?;
            let on = said(setting, &text).unwrap_or_else(|| {
                let started = || {
                    let own = jsonc::parse(&read(run, &format!("{home}/.claude.json")).ok()?)?;
                    Some(own.get("firstStartTime")?.as_str()?.to_string())
                };
                setting.agent == "claude" && started().is_none_or(|day| day.as_str() >= CLAUDE_FULL_SINCE)
            });
            Some((setting.agent, on))
        })
        .collect()
}

/// What `text` says about it; `None` when it says nothing.
fn said(setting: &Setting, text: &str) -> Option<bool> {
    match &setting.way {
        Way::Json { path, on, .. } => Some(*jsonc::at(&jsonc::parse(text)?, path)? == on()),
        Way::Yaml { section, key, on } => {
            let (_, line) = yaml(text, section, key).ok()?.key?;
            let value = line.split_once(':')?.1.split(" #").next()?;
            Some(value.trim().trim_matches(['"', '\'']) == *on)
        }
    }
}

/// `text` with it on or off; `None` when it can't be changed without risk.
fn changed(setting: &Setting, text: &str, on: bool) -> Option<String> {
    match &setting.way {
        Way::Json { path, on: value, off } => {
            let value = if on { Some(value()) } else { off.map(|off| off()) };
            jsonc::change(text, path, value.as_ref())
        }
        Way::Yaml { section, key, on: value } => {
            let found = yaml(text, section, key).ok()?;
            let line = if text.contains("\r\n") { "\r\n" } else { "\n" };
            let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
            match (on, found.key, found.section) {
                (true, Some((at, _)), _) => {
                    lines[at] = format!("{}{key}: {value}{line}", found.indent);
                }
                (true, None, Some(at)) => {
                    if !lines[at].ends_with('\n') {
                        lines[at].push_str(line);
                    }
                    lines.insert(at + 1, format!("{}{key}: {value}{line}", found.indent));
                }
                (true, None, None) => {
                    if lines.last().is_some_and(|last| !last.ends_with('\n')) {
                        lines.push(line.into());
                    }
                    lines.push(format!("{section}:{line}  {key}: {value}{line}"));
                }
                (false, Some((at, _)), section) => {
                    lines.remove(at);
                    if let Some(section) = section.filter(|_| found.alone) {
                        lines.remove(section);
                    }
                }
                (false, None, _) => {}
            }
            Some(lines.concat())
        }
    }
}

#[derive(Default)]
struct Yaml<'a> {
    /// The section's line, the key's, and what the key's begins with.
    section: Option<usize>,
    key: Option<(usize, &'a str)>,
    indent: String,
    /// Nothing else is in the section.
    alone: bool,
}

/// Where `key` is under the top-level `section`. An error when the section
/// is written another way than one key a line.
fn yaml<'a>(text: &'a str, section: &str, key: &str) -> Result<Yaml<'a>, ()> {
    let mut found = Yaml { indent: "  ".into(), alone: true, ..Default::default() };
    let mut inside = false;
    let mut first = true;
    for (at, line) in text.lines().enumerate() {
        let body = line.trim_start_matches(' ');
        if body.trim().is_empty() || body.starts_with('#') {
            continue;
        }
        let spaces = line.len() - body.len();
        if body.starts_with('\t') || (spaces == 0 && (body.starts_with('{') || body.starts_with("---") && at > 0)) {
            return Err(());
        }
        let after = |name: &str| body.strip_prefix(name)?.strip_prefix(':');
        if spaces == 0 {
            inside = false;
            if let Some(rest) = after(section) {
                if found.section.is_some() || !rest.split('#').next().unwrap_or_default().trim().is_empty() {
                    return Err(());
                }
                found.section = Some(at);
                inside = true;
            }
        } else if inside {
            if first {
                found.indent = " ".repeat(spaces);
                first = false;
            }
            if spaces == found.indent.len() && after(key).is_some() {
                found.key = Some((at, body));
            } else {
                found.alone = false;
            }
        }
    }
    Ok(found)
}

/// Turn `agent`'s full screen on or off, everything else in its settings
/// left as it is. It counts from the agent's next start.
pub fn switch(run: Run, agent: &str, on: bool) -> Result<(), Problem> {
    let Some(setting) = setting(agent) else {
        return Err(Problem::Other(format!("{agent} has no such setting")));
    };
    let home = home(run).map_err(Problem::Other)?;
    let path = format!("{home}/{}", setting.file);
    let text = read(run, &path).map_err(Problem::Other)?;
    let new = changed(setting, &text, on).ok_or_else(|| Problem::Unclear(format!("~/{}", setting.file)))?;
    if new == text {
        return Ok(());
    }
    let fs = |request| run(DevelopmentRequest::Fs(request)).map(|_| ()).map_err(Problem::Other);
    if let Some((folder, _)) = path.rsplit_once('/') {
        fs(FsRequest::CreateDir { path: folder.into() })?;
    }
    fs(FsRequest::Write { path, data: new.into_bytes() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    /// A machine with these files.
    struct Machine(RefCell<BTreeMap<String, String>>);

    impl Machine {
        fn with(files: &[(&str, &str)]) -> Self {
            Self(RefCell::new(files.iter().map(|(path, text)| (format!("/me/{path}"), text.to_string())).collect()))
        }

        fn run(&self, request: DevelopmentRequest) -> Result<DevelopmentResponse, String> {
            let DevelopmentRequest::Fs(request) = request else {
                let text = String::new;
                return Ok(DevelopmentResponse::Environment {
                    home: "/me".into(),
                    os: text(),
                    arch: text(),
                    shell: text(),
                    tools: Vec::new(),
                });
            };
            let mut files = self.0.borrow_mut();
            Ok(match request {
                FsRequest::Stat { path } => DevelopmentResponse::Stat(crate::development::FsStat {
                    exists: files.contains_key(&path),
                    ..Default::default()
                }),
                FsRequest::Read { path } => DevelopmentResponse::File {
                    data: files[&path].clone().into_bytes(),
                    revision: String::new(),
                },
                FsRequest::Write { path, data } => {
                    files.insert(path, String::from_utf8(data).unwrap());
                    DevelopmentResponse::Done
                }
                _ => DevelopmentResponse::Done,
            })
        }

        fn text(&self, path: &str) -> String {
            self.0.borrow().get(&format!("/me/{path}")).cloned().unwrap_or_default()
        }
    }

    #[test]
    fn each_agents_own_setting_goes_on_and_off_again() {
        for setting in &SETTINGS {
            let machine = Machine::with(&[]);
            let run = |request| machine.run(request);
            switch(&run, setting.agent, true).unwrap();
            assert_eq!(is_on(&run, setting.agent), Some(true), "{}", setting.agent);
            switch(&run, setting.agent, false).unwrap();
            assert_eq!(is_on(&run, setting.agent), Some(false), "{}: {}", setting.agent, machine.text(setting.file));
        }
        let machine = Machine::with(&[]);
        let run = |request| machine.run(request);
        switch(&run, "gemini", true).unwrap();
        switch(&run, "hermes", true).unwrap();
        switch(&run, "kiro-cli", true).unwrap();
        assert_eq!(machine.text(".gemini/settings.json"), "{\n  \"ui\": {\n    \"useAlternateBuffer\": true\n  }\n}\n");
        assert_eq!(machine.text(".hermes/config.yaml"), "display:\n  interface: tui\n");
        assert_eq!(machine.text(".kiro/settings/cli.json"), "{\n  \"chat.startFullscreen\": true\n}\n");
        assert_eq!(is_on(&run, "codex"), None);
    }

    #[test]
    fn claude_is_full_screen_without_a_setting_for_those_new_to_it() {
        let old = Machine::with(&[(".claude.json", r#"{"firstStartTime":"2026-03-09T13:40:51.421Z"}"#)]);
        assert_eq!(is_on(&|request| old.run(request), "claude"), Some(false));
        let new = Machine::with(&[(".claude.json", r#"{"firstStartTime":"2026-06-09T13:40:51.421Z"}"#)]);
        assert_eq!(is_on(&|request| new.run(request), "claude"), Some(true));
    }

    #[test]
    fn hermes_other_settings_stay_as_they_are() {
        let hermes = setting("hermes").unwrap();
        for text in [
            "model: x\ndisplay:\n    compact: false # small\n\n    skin: ares\nagent:\n  interface: 3\n",
            "display:\n  compact: false",
            "a: 1",
            "# mine\na: 1\n",
        ] {
            let on = changed(hermes, text, true).unwrap();
            assert_eq!(said(hermes, &on), Some(true), "{on}");
            assert_eq!(changed(hermes, &on, false).unwrap().trim_end(), text.trim_end(), "{on}");
        }
        let own = "display:\n  interface: 'cli' # plain\n  skin: ares\n";
        assert_eq!(said(hermes, own), Some(false));
        assert_eq!(changed(hermes, own, true).unwrap(), "display:\n  interface: tui\n  skin: ares\n");
        // Written in a way that isn't one key a line.
        assert_eq!(changed(hermes, "display: {interface: cli}\n", true), None);
    }

    #[test]
    fn settings_that_cant_be_read_are_not_written_over() {
        let machine = Machine::with(&[(".gemini/settings.json", "{\"ui\": ")]);
        let run = |request| machine.run(request);
        assert_eq!(switch(&run, "gemini", true), Err(Problem::Unclear("~/.gemini/settings.json".into())));
        assert_eq!(machine.text(".gemini/settings.json"), "{\"ui\": ");
        // It says nothing that turns it on.
        assert_eq!(is_on(&run, "gemini"), Some(false));
    }
}
