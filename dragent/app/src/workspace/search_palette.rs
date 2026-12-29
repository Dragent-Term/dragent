//! The search window (header magnifier, ⌘K): what it finds and in which
//! order. Everything here is plain data in, ranked rows out, so the ranking
//! is tested without a window; `search_palette_view.rs` gathers the data,
//! draws the rows and runs the chosen one.
//!
//! Sources, in the order their sections show:
//! - **Workspaces** (the sidebar's rows) and earlier agent conversations
//!   ("past sessions") in their folders: the three most recent while the
//!   query is empty, else the best eight.
//! - **Actions**: "Quick actions" plus a trailing "Settings" group while
//!   idle; one ranked "Actions" group while typing.
//! - **Settings pages** (typing only, best twelve).
//! - **Projects** (typing only, best six).
//! - **Appearance**: theme modes when a word asks for them, and themes of
//!   the current kind (dark or light) whose name matches.
//! - A query that looks like a path browses folders instead (add project).

use std::path::{Path, PathBuf};

/// Rows shown at most per source.
pub(crate) const WORKSPACE_LIMIT: usize = 8;
pub(crate) const WORKSPACE_IDLE_LIMIT: usize = 3;
pub(crate) const PROJECT_LIMIT: usize = 6;
pub(crate) const SETTINGS_LIMIT: usize = 12;
/// Past sessions are only searched once this many characters are typed.
pub(crate) const PAST_SESSION_MIN_QUERY: usize = 2;

/// Trimmed, single-spaced, lower case.
pub(crate) fn normalize(query: &str) -> String {
    query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The distinct words of a normalized query.
pub(crate) fn tokens(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in query.split_whitespace() {
        if !out.iter().any(|seen| seen == word) {
            out.push(word.to_string());
        }
    }
    out
}

/// How `field` meets the query: exact, starts with it, or contains it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fit {
    Exact,
    Starts,
    Contains,
}

fn fit(field: &str, query: &str) -> Option<Fit> {
    if query.is_empty() || field.is_empty() {
        return None;
    }
    let field = field.to_lowercase();
    if field == query {
        Some(Fit::Exact)
    } else if field.starts_with(query) {
        Some(Fit::Starts)
    } else if field.contains(query) {
        Some(Fit::Contains)
    } else {
        None
    }
}

fn all_tokens_in(field: &str, tokens: &[String]) -> bool {
    let field = field.to_lowercase();
    !tokens.is_empty() && tokens.iter().all(|token| field.contains(token.as_str()))
}

// ── Workspaces and past sessions ────────────────────────────────────────────

/// One sidebar workspace, as searched.
#[derive(Clone, Debug, Default)]
pub(crate) struct WorkspaceItem {
    pub id: usize,
    pub title: String,
    pub project: String,
    /// Its tabs' names (terminals, agents, browsers…): searched like a
    /// chat's messages.
    pub tabs: Vec<String>,
    /// When the person was last on it (ms); 0 = not this session.
    pub visited_ms: u64,
}

/// An earlier agent conversation in a workspace's or project's folder.
#[derive(Clone, Debug, Default)]
pub(crate) struct PastItem {
    pub title: String,
    pub project: String,
    pub updated_ms: u64,
}

/// What made a workspace match, shown as its second line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MatchNote {
    /// The tab whose name matched, and how many tabs did.
    Tab {
        name: String,
        hits: usize,
    },
    Project,
}

