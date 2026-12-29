//! What the agent set going beside itself: the team it leads, with each of
//! its workers, and the workspaces it made.

use std::path::{Path, PathBuf};

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, MainAxisSize, ParentElement, Shrinkable, Text, Wrap,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui_core::color::ColorU;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use super::card::Card;
use super::Suggestion;
use crate::chat::layout::first_line;
use crate::chat::tab::{agent_icon, crew::far};
use crate::chat::workers::{sign, Ask, Crew, Standing, Worker};
use crate::i18n::{translate, translate_fmt};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::view::actions::{TeamAct, TerminalAction};
use crate::theme::text_size;
use crate::workspace::team_place::TeamPlaceAction;
use crate::workspace::WorkspaceAction;

/// Workers with a line on the card above the command line: the output needs
/// its room. The others are on the board.
const FEW: usize = 6;

/// A workspace the agent made.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Made {
    pub name: String,
    pub path: PathBuf,
    /// Who works in it, by command key.
    pub agent: Option<String>,
}

/// `command` makes a workspace, with Dragent's own command line.
pub fn makes_workspace(command: &str) -> bool {
    speaks_of(command, &["workspaces", "workspace"], &["create", "new"])
}

/// `command` begins a team or gives it something to do.
pub fn leads_team(command: &str) -> bool {
    speaks_of(command, &["team"], &["create", "add", "start", "agents"]) || speaks_of(command, &["tasks", "task"], &["add", "start", "reopen", "reassign"])
}

fn speaks_of(command: &str, families: &[&str], verbs: &[&str]) -> bool {
    let words: Vec<&str> = command.split(|c: char| c.is_whitespace() || "\"';|&()".contains(c)).filter(|word| !word.is_empty()).collect();
    words.windows(3).any(|three| {
        let program = three[0].rsplit(['/', '\\']).next().unwrap_or_default();
        matches!(program, "dragent" | "dragent.cmd" | "$DRAGENT_AGENT_COMMAND") && families.contains(&three[1]) && verbs.contains(&three[2])
    })
}

/// What one of Dragent's own tools would be as a command: agents reach the
/// same things either way. `name` is as the agent writes it, such as
/// `mcp__dragent__team_create`.
pub fn as_command(name: &str) -> Option<String> {
    let name = name.trim();
    let after = &name[name.to_lowercase().find("dragent")? + "dragent".len()..];
    let tool = after.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    let tool = tool.trim_start_matches("mcp").trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    let plain = tool.contains('_') && tool.chars().all(|c| c.is_ascii_lowercase() || c == '_');
    (after.len() > tool.len() && (plain || matches!(tool, "status" | "capabilities"))).then(|| format!("dragent {}", tool.replace('_', " ")))
}

/// The workspace that `output` says was made. Looks at the disk: background
/// threads only.
pub fn made_in(output: &str) -> Option<Made> {
    // Several commands may have answered: the one that made it says so.
    let mut said = None;
    let mut from = 0;
    while let Some(at) = output[from..].find(['{', '[']) {
        let mut all = serde_json::Deserializer::from_str(&output[from + at..]).into_iter::<serde_json::Value>();
        match all.next() {
            Some(Ok(value)) => {
                said = made_of(&value).or(said);
                from += at + all.byte_offset();
            }
            _ => from += at + 1,
        }
    }
    let mut made = said.or_else(|| {
        let line = output.lines().find(|line| {
            // A line of another command's JSON isn't it.
            !line.trim_start().starts_with('"') && (line.contains(" /") || line.starts_with('/'))
        })?;
        let from = if line.starts_with('/') { 0 } else { line.find(" /")? + 1 };
        // Its name may hold spaces, and more may be said after it.
        let mut path = line[from..].trim_end();
        while !Path::new(path).is_dir() {
            path = &path[..path.rfind([' ', ','])?];
        }
        Some(Made { path: path.into(), ..Made::default() })
    })?;
    if made.name.trim().is_empty() || made.name == "-" {
        made.name = made.path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    }
    Some(made)
}

/// A tool's answer may hold the command's as text, some way down.
fn made_of(said: &serde_json::Value) -> Option<Made> {
    use serde_json::Value;
    match said {
        Value::Object(fields) => {
            let text = |key: &str| fields.get(key).and_then(|value| value.as_str()).map(str::to_string);
            let went_well = fields.get("ok").and_then(Value::as_bool) == Some(true);
            match text("workspace").filter(|_| went_well) {
                Some(path) => Some(Made { path: path.into(), name: text("title").unwrap_or_default(), agent: text("agent") }),
                None => fields.values().find_map(made_of),
            }
        }
        Value::Array(all) => all.iter().find_map(made_of),
        Value::String(text) if text.trim_start().starts_with(['{', '[']) => made_of(&serde_json::from_str(text).ok()?),
        _ => None,
    }
}

