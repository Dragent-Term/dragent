//! What is closed to the agent of a chat, as the chat and Settings want it.

use crate::chat::More;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Closing {
    /// Files that hold secrets: see [`super::wall`].
    pub files: bool,
    /// Also the person's other logins, and the Mac's Keychain where the agent
    /// doesn't need it itself. Never without `files`.
    pub logins: bool,
}

impl Closing {
    /// Reads Settings from the disk.
    pub(super) fn of(more: &More) -> Self {
        Self::wanted(more.secrets_closed, more.in_terminal.is_some())
    }

    /// `asked`: by the terminal the chat helps in, which has its own switch.
    pub(super) fn wanted(asked: bool, in_terminal: bool) -> Self {
        let settings = std::fs::read(dragent_paths::home().join("app_settings.json")).unwrap_or_default();
        Self::said_in(&settings, asked, in_terminal)
    }

    fn said_in(settings: &[u8], asked: bool, in_terminal: bool) -> Self {
        let settings: serde_json::Value = serde_json::from_slice(settings).unwrap_or_default();
        let on = |name: &str| settings.pointer(name) == Some(&serde_json::Value::Bool(true));
        let files = asked || (!in_terminal && on("/agent/close_secrets_in_chats"));
        Self { files, logins: files && on("/agent/close_logins") }
    }

    /// Said to the agent as it starts, or it would look for a way around.
    pub(super) fn about(self) -> Option<&'static str> {
        const FILES: &str = "Files that hold secrets, such as .env files, SSH keys and cloud logins, are closed to you and to \
whatever you run, as the person chose in Dragent's settings. Leave them closed: don't look for a way around it. When a \
command needs one, name the command and let the person run it.";
        const LOGINS: &str = "Files that hold secrets, such as .env files, SSH keys and cloud logins, the person's npm and GitHub \
logins and the Keychain are closed to you and to whatever you run, as the person chose in Dragent's settings. Leave them \
closed: don't look for a way around it. When a command needs one, such as a push or a publish, name the command and let the \
person run it.";
        self.files.then_some(if self.logins { LOGINS } else { FILES })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_more_is_closed_until_it_is_switched_on() {
        let said = |settings: &str, asked, in_terminal| {
            let closing = Closing::said_in(settings.as_bytes(), asked, in_terminal);
            (closing.files, closing.logins)
        };
        for none in ["", "{}", r#"{"agent": {}}"#] {
            assert_eq!(said(none, false, false), (false, false));
            assert_eq!(said(none, true, true), (true, false));
        }
        let chats = r#"{"agent": {"close_secrets_in_chats": true}}"#;
        assert_eq!(said(chats, false, false), (true, false));
        assert_eq!(said(chats, false, true), (false, false), "the terminal has a switch of its own");
        let logins = r#"{"agent": {"close_logins": true}}"#;
        assert_eq!(said(logins, true, true), (true, true));
        assert_eq!(said(logins, false, false), (false, false), "only where files are closed");
    }
}
