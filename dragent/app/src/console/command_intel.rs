//! Lightweight command diagnostics and token hints for the input layer.

use std::ops::Range;

use crate::console::cmd_suggest::{is_known_path_command, specs, CommandSpec, FlagSpec};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiagnosticKind {
    UnknownCommand,
    UnknownFlag,
}

#[derive(Clone, Debug)]
pub struct CommandDiagnostic {
    pub byte_range: Range<usize>,
    pub kind: DiagnosticKind,
    pub message: String,
}

/// Shell-like tokenization with byte ranges (no quote handling beyond skipping
/// empty). Read as far as it is asked: the text may be a long paste.
fn tokenize(command: &str) -> impl Iterator<Item = (Range<usize>, &str)> + Clone {
    command.split_whitespace().map(move |token| {
        let start = token.as_ptr() as usize - command.as_ptr() as usize;
        (start..start + token.len(), token)
    })
}

/// Where a command starts once the blanks around it are left out.
fn blanks_before(command: &str) -> usize {
    command.len() - command.trim_start().len()
}

fn find_spec(name: &str) -> Option<&'static CommandSpec> {
    specs().find(|s| s.name == name)
}

fn flag_matches(spec: &FlagSpec, token: &str) -> bool {
    spec.names.iter().any(|n| *n == token)
}

fn find_flag_spec(spec: &CommandSpec, token: &str) -> Option<&'static FlagSpec> {
    spec.flags.iter().find(|f| flag_matches(f, token))
}

fn collect_specs_for_tokens<'a>(
    mut tokens: impl Iterator<Item = &'a str>,
) -> Option<&'static CommandSpec> {
    let mut spec = find_spec(tokens.next()?)?;
    for part in tokens {
        if part.starts_with('-') {
            continue;
        }
        spec = spec.subcommands.iter().find(|s| s.name == part)?;
    }
    Some(spec)
}

/// The shell has something to run by this name.
pub fn is_known(name: &str) -> bool {
    find_spec(name).is_some() || is_known_path_command(name) || looks_like_path(name) || is_common_builtin(name)
}

pub fn diagnostics_for(command: &str) -> Vec<CommandDiagnostic> {
    use dragent_parser::{classify_command, first_command, EmptyRegistry};

    let trimmed = command.trim();
    let mut raw_tokens = tokenize(trimmed);
    let Some((first_range, _)) = raw_tokens.clone().next() else {
        return Vec::new();
    };

    let offset = blanks_before(command);
    let mut out = Vec::new();

    // Use the parser to find the real command name, skipping leading KEY=VALUE env-var
    // assignments. Without this, "FOO=bar git push" underlines "FOO=bar" as unknown.
    let Some(classified) =
        first_command(trimmed).map(|command| classify_command(command, &EmptyRegistry))
    else {
        return out;
    };

    // Pure env-var assignment with no trailing command — nothing to diagnose.
    if classified.name.item.is_empty() {
        return out;
    }

    let env_var_count = classified.env_vars.len();
    let first = classified.name.item.as_str();

    if !is_known(first) {
        // A sentence for the agent is no command misspelt.
        if crate::terminal::suggestion::spoken::read(trimmed, is_known) == crate::terminal::suggestion::spoken::Meant::Agent {
            return out;
        }
        // Underline the actual command token, not any preceding env-var.
        let cmd_range = raw_tokens
            .nth(env_var_count)
            .map_or(first_range, |(range, _)| range);
        out.push(CommandDiagnostic {
            byte_range: (offset + cmd_range.start)..(offset + cmd_range.end),
            kind: DiagnosticKind::UnknownCommand,
            message: crate::i18n::translate_fmt(
                crate::console::ids::DIAG_UNKNOWN_COMMAND,
                "Unknown command '{first}'",
                &[("first", first)],
            ),
        });
        return out;
    }

    // Skip env-var prefix tokens before looking up specs and checking flags.
    let parts = raw_tokens.clone().skip(env_var_count).map(|(_, t)| t);
    let Some(active_spec) = collect_specs_for_tokens(parts) else {
        return out;
    };

    for (range, token) in raw_tokens.skip(env_var_count + 1) {
        if !token.starts_with('-') {
            continue;
        }
        if find_flag_spec(active_spec, token).is_none() {
            let byte_range = (offset + range.start)..(offset + range.end);
            out.push(CommandDiagnostic {
                byte_range,
                kind: DiagnosticKind::UnknownFlag,
                message: crate::i18n::translate_fmt(
                    crate::console::ids::DIAG_UNKNOWN_FLAG,
                    "Unknown flag '{token}' for {name}",
                    &[("token", token), ("name", active_spec.name)],
                ),
            });
        }
    }

    out
}