impl Suggestion {
    /// It leads a team that is at work.
    pub fn leads(&self) -> bool {
        self.crews.iter().any(|crew| crew.running)
    }

    /// The question of a lead that waits for the person: its team, and which.
    pub fn open_ask(&self) -> Option<(&str, &Ask)> {
        let running = self.crews.iter().filter(|crew| crew.running);
        running.flat_map(|crew| crew.asks.iter().map(|ask| (crew.team.as_str(), ask))).filter(|(_, ask)| ask.open).last()
    }

    /// Takes what is new of its teams, and whether there was anything.
    /// `listed`: every team there is, so one that isn't in it is gone.
    pub fn hear_of_crews<'a>(&mut self, listed: impl Iterator<Item = &'a Crew> + Clone) -> bool {
        let mut news = false;
        for known in &mut self.crews {
            match listed.clone().find(|crew| crew.team == known.team) {
                Some(now) if now != known => (*known, news) = (now.clone(), true),
                None if known.running => (known.running, news) = (false, true),
                _ => {}
            }
        }
        news
    }
}

impl Card<'_> {
    /// Its teams and the workspaces it made, in a frame of their own.
    pub(super) fn beside(&self) -> Option<Box<dyn Element>> {
        let card = self.card;
        let mut rows: Vec<Box<dyn Element>> = Vec::new();
        for crew in &card.crews {
            rows.push(self.team_line(crew));
            for ask in crew.asks.iter().filter(|ask| ask.open && crew.running) {
                rows.push(self.lead_asks(crew, ask));
            }
            // Those that wait for the person never fall off the end.
            let waits = |worker: &&Worker| worker.standing == Standing::NeedsYou;
            let few = if self.on.is_some() { usize::MAX } else { FEW };
            let (mut shown, rest): (Vec<_>, Vec<_>) = crew.workers.iter().partition(waits);
            shown.extend(rest.into_iter().rev().take(few.saturating_sub(shown.len())));
            shown.sort_by_key(|worker| crew.workers.iter().position(|one| one.task == worker.task));
            rows.extend(shown.into_iter().map(|worker| self.worker(worker, crew.running)));
        }
        rows.extend(card.work.made.iter().map(|made| self.workspace(made)));
        if rows.is_empty() {
            return None;
        }
        let theme = self.ctx.theme;
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (at, row) in rows.into_iter().enumerate() {
            let line = Border::top(if at == 0 { 0.0 } else { 1.0 }).with_border_color(theme.outline());
            column = column.with_child(Container::new(row).with_border(line).finish());
        }
        let frame = Container::new(column.finish())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)));
        Some(frame.finish())
    }

    fn words_cut(&self, words: impl Into<String>, size: f32, color: ColorU) -> Text {
        self.text(words, size, color).soft_wrap(false).with_clip(ClipConfig::ellipsis())
    }

    /// One row, all of which opens `to`; `end` keeps its own clicks.
    fn row(&self, key: &str, inside: Flex, open: String, to: WorkspaceAction, end: Vec<Box<dyn Element>>) -> Box<dyn Element> {
        let (theme, ui) = (self.ctx.theme, self.ui());
        let inside = inside.finish();
        let said = Hoverable::new(self.ctx.mouse_state(&self.key(key)), move |state| {
            let ink = if state.is_hovered() { theme.main_text() } else { theme.sub_text() };
            let row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(Expanded::new(1.0, inside).finish())
                .with_child(Text::new(open, ui, text_size(12.5)).with_color(ink).soft_wrap(false).finish())
                .with_child(render_icon(AppIcon::ChevronRight, ink, 11.0));
            Container::new(row.finish())
                .with_padding_left(12.0)
                .with_padding_right(10.0)
                .with_vertical_padding(8.0)
                .with_background_color(if state.is_hovered() { theme.surface_2() } else { theme.scrim(0) })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| event.dispatch_typed_action(to.clone()))
        .finish();
        if end.is_empty() {
            return said;
        }
        let end = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center).with_spacing(6.0).with_children(end);
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Expanded::new(1.0, said).finish())
            .with_child(Container::new(end.finish()).with_padding_left(4.0).with_padding_right(8.0).finish())
            .finish()
    }

    fn line_of(&self) -> Flex {
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
    }

    fn team_line(&self, crew: &Crew) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let far = match &crew.over {
            Some(over) if !crew.running => over.said.clone(),
            _ => far(crew),
        };
        let name = self.text(translate("chat.crew.team", "Team"), 13.0, theme.main_text()).soft_wrap(false);
        let inside = self
            .line_of()
            .with_child(render_icon(AppIcon::Layers, theme.sub_text(), 14.0))
            .with_child(name.with_style(Properties { weight: Weight::Medium, ..Default::default() }).finish())
            .with_child(Shrinkable::new(1.0, self.words_cut(far, 12.5, theme.sub_text()).finish()).finish());
        let board = translate("chat.crew.board", "Board");
        let to = WorkspaceAction::TeamPlace(TeamPlaceAction::Board(crew.team.clone()));
        self.row(&format!("crew:{}", crew.team), inside, board, to, Vec::new())
    }

    fn worker(&self, worker: &Worker, running: bool) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let waits = running && worker.standing == Standing::NeedsYou;
        let doing = match &worker.asks {
            Some(asks) if waits => first_line(asks, 200),
            _ => first_line(&worker.doing, 200),
        };
        let ink = match worker.standing {
            Standing::NeedsYou | Standing::Undecided => theme.ui_yellow(),
            Standing::Failed => theme.ui_red(),
            _ => theme.sub_text(),
        };
        let inside = self
            .line_of()
            .with_child(agent_icon(&worker.agent, &theme, 14.0))
            .with_child(Shrinkable::new(1.0, self.words_cut(worker.title.clone(), 13.0, theme.main_text()).finish()).finish())
            .with_child(Shrinkable::new(1.0, self.words_cut(doing, 12.5, ink).finish()).finish())
            .with_child(sign(worker.standing, &theme));
        let answer = |allow: bool| {
            let act = TeamAct::Allow { team: worker.team.clone(), task: worker.task.clone(), allow };
            let words = match allow {
                true => translate("teams.approval.allow", "Allow"),
                false => translate("teams.approval.deny", "Deny"),
            };
            self.answer(&format!("answer:{}:{}:{allow}", worker.team, worker.task), words, allow, act)
        };
        let answers = if waits { vec![answer(false), answer(true)] } else { Vec::new() };
        let to = TeamPlaceAction::Worker { session: worker.session.clone(), folder: worker.folder.clone() };
        let open = translate("terminal.block.open", "Open");
        self.row(&format!("worker:{}:{}", worker.team, worker.task), inside, open, WorkspaceAction::TeamPlace(to), answers)
    }

    /// What the lead waits for the person to say, with its answers.
    fn lead_asks(&self, crew: &Crew, ask: &Ask) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.0)
            .with_child(self.text(ask.question(), 13.0, theme.ui_yellow()).finish());
        if !ask.choices.is_empty() {
            let answers = ask.choices.iter().enumerate().map(|(at, choice)| {
                let act = TeamAct::Tell { team: crew.team.clone(), ask: ask.id, words: choice.clone() };
                self.answer(&format!("tell:{}:{}:{at}", crew.team, ask.id), first_line(choice, 60), at == 0, act)
            });
            column = column.with_child(Wrap::row().with_spacing(6.0).with_run_spacing(6.0).with_children(answers).finish());
        }
        Container::new(column.finish()).with_horizontal_padding(12.0).with_vertical_padding(9.0).finish()
    }

    fn workspace(&self, made: &Made) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let face = match &made.agent {
            Some(agent) => agent_icon(agent, &theme, 14.0),
            None => render_icon(AppIcon::GitBranch, theme.sub_text(), 14.0),
        };
        let label = self.text(translate("terminal.block.workspace", "Workspace"), 12.5, theme.sub_text()).soft_wrap(false);
        let inside = self
            .line_of()
            .with_child(face)
            .with_child(label.finish())
            .with_child(Shrinkable::new(1.0, self.words_cut(made.name.clone(), 13.0, theme.main_text()).finish()).finish());
        let to = WorkspaceAction::TeamPlace(TeamPlaceAction::Folder(made.path.clone()));
        self.row(&format!("made:{}", made.path.display()), inside, translate("terminal.block.open", "Open"), to, Vec::new())
    }

    fn answer(&self, key: &str, words: String, main: bool, act: TeamAct) -> Box<dyn Element> {
        let (theme, ui) = (self.ctx.theme, self.ui());
        Hoverable::new(self.ctx.mouse_state(&self.key(key)), move |state| {
            let hot = state.is_hovered();
            let (ground, ink) = match main {
                true => (if hot { theme.solid_button_hover() } else { theme.solid_button_background() }, theme.solid_button_text()),
                false => (if hot { theme.surface_3() } else { theme.surface_2() }, theme.main_text()),
            };
            let words = Text::new(words, ui, text_size(12.5)).with_color(ink).soft_wrap(false);
            Container::new(words.with_style(Properties { weight: Weight::Medium, ..Default::default() }).finish())
                .with_background_color(ground)
                .with_corner_radius(CornerRadius::with_all(crate::theme::PILL))
                .with_horizontal_padding(10.0)
                .with_vertical_padding(4.0)
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| event.dispatch_typed_action(TerminalAction::SuggestTeam(act.clone())))
        .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::super::Stage;
    use super::*;

    #[test]
    fn what_begins_a_team_or_a_workspace_is_told_apart() {
        for command in ["dragent team create \"Invites\" --agents claude", "cd /x && dragent tasks start --json", "/Users/a/.dragent/bin/dragent tasks add t"] {
            assert!(leads_team(command), "{command}");
        }
        for command in ["dragent team list --json", "dragent tasks show t1", "echo team create", "npm run team create"] {
            assert!(!leads_team(command), "{command}");
        }
        assert!(makes_workspace("dragent workspaces create --project /r --name \"Fix login\""));
        assert!(!makes_workspace("dragent workspaces list"));
    }

    #[test]
    fn its_own_tools_read_as_commands() {
        for (name, command) in [
            ("mcp__dragent__team_create", "dragent team create"),
            ("dragent/task_start", "dragent task start"),
            ("dragent.workspace_create", "dragent workspace create"),
            ("Dragent: status", "dragent status"),
        ] {
            assert_eq!(as_command(name).as_deref(), Some(command), "{name}");
        }
        for name in ["mcp__github__team_create", "Read dragent/src/team_create.rs", "dragent", "team_create"] {
            assert_eq!(as_command(name), None, "{name}");
        }
        assert!(leads_team("dragent task start") && makes_workspace("dragent workspace create"));
    }

    #[test]
    fn the_workspace_is_read_from_either_answer() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("fix login");
        std::fs::create_dir(&path).unwrap();
        let json = serde_json::to_string_pretty(&serde_json::json!({
            "ok": true, "workspace": path, "title": "Fix login", "agent": "codex",
        }));
        let json = json.unwrap();
        let wrapped = serde_json::json!([{ "type": "text", "text": json }]).to_string();
        assert_eq!(made_in(&wrapped).unwrap().path, path, "as a tool says it");
        let listed = r#"[{"workspace": "/", "title": "shop"}]"#;
        let several = format!("{listed}\n{json}\nexit 0\n{listed}");
        assert_eq!(made_in(&several).unwrap().name, "Fix login", "other commands answered too");
        let made = made_in(&format!("warming up\n{json}\n")).unwrap();
        assert_eq!((made.name.as_str(), &made.path, made.agent.as_deref()), ("Fix login", &path, Some("codex")));
        let said = format!("Created workspace “Fix” on branch a at {}, with Codex working in it (agent 12)", path.display());
        let made = made_in(&said).unwrap();
        assert_eq!((made.name.as_str(), &made.path), ("fix login", &path));
        assert_eq!(made_in("Couldn't: /nowhere/at/all isn't a folder"), None);
    }

    #[test]
    fn a_team_that_is_gone_no_longer_holds_the_card() {
        let mut card = Suggestion::new(None, Stage::Ready);
        let ask = Ask { id: 3, text: "Start it?".into(), choices: Vec::new(), at_ms: 1, open: true };
        let crew = |team: &str, done| Crew {
            team: team.into(),
            running: true,
            done,
            total: 2,
            messages: 0,
            workers: Vec::new(),
            asks: vec![ask.clone()],
            over: None,
        };
        card.crews = vec![crew("a", 0)];
        assert!(card.leads() && card.open_ask().is_some_and(|(team, ask)| team == "a" && ask.id == 3));
        let all = [crew("b", 0), crew("a", 1)];
        assert!(card.hear_of_crews(all.iter()));
        assert!(!card.hear_of_crews(all.iter()), "no news");
        assert_eq!(card.crews[0].done, 1);
        assert!(card.hear_of_crews(all[..1].iter()) && !card.leads() && card.open_ask().is_none());
    }
}
