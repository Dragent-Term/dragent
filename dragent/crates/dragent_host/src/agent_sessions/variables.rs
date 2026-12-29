//! Variables a command sets for itself.

/// Where the command begins after the variables set for it: `A='b' agent`, or
/// `$env:A='b'; agent` in PowerShell. Only single-quoted ones, as written here.
pub(super) fn variables_set(command: &str) -> usize {
    let mut at = command.len() - command.trim_start().len();
    loop {
        let rest = &command[at..];
        let own = rest.strip_prefix("$env:");
        let Some((name, value)) = own.unwrap_or(rest).split_once("='") else {
            return at;
        };
        let named = !name.is_empty() && name.chars().all(|c| c.is_ascii_uppercase() || c == '_');
        let end = if own.is_some() { "'; " } else { "' " };
        match value.find('\'') {
            Some(close) if named && value[close..].starts_with(end) => {
                at = command.len() - value.len() + close + end.len();
            }
            _ => return at,
        }
    }
}