impl MatchNote {
    pub fn label(&self) -> String {
        match self {
            Self::Tab { hits, .. } if *hits > 1 => crate::i18n::translate_fmt("workspace.search_palette.tab-hits-count", "{hits} tab hits", &[("hits", &hits.to_string())]),
            Self::Tab { .. } => crate::i18n::translate("workspace.search_palette.tab-match", "Tab match"),
            Self::Project => crate::i18n::translate("workspace.search_palette.project-match", "Project match"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThreadRef {
    Workspace(usize),
    /// Index into the past sessions given.
    Past(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThreadHit {
    pub target: ThreadRef,
    pub score: u32,
    pub note: Option<MatchNote>,
}

fn score_workspace(
    item: &WorkspaceItem,
    query: &str,
    tokens: &[String],
) -> Option<(u32, Option<MatchNote>)> {
    let mut best: (u32, Option<MatchNote>) = (0, None);
    let mut take = |score: u32, note: Option<MatchNote>| {
        if score > best.0 {
            best = (score, note);
        }
    };
    if let Some(f) = fit(&item.title, query) {
        take(
            match f {
                Fit::Exact => 170,
                Fit::Starts => 145,
                Fit::Contains => 125,
            },
            None,
        );
    }
    // The best-matching tab, like a chat's best message.
    let mut tab_best: Option<(u32, &str)> = None;
    let mut tab_hits = 0;
    for tab in &item.tabs {
        let score = match fit(tab, query) {
            Some(Fit::Exact) => 165,
            Some(Fit::Starts) => 155,
            Some(Fit::Contains) => 145,
            None if all_tokens_in(tab, tokens) => 132,
            None => continue,
        };
        tab_hits += 1;
        if tab_best.map_or(true, |(s, _)| score > s) {
            tab_best = Some((score, tab));
        }
    }
    if let Some((score, name)) = tab_best {
        take(
            score,
            Some(MatchNote::Tab {
                name: name.to_string(),
                hits: tab_hits,
            }),
        );
    }
    match fit(&item.project, query) {
        Some(Fit::Exact | Fit::Starts) => take(80, Some(MatchNote::Project)),
        Some(Fit::Contains) => take(65, Some(MatchNote::Project)),
        None => {}
    }
    (best.0 > 0).then_some(best)
}

fn score_past(item: &PastItem, query: &str, tokens: &[String]) -> Option<u32> {
    match fit(&item.title, query) {
        Some(Fit::Exact) => Some(165),
        Some(Fit::Starts) => Some(155),
        Some(Fit::Contains) => Some(145),
        None => all_tokens_in(&item.title, tokens).then_some(132),
    }
}

/// Workspaces (and, while typing, past sessions) in the order shown:
/// idle = the three most recently visited; typing = score, then recency,
/// then the shorter title, then the original order; eight at most.
pub(crate) fn match_threads(
    workspaces: &[WorkspaceItem],
    past: &[PastItem],
    query: &str,
) -> Vec<ThreadHit> {
    let query = normalize(query);
    if query.is_empty() {
        let mut order: Vec<usize> = (0..workspaces.len()).collect();
        order.sort_by(|a, b| {
            workspaces[*b]
                .visited_ms
                .cmp(&workspaces[*a].visited_ms)
                .then(a.cmp(b))
        });
        return order
            .into_iter()
            .take(WORKSPACE_IDLE_LIMIT)
            .map(|i| ThreadHit {
                target: ThreadRef::Workspace(workspaces[i].id),
                score: 0,
                note: None,
            })
            .collect();
    }
    let tokens = tokens(&query);
    // (hit, recency, title length, original position)
    let mut hits: Vec<(ThreadHit, u64, usize, usize)> = Vec::new();
    for (i, item) in workspaces.iter().enumerate() {
        if let Some((score, note)) = score_workspace(item, &query, &tokens) {
            hits.push((
                ThreadHit {
                    target: ThreadRef::Workspace(item.id),
                    score,
                    note,
                },
                item.visited_ms,
                item.title.chars().count(),
                i,
            ));
        }
    }
    if query.chars().count() >= PAST_SESSION_MIN_QUERY {
        for (i, item) in past.iter().enumerate() {
            if let Some(score) = score_past(item, &query, &tokens) {
                hits.push((
                    ThreadHit {
                        target: ThreadRef::Past(i),
                        score,
                        note: None,
                    },
                    item.updated_ms,
                    item.title.chars().count(),
                    workspaces.len() + i,
                ));
            }
        }
    }
    hits.sort_by(|a, b| {
        b.0.score
            .cmp(&a.0.score)
            .then(b.1.cmp(&a.1))
            .then(a.2.cmp(&b.2))
            .then(a.3.cmp(&b.3))
    });
    hits.into_iter()
        .take(WORKSPACE_LIMIT)
        .map(|h| h.0)
        .collect()
}

// ── Projects ───────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub(crate) struct ProjectItem {
    pub root: PathBuf,
    pub name: String,
    /// The folder shown under it (`~/…`).
    pub path_label: String,
    pub visited_ms: u64,
}

fn score_project(item: &ProjectItem, query: &str) -> u32 {
    let folder = item
        .root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = match fit(&item.name, query) {
        Some(Fit::Exact) => 150,
        Some(Fit::Starts) => 130,
        Some(Fit::Contains) => 105,
        None => 0,
    };
    let folder = match fit(&folder, query) {
        Some(Fit::Exact) => 145,
        Some(Fit::Starts) => 120,
        Some(Fit::Contains) => 95,
        None => 0,
    };
    let path = if fit(&item.path_label, query).is_some()
        || fit(&item.root.to_string_lossy(), query).is_some()
    {
        70
    } else {
        0
    };
    name.max(folder).max(path)
}

/// Matching projects (none while idle): score, recency, name; six at most.
pub(crate) fn match_projects(projects: &[ProjectItem], query: &str) -> Vec<usize> {
    let query = normalize(query);
    if query.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(usize, u32)> = projects
        .iter()
        .enumerate()
        .map(|(i, p)| (i, score_project(p, &query)))
        .filter(|(_, score)| *score > 0)
        .collect();
    hits.sort_by(|(a, sa), (b, sb)| {
        sb.cmp(sa)
            .then(projects[*b].visited_ms.cmp(&projects[*a].visited_ms))
            .then(
                projects[*a]
                    .name
                    .to_lowercase()
                    .cmp(&projects[*b].name.to_lowercase()),
            )
    });
    hits.into_iter()
        .take(PROJECT_LIMIT)
        .map(|(i, _)| i)
        .collect()
}

// ── Actions ────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub(crate) struct ActionItem {
    pub label: String,
    pub keywords: Vec<String>,
    pub description: String,
    /// Hidden until something is typed (one entry per organisation…).
    pub requires_query: bool,
}

fn score_action(item: &ActionItem, query: &str, tokens: &[String]) -> u32 {
    let label = item.label.to_lowercase();
    if label == query {
        return 140;
    }
    if label.starts_with(query) {
        return 120;
    }
    if item.keywords.iter().any(|k| k.to_lowercase() == query) {
        return 110;
    }
    if label.contains(query) {
        return 100;
    }
    if item
        .keywords
        .iter()
        .any(|k| k.to_lowercase().contains(query))
    {
        return 90;
    }
    if !item.description.is_empty() && item.description.to_lowercase().contains(query) {
        return 70;
    }
    let fields: Vec<String> = std::iter::once(label)
        .chain(item.keywords.iter().map(|k| k.to_lowercase()))
        .chain(std::iter::once(item.description.to_lowercase()))
        .collect();
    if tokens.len() > 1
        && tokens
            .iter()
            .all(|t| fields.iter().any(|f| f.contains(t.as_str())))
    {
        return 60;
    }
    0
}

/// Indices of the actions shown: idle = every one that doesn't need a
/// query, in list order; typing = the matches by score, ties in list order.
/// Never cut short.
pub(crate) fn match_actions(actions: &[ActionItem], query: &str) -> Vec<usize> {
    let query = normalize(query);
    if query.is_empty() {
        return (0..actions.len())
            .filter(|i| !actions[*i].requires_query)
            .collect();
    }
    let tokens = tokens(&query);
    let mut hits: Vec<(usize, u32)> = actions
        .iter()
        .enumerate()
        .map(|(i, a)| (i, score_action(a, &query, &tokens)))
        .filter(|(_, s)| *s > 0)
        .collect();
    hits.sort_by(|(a, sa), (b, sb)| sb.cmp(sa).then(a.cmp(b)));
    hits.into_iter().map(|(i, _)| i).collect()
}

// ── Settings pages ─────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub(crate) struct SettingsItem {
    pub title: String,
    pub keywords: String,
    /// The group it sits under in Settings ("Agent", "System"…).
    pub group: String,
}

/// Letters of `needle` appear in `hay` in order (a loose fuzzy match).
fn subsequence(hay: &str, needle: &str) -> bool {
    let mut chars = hay.chars();
    needle.chars().all(|n| chars.any(|h| h == n))
}

fn score_settings(item: &SettingsItem, query: &str, tokens: &[String]) -> u32 {
    let title = item.title.to_lowercase();
    let keywords = item.keywords.to_lowercase();
    let group = item.group.to_lowercase();
    let whole = match fit(&title, query) {
        Some(Fit::Exact) => 1000,
        Some(Fit::Starts) => 900,
        Some(Fit::Contains) => 800,
        None => 0,
    };
    if whole > 0 {
        return whole;
    }
    // Every word must land somewhere; the title weighs most, then the
    // keywords, then the group.
    let mut total = 0;
    for token in tokens {
        let t = token.as_str();
        let score = if title
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w.starts_with(t))
        {
            600
        } else if title.contains(t) {
            500
        } else if keywords.split_whitespace().any(|w| w.starts_with(t)) {
            400
        } else if keywords.contains(t) {
            300
        } else if group.contains(t) {
            200
        } else if t.chars().count() >= 3 && subsequence(&title, t) {
            100
        } else {
            return 0;
        };
        total += score;
    }
    total / tokens.len().max(1) as u32
}

/// Matching settings pages (none while idle), best first; twelve at most.
pub(crate) fn match_settings(items: &[SettingsItem], query: &str) -> Vec<usize> {
    let query = normalize(query);
    if query.is_empty() {
        return Vec::new();
    }
    let tokens = tokens(&query);
    let mut hits: Vec<(usize, u32)> = items
        .iter()
        .enumerate()
        .map(|(i, s)| (i, score_settings(s, &query, &tokens)))
        .filter(|(_, s)| *s > 0)
        .collect();
    hits.sort_by(|(a, sa), (b, sb)| sb.cmp(sa).then(a.cmp(b)));
    hits.into_iter()
        .take(SETTINGS_LIMIT)
        .map(|(i, _)| i)
        .collect()
}

// ── Appearance ─────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThemeMode {
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => crate::i18n::intern_label(crate::i18n::translate("workspace.search_palette.switch-to-system-theme", "Switch to system theme")),
            Self::Light => crate::i18n::intern_label(crate::i18n::translate("workspace.search_palette.switch-to-light-theme", "Switch to light theme")),
            Self::Dark => crate::i18n::intern_label(crate::i18n::translate("workspace.search_palette.switch-to-dark-theme", "Switch to dark theme")),
        }
    }
}