pub fn token_hint_at(command: &str, cursor_byte: usize) -> Option<String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return None;
    }
    let offset = blanks_before(command);
    let local_cursor = cursor_byte.saturating_sub(offset);

    let tokens: Vec<(Range<usize>, &str)> = tokenize(trimmed).collect();
    for (range, token) in &tokens {
        if local_cursor >= range.start && local_cursor <= range.end {
            let parts: Vec<&str> = tokens.iter().map(|(_, t)| *t).collect();
            // Command path for stable IDs: non-flag tokens only.
            let cmd_path: Vec<&str> = parts
                .iter()
                .copied()
                .filter(|t| !t.starts_with('-'))
                .collect();
            if *token == parts[0] {
                return find_spec(token).map(|s| {
                    crate::console::cmd_suggest::localized_spec_desc(&[*token], s.description)
                });
            }
            if token.starts_with('-') {
                if let Some(spec) = collect_specs_for_tokens(parts.iter().copied()) {
                    if let Some(flag) = find_flag_spec(spec, token) {
                        let first = flag.names.first().copied().unwrap_or(*token);
                        return Some(crate::console::cmd_suggest::localized_flag_desc(
                            &cmd_path,
                            first,
                            flag.description,
                        ));
                    }
                }
            }
            if let Some(spec) = collect_specs_for_tokens(parts.iter().copied()) {
                if let Some(sub) = spec.subcommands.iter().find(|s| s.name == *token) {
                    let mut sub_path = cmd_path.clone();
                    // `cmd_path` already ends with this subcommand when the
                    // cursor is on it; avoid doubling (`git status status`).
                    if sub_path.last() != Some(token) {
                        sub_path.push(token);
                    }
                    return Some(crate::console::cmd_suggest::localized_spec_desc(
                        &sub_path,
                        sub.description,
                    ));
                }
            }
        }
    }
    None
}

fn looks_like_path(token: &str) -> bool {
    token.starts_with("./")
        || token.starts_with("../")
        || token.starts_with("/")
        || token.starts_with("~/")
        || token.contains("/")
}

fn is_common_builtin(token: &str) -> bool {
    matches!(
        token,
        "cd" | "echo"
            | "exit"
            | "export"
            | "source"
            | "."
            | "unset"
            | "alias"
            | "unalias"
            | "type"
            | "which"
            | "jobs"
            | "fg"
            | "bg"
            | "kill"
            | "sudo"
            | "time"
            | "env"
            | "printenv"
    )
}

/// Map a diagnostic byte range to character columns on a single-line visual slice.
pub fn diagnostic_cols_on_line(
    line_byte_offset: usize,
    line_text: &str,
    diags: &[CommandDiagnostic],
) -> Vec<(usize, usize)> {
    let line_end = line_byte_offset + line_text.len();
    let mut cols = Vec::new();
    for d in diags {
        if d.byte_range.end <= line_byte_offset || d.byte_range.start >= line_end {
            continue;
        }
        let local_start = d.byte_range.start.saturating_sub(line_byte_offset);
        let local_end = d
            .byte_range
            .end
            .saturating_sub(line_byte_offset)
            .min(line_text.len());
        let start_col = line_text[..local_start.min(line_text.len())]
            .chars()
            .count();
        let end_col = line_text[..local_end.min(line_text.len())].chars().count();
        if start_col < end_col {
            cols.push((start_col, end_col));
        }
    }
    cols
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_unknown_git_flag() {
        let diags = diagnostics_for("git status --not-a-flag");
        assert!(diags
            .iter()
            .any(|d| matches!(d.kind, DiagnosticKind::UnknownFlag)));
    }

    #[test]
    fn hints_on_command_name() {
        let hint = token_hint_at("git status", 1);
        assert!(hint.is_some());
    }
}
