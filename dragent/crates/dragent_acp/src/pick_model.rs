//! Choosing a model by the name the person picked.
//!
//! Some agents list their models for a terminal under one long name, such as
//! `sonnet-9-high-fast`, but over the protocol take the model, its effort and
//! its speed one by one. The long name is read here into those parts.

use crate::{ChatDriver, Choice, RpcError, SessionOptions, SetVia};

/// A long name, taken apart.
#[derive(Debug, PartialEq, Eq)]
struct Parts {
    /// The id the agent knows the model by.
    model: String,
    effort: Option<String>,
    fast: bool,
    thinking: bool,
}

/// `claude-4.6-sonnet` is also written `claude-sonnet-4-6`.
fn turned(name: &str) -> Option<String> {
    let (version, family) = name.strip_prefix("claude-")?.split_once('-')?;
    let version_first = version.starts_with(|c: char| c.is_ascii_digit());
    let one_word = !family.is_empty() && family.chars().all(|c| c.is_ascii_alphabetic());
    (version_first && one_word).then(|| format!("claude-{family}-{}", version.replace('.', "-")))
}

fn known(name: &str, choices: &[Choice]) -> Option<String> {
    let turned = turned(name);
    choices
        .iter()
        // An id may carry its settings: `sonnet-9[effort=high]`.
        .find(|choice| {
            let id = choice.id.split('[').next().unwrap_or_default();
            id == name || turned.as_deref() == Some(id)
        })
        .map(|choice| choice.id.clone())
}

/// `None` when `name` is no model of `choices`, however it is read.
fn parts(name: &str, choices: &[Choice]) -> Option<Parts> {
    let name = if name == "auto" { "default" } else { name };
    let mut rest = name.strip_prefix("cursor-").unwrap_or(name);
    let mut parts = Parts { model: String::new(), effort: None, fast: false, thinking: false };
    loop {
        if let Some(model) = known(rest, choices) {
            parts.model = model;
            return Some(parts);
        }
        let (before, word) = rest.rsplit_once('-')?;
        rest = before;
        match word {
            "fast" => parts.fast = true,
            "thinking" => parts.thinking = true,
            "high" if before.ends_with("-extra") => {
                parts.effort = Some("xhigh".into());
                rest = before.trim_end_matches("-extra");
            }
            "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" => parts.effort = Some(word.into()),
            _ => return None,
        }
    }
}

fn same_effort(a: &str, b: &str) -> bool {
    let plain = |level: &str| if level == "extra-high" { "xhigh".to_string() } else { level.to_string() };
    plain(a) == plain(b)
}

/// Bring the session to the model `want`, with the effort and speed its name
/// says. Asks for nothing that is set already.
pub fn pick_model(driver: &dyn ChatDriver, session: &str, options: &mut SessionOptions, want: &str) -> Result<(), RpcError> {
    let Some(picker) = &options.model else { return Ok(()) };
    if picker.current == want {
        return Ok(());
    }
    let via = picker.via.clone();
    let listed = picker.choices.iter().any(|choice| choice.id == want);
    let Some(parts) = (!listed).then(|| parts(want, &picker.choices)).flatten() else {
        return put(driver, session, options, via, want);
    };
    if picker.current != parts.model {
        put(driver, session, options, via, &parts.model)?;
    }
    if let (Some(effort), Some(picker)) = (&parts.effort, &options.effort) {
        let level = picker.choices.iter().find(|choice| same_effort(&choice.id, effort)).map(|choice| choice.id.clone());
        if let Some(level) = level.filter(|level| *level != picker.current) {
            put(driver, session, options, picker.via.clone(), &level)?;
        }
    }
    for (id, on) in [("fast", parts.fast), ("thinking", parts.thinking)] {
        let via = SetVia::ConfigOption(id.into());
        let on = on.to_string();
        if options.switches.iter().any(|switch| switch.via == via && switch.current != on) {
            put(driver, session, options, via, &on)?;
        }
    }
    Ok(())
}

fn put(driver: &dyn ChatDriver, session: &str, options: &mut SessionOptions, via: SetVia, value: &str) -> Result<(), RpcError> {
    match driver.set_option(session, &via, value)? {
        Some(new) => *options = new,
        None => {
            if let Some(picker) = options.picker_mut(&via) {
                picker.current = value.to_string();
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests_pick_model.rs"]
mod tests;