/// Theme modes offered for the query: only when a word asks for them.
/// `dark_now` is the kind of theme showing.
pub(crate) fn match_theme_modes(query: &str, dark_now: bool) -> Vec<ThemeMode> {
    let query = normalize(query);
    let mut out: Vec<ThemeMode> = Vec::new();
    let mut add = |mode: ThemeMode, out: &mut Vec<ThemeMode>| {
        if !out.contains(&mode) {
            out.push(mode);
        }
    };
    for token in tokens(&query) {
        match token.as_str() {
            "system" | "auto" | "automatic" | "os" => add(ThemeMode::System, &mut out),
            "light" => {
                add(ThemeMode::Light, &mut out);
                add(ThemeMode::System, &mut out);
            }
            "dark" => {
                add(ThemeMode::Dark, &mut out);
                add(ThemeMode::System, &mut out);
            }
            t if t.chars().count() >= 2
                && ("theme".starts_with(t) || "appearance".starts_with(t)) =>
            {
                add(
                    if dark_now {
                        ThemeMode::Light
                    } else {
                        ThemeMode::Dark
                    },
                    &mut out,
                );
                add(ThemeMode::System, &mut out);
            }
            _ => {}
        }
    }
    // System last, after the specific modes.
    out.sort_by_key(|m| *m == ThemeMode::System);
    out
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ThemeItem {
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub active: bool,
}

fn score_theme(item: &ThemeItem, query: &str) -> u32 {
    match fit(&item.name, query) {
        Some(Fit::Exact) => return 145,
        _ if item.id.to_lowercase() == query => return 135,
        Some(Fit::Starts) => return 125,
        Some(Fit::Contains) => return 110,
        None => {}
    }
    if item.id.to_lowercase().contains(query) {
        return 95;
    }
    let kind = if item.dark {
        "dark color theme"
    } else {
        "light color theme"
    };
    if kind.contains(query) {
        75
    } else {
        0
    }
}

/// Themes of the showing kind whose name matches: score, the active one
/// first, then list order.
pub(crate) fn match_themes(themes: &[ThemeItem], query: &str, dark_now: bool) -> Vec<usize> {
    let query = normalize(query);
    if query.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(usize, u32)> = themes
        .iter()
        .enumerate()
        .filter(|(_, t)| t.dark == dark_now)
        .map(|(i, t)| (i, score_theme(t, &query)))
        .filter(|(_, s)| *s > 0)
        .collect();
    hits.sort_by(|(a, sa), (b, sb)| {
        sb.cmp(sa)
            .then(themes[*b].active.cmp(&themes[*a].active))
            .then(a.cmp(b))
    });
    hits.into_iter().map(|(i, _)| i).collect()
}

// ── Folder browsing ────────────────────────────────────────────────────────

/// The query is a path (add a project by typing it).
pub(crate) fn is_path_query(query: &str) -> bool {
    let q = query.trim_start();
    q.starts_with('/')
        || q.starts_with('~')
        || q.starts_with("./")
        || q.starts_with("../")
        || (cfg!(windows) && q.len() >= 2 && q.as_bytes()[1] == b':')
}

/// Expand a leading `~` to the home folder.
pub(crate) fn expand_home(path: &str, home: &Path) -> PathBuf {
    if path == "~" {
        home.to_path_buf()
    } else if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(path)
    }
}

/// The folder being listed and the partial name typed after its last `/`.
pub(crate) fn split_browse(query: &str) -> (String, String) {
    let q = query.trim();
    match q.rfind('/') {
        Some(i) => (q[..=i].to_string(), q[i + 1..].to_string()),
        None => (format!("{q}/"), String::new()),
    }
}

/// Sub-folders of the listed folder that start with the typed leaf (any
/// case); hidden ones only when the leaf starts with a dot. Sorted by name.
pub(crate) fn filter_folders(names: &[String], leaf: &str) -> Vec<String> {
    let leaf_lower = leaf.to_lowercase();
    let mut out: Vec<String> = names
        .iter()
        .filter(|n| leaf.starts_with('.') || !n.starts_with('.'))
        .filter(|n| n.to_lowercase().starts_with(&leaf_lower))
        .cloned()
        .collect();
    out.sort_by_key(|n| n.to_lowercase());
    out
}

/// The parent of a browsed folder path (`~/a/b/` → `~/a/`); `None` at the top.
pub(crate) fn parent_browse_path(dir: &str) -> Option<String> {
    let trimmed = dir.trim_end_matches('/');
    let i = trimmed.rfind('/')?;
    Some(trimmed[..=i].to_string())
}

// ── Highlighting ───────────────────────────────────────────────────────────

/// Char indices of `text` covered by a query word (case-insensitive),
/// longest words first so a short word never splits a longer one.
pub(crate) fn mark_indices(text: &str, query: &str) -> Vec<usize> {
    let query = normalize(query);
    let mut words = tokens(&query);
    words.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    let lower: Vec<char> = text.chars().flat_map(|c| c.to_lowercase().next()).collect();
    if lower.len() != text.chars().count() {
        return Vec::new();
    }
    let mut marked = vec![false; lower.len()];
    for word in words {
        let w: Vec<char> = word.chars().collect();
        if w.is_empty() || w.len() > lower.len() {
            continue;
        }
        let mut i = 0;
        while i + w.len() <= lower.len() {
            if lower[i..i + w.len()] == w[..] && !marked[i..i + w.len()].iter().any(|m| *m) {
                marked[i..i + w.len()].iter_mut().for_each(|m| *m = true);
                i += w.len();
            } else {
                i += 1;
            }
        }
    }
    marked
        .iter()
        .enumerate()
        .filter(|(_, m)| **m)
        .map(|(i, _)| i)
        .collect()
}

/// Wrap-around highlight step over `count` rows.
pub(crate) fn step_highlight(current: Option<usize>, count: usize, down: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(match (current, down) {
        (None, true) => 0,
        (None, false) => count - 1,
        (Some(i), true) => (i + 1) % count,
        (Some(i), false) => (i + count - 1) % count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(id: usize, title: &str, project: &str, tabs: &[&str], visited: u64) -> WorkspaceItem {
        WorkspaceItem {
            id,
            title: title.into(),
            project: project.into(),
            tabs: tabs.iter().map(|t| t.to_string()).collect(),
            visited_ms: visited,
        }
    }

    #[test]
    fn normalizes_whitespace_and_case() {
        assert_eq!(normalize("  Fix   The\tLogin "), "fix the login");
        assert_eq!(tokens("a b a"), vec!["a", "b"]);
    }

    #[test]
    fn idle_shows_three_most_recent_workspaces() {
        let items = vec![
            ws(1, "a", "p", &[], 10),
            ws(2, "b", "p", &[], 0),
            ws(3, "c", "p", &[], 30),
            ws(4, "d", "p", &[], 20),
        ];
        let hits = match_threads(&items, &[], "  ");
        let ids: Vec<_> = hits.iter().map(|h| h.target).collect();
        assert_eq!(
            ids,
            vec![
                ThreadRef::Workspace(3),
                ThreadRef::Workspace(4),
                ThreadRef::Workspace(1)
            ]
        );
    }

    #[test]
    fn title_beats_tab_beats_project() {
        let items = vec![
            ws(1, "other", "login-service", &[], 0),
            ws(2, "misc", "p", &["Login flow"], 0),
            ws(3, "login", "p", &[], 0),
            ws(4, "login page", "p", &[], 0),
        ];
        let hits = match_threads(&items, &[], "login");
        let scores: Vec<_> = hits.iter().map(|h| (h.target, h.score)).collect();
        assert_eq!(
            scores,
            vec![
                (ThreadRef::Workspace(3), 170),
                (ThreadRef::Workspace(2), 155),
                (ThreadRef::Workspace(4), 145),
                (ThreadRef::Workspace(1), 80),
            ]
        );
        assert_eq!(
            hits[1].note,
            Some(MatchNote::Tab {
                name: "Login flow".into(),
                hits: 1
            })
        );
        assert_eq!(hits[3].note, Some(MatchNote::Project));
    }

    #[test]
    fn ties_break_by_recency_then_shorter_title() {
        let items = vec![
            ws(1, "api server long", "p", &[], 5),
            ws(2, "api server", "p", &[], 5),
            ws(3, "api zzz", "p", &[], 9),
        ];
        let ids: Vec<_> = match_threads(&items, &[], "api")
            .iter()
            .map(|h| h.target)
            .collect();
        assert_eq!(
            ids,
            vec![
                ThreadRef::Workspace(3),
                ThreadRef::Workspace(2),
                ThreadRef::Workspace(1)
            ]
        );
    }

    #[test]
    fn tab_words_in_any_order_score_lowest_message_score() {
        let items = vec![ws(1, "x", "p", &["Claude: fix flaky login test"], 0)];
        let hits = match_threads(&items, &[], "login flaky");
        assert_eq!(hits[0].score, 132);
    }

    #[test]
    fn workspaces_and_past_sessions_cap_at_eight() {
        let items: Vec<_> = (0..6)
            .map(|i| ws(i, &format!("deploy {i}"), "p", &[], 0))
            .collect();
        let past: Vec<_> = (0..6)
            .map(|i| PastItem {
                title: format!("deploy fix {i}"),
                project: "p".into(),
                updated_ms: i,
            })
            .collect();
        let hits = match_threads(&items, &past, "deploy");
        assert_eq!(hits.len(), WORKSPACE_LIMIT);
        assert!(hits.iter().any(|h| matches!(h.target, ThreadRef::Past(_))));
    }

    #[test]
    fn past_sessions_need_two_characters() {
        let past = vec![PastItem {
            title: "x marks".into(),
            ..Default::default()
        }];
        assert!(match_threads(&[], &past, "x").is_empty());
        assert_eq!(match_threads(&[], &past, "x m").len(), 1);
    }

    #[test]
    fn projects_hidden_idle_and_ranked_by_name_then_path() {
        let projects = vec![
            ProjectItem {
                root: "/src/web".into(),
                name: "Web".into(),
                path_label: "/src/web".into(),
                visited_ms: 0,
            },
            ProjectItem {
                root: "/src/dragent".into(),
                name: "Dragent".into(),
                path_label: "/src/dragent".into(),
                visited_ms: 0,
            },
            ProjectItem {
                root: "/work/api".into(),
                name: "Api".into(),
                path_label: "/work/api".into(),
                visited_ms: 0,
            },
        ];
        assert!(match_projects(&projects, "").is_empty());
        assert_eq!(match_projects(&projects, "dragent"), vec![1]);
        // "src" is only in two paths.
        assert_eq!(match_projects(&projects, "src"), vec![1, 0]);
        assert_eq!(match_projects(&projects, "we"), vec![0]);
    }

    #[test]
    fn project_limit_is_six() {
        let projects: Vec<_> = (0..9)
            .map(|i| ProjectItem {
                root: format!("/p{i}").into(),
                name: format!("app {i}"),
                ..Default::default()
            })
            .collect();
        assert_eq!(match_projects(&projects, "app").len(), PROJECT_LIMIT);
    }

    #[test]
    fn actions_idle_skip_query_only_and_rank_when_typing() {
        let actions = vec![
            ActionItem {
                label: "New workspace".into(),
                keywords: vec!["create".into()],
                ..Default::default()
            },
            ActionItem {
                label: "Settings".into(),
                keywords: vec!["preferences".into()],
                ..Default::default()
            },
            ActionItem {
                label: "Switch to Acme".into(),
                requires_query: true,
                ..Default::default()
            },
            ActionItem {
                label: "Open settings page".into(),
                ..Default::default()
            },
        ];
        assert_eq!(match_actions(&actions, ""), vec![0, 1, 3]);
        assert_eq!(match_actions(&actions, "settings"), vec![1, 3]);
        assert_eq!(match_actions(&actions, "acme"), vec![2]);
        assert_eq!(match_actions(&actions, "create"), vec![0]);
        // Words spread over label and keywords.
        assert_eq!(match_actions(&actions, "new create"), vec![0]);
    }

    #[test]
    fn settings_need_a_query_and_rank_title_over_keywords() {
        let items = vec![
            SettingsItem {
                title: "Appearance".into(),
                keywords: "theme font".into(),
                group: String::new(),
            },
            SettingsItem {
                title: "Themes".into(),
                keywords: String::new(),
                group: String::new(),
            },
            SettingsItem {
                title: "Usage".into(),
                keywords: "tokens cost".into(),
                group: "Agent".into(),
            },
        ];
        assert!(match_settings(&items, "").is_empty());
        assert_eq!(match_settings(&items, "theme"), vec![1, 0]);
        assert_eq!(match_settings(&items, "agent"), vec![2]);
        assert_eq!(match_settings(&items, "apprnce"), vec![0]);
        assert!(match_settings(&items, "zzz").is_empty());
    }

    #[test]
    fn theme_modes_only_on_keywords() {
        assert!(match_theme_modes("deploy", true).is_empty());
        assert_eq!(match_theme_modes("os", true), vec![ThemeMode::System]);
        assert_eq!(
            match_theme_modes("light", true),
            vec![ThemeMode::Light, ThemeMode::System]
        );
        assert_eq!(
            match_theme_modes("dark", false),
            vec![ThemeMode::Dark, ThemeMode::System]
        );
        // "th" → the other kind than the one showing.
        assert_eq!(
            match_theme_modes("th", true),
            vec![ThemeMode::Light, ThemeMode::System]
        );
        assert_eq!(
            match_theme_modes("appear", false),
            vec![ThemeMode::Dark, ThemeMode::System]
        );
        assert!(match_theme_modes("t", true).is_empty());
    }

    #[test]
    fn themes_only_of_the_showing_kind() {
        let themes = vec![
            ThemeItem {
                id: "nord".into(),
                name: "Nord".into(),
                dark: true,
                active: false,
            },
            ThemeItem {
                id: "nord-light".into(),
                name: "Nord Light".into(),
                dark: false,
                active: false,
            },
            ThemeItem {
                id: "north".into(),
                name: "Northern".into(),
                dark: true,
                active: true,
            },
        ];
        assert_eq!(match_themes(&themes, "nor", true), vec![2, 0]);
        assert_eq!(match_themes(&themes, "nord", true), vec![0]);
        assert_eq!(match_themes(&themes, "nord", false), vec![1]);
        assert!(match_themes(&themes, "", true).is_empty());
    }

    #[test]
    fn path_queries_browse_folders() {
        assert!(is_path_query("~/src"));
        assert!(is_path_query("/Users"));
        assert!(is_path_query("./x"));
        assert!(!is_path_query("src"));
        assert_eq!(split_browse("~/src/dra"), ("~/src/".into(), "dra".into()));
        assert_eq!(split_browse("~"), ("~/".into(), String::new()));
        assert_eq!(expand_home("~/a", Path::new("/h")), PathBuf::from("/h/a"));
        let names: Vec<String> = ["Dragent", ".git", "docs", "drafts"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(filter_folders(&names, "dr"), vec!["drafts", "Dragent"]);
        assert_eq!(
            filter_folders(&names, ""),
            vec!["docs", "drafts", "Dragent"]
        );
        assert_eq!(filter_folders(&names, ".g"), vec![".git"]);
        assert_eq!(parent_browse_path("~/a/b/"), Some("~/a/".into()));
        assert_eq!(parent_browse_path("/a/"), Some("/".into()));
        assert_eq!(parent_browse_path("/"), None);
    }

    #[test]
    fn marks_cover_words_longest_first() {
        assert_eq!(mark_indices("Login page", "log"), vec![0, 1, 2]);
        assert_eq!(mark_indices("abcabc", "abc b"), vec![0, 1, 2, 3, 4, 5]);
        assert!(mark_indices("abc", "").is_empty());
    }

    #[test]
    fn highlight_wraps() {
        assert_eq!(step_highlight(None, 3, true), Some(0));
        assert_eq!(step_highlight(Some(2), 3, true), Some(0));
        assert_eq!(step_highlight(Some(0), 3, false), Some(2));
        assert_eq!(step_highlight(None, 0, true), None);
    }
}
